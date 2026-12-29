//! The audio output: tells the mixer what to play as the engine runs.
//!
//! The engine runs a little ahead of what is being heard (`lookahead`), so a
//! sound it starts can be scheduled on its exact output frame. The price is
//! that a GO is heard `lookahead` after it is pressed.
//!
//! Also here: routing, decoding a show's sounds, and an engine that knows their lengths.

use crate::decode::{Clip, load_sound};
use crate::media::MediaFiles;
use crate::mixer::{Command, Gains, Garbage, Stretch, VoiceId};
use crate::probe::container_length;
use crate::stream::{self, Job, Layout, Ring};
use cute_engine::show::{Cue, CueKind, Show};
use cute_engine::{CueOutput, Cx, Engine, EngineError, Event, EventKind, MediaInfo, Values};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

pub const LOOKAHEAD: f64 = 0.02;

/// Where each logical output channel ("mains.L") plays: device channels, from 0.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Routing {
    pub channels: usize,
    pub map: HashMap<String, Vec<usize>>,
}

/// How one of the show's audio devices (a slot) plays on an interface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SlotRoute {
    pub play: bool,
    /// The interface channel (from 1) the slot's lowest routed channel lands
    /// on; its other channels keep their spacing. None: where the show puts it.
    pub first_channel: Option<u32>,
    /// Which interface: 0 is the main one.
    pub interface: usize,
}

/// One of the show's audio devices, as a slot to patch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slot {
    pub id: String,
    /// Its name in the show (the device it was made for).
    pub name: String,
    /// The lowest device channel its routes use (from 1).
    pub lowest: u32,
    /// How many channels its routes span, lowest to highest (0: none routed).
    pub needs: u32,
}

/// The show's audio devices as slots to patch. A show without devices has
/// one slot, [`IMPLICIT_SLOT`], spanning all its outputs' channels laid end to end.
pub fn slots(show: &Show) -> Vec<Slot> {
    if show.audio.devices.is_empty() {
        let needs: usize = show.audio.outputs.iter().map(|o| o.channels.len()).sum();
        return vec![Slot {
            id: IMPLICIT_SLOT.to_string(),
            name: String::new(),
            lowest: 1,
            needs: needs as u32,
        }];
    }
    show.audio
        .devices
        .iter()
        .map(|d| {
            let used = || d.routes.iter().flat_map(|(_, dests)| dests.iter().copied());
            let (lowest, highest) = (used().min().unwrap_or(1), used().max().unwrap_or(0));
            Slot {
                id: d.id.clone(),
                name: d.name.clone(),
                lowest,
                needs: (highest + 1).saturating_sub(lowest),
            }
        })
        .collect()
}

/// The slot of a show that names no audio devices.
pub const IMPLICIT_SLOT: &str = "";

impl Routing {
    /// The show's first audio device's routes, or else its outputs' channels in
    /// order on the device's channels. Also returns warnings about channels the
    /// device doesn't have.
    pub fn for_show(show: &Show, device_channels: usize) -> (Routing, Vec<String>) {
        Routing::patched(show, device_channels, &HashMap::new())
    }

    /// The main interface's routing: see [`Routing::patched_on`].
    pub fn patched(
        show: &Show,
        device_channels: usize,
        patch: &HashMap<String, SlotRoute>,
    ) -> (Routing, Vec<String>) {
        Routing::patched_on(show, device_channels, patch, 0)
    }

    /// Every slot that plays on `interface`, merged: each slot's channels
    /// moved so its lowest lands on its `first_channel`. Slots not in `patch`
    /// keep the default: the first plays on the main interface where the show
    /// puts it, the others don't play.
    pub fn patched_on(
        show: &Show,
        device_channels: usize,
        patch: &HashMap<String, SlotRoute>,
        interface: usize,
    ) -> (Routing, Vec<String>) {
        let mut map: HashMap<String, Vec<usize>> = HashMap::new();
        let mut warnings = Vec::new();
        let route = |id: &str, index: usize| {
            let mut route = patch.get(id).copied().unwrap_or(SlotRoute {
                play: index == 0,
                ..SlotRoute::default()
            });
            route.play &= route.interface == interface;
            route
        };
        let lowest: HashMap<String, u32> =
            slots(show).into_iter().map(|s| (s.id, s.lowest)).collect();
        // How far a slot's channels move (0-based destinations stay >= 0: first_channel >= 1).
        let shift = |id: &str, slot: SlotRoute| -> i64 {
            let low = i64::from(lowest.get(id).copied().unwrap_or(1));
            slot.first_channel.map_or(0, |f| i64::from(f.max(1)) - low)
        };
        // Interface channel -> the slots that use it, to catch collisions.
        let mut users: HashMap<usize, Vec<String>> = HashMap::new();
        let mut add =
            |map: &mut HashMap<String, Vec<usize>>, slot: &str, name: String, dest: usize| {
                map.entry(name).or_default().push(dest);
                let list = users.entry(dest).or_default();
                if !list.iter().any(|s| s == slot) {
                    list.push(slot.to_string());
                }
            };
        for (index, device) in show.audio.devices.iter().enumerate() {
            let slot = route(&device.id, index);
            if !slot.play {
                continue;
            }
            let shift = shift(&device.id, slot);
            for (reference, dests) in &device.routes {
                let (out, channel) = reference
                    .split_once('.')
                    .map_or((reference.as_str(), None), |(o, c)| (o, Some(c)));
                let Some(output) = show.output(out) else {
                    continue;
                };
                let pairs: Vec<(String, u32)> = match channel {
                    Some(c) => dests.iter().map(|d| (c.to_string(), *d)).collect(),
                    None if output.channels.len() == 1 => dests
                        .iter()
                        .map(|d| (output.channels[0].clone(), *d))
                        .collect(),
                    None => output
                        .channels
                        .iter()
                        .cloned()
                        .zip(dests.iter().copied())
                        .collect(),
                };
                for (c, d) in pairs {
                    let dest = (i64::from(d) - 1 + shift).max(0) as usize;
                    add(&mut map, &device.id, format!("{out}.{c}"), dest);
                }
            }
        }
        if show.audio.devices.is_empty() {
            let slot = route(IMPLICIT_SLOT, 0);
            if slot.play {
                let mut next = slot.first_channel.unwrap_or(1).max(1) as usize - 1;
                for output in &show.audio.outputs {
                    for c in &output.channels {
                        add(&mut map, IMPLICIT_SLOT, format!("{}.{c}", output.id), next);
                        next += 1;
                    }
                }
            }
        }
        let mut shared: Vec<(usize, Vec<String>)> =
            users.into_iter().filter(|(_, s)| s.len() > 1).collect();
        shared.sort();
        for (dest, slots) in shared {
            warnings.push(format!(
                "Interface channel {} plays devices {} together: give one another first channel",
                dest + 1,
                slots
                    .iter()
                    .map(|s| format!("{s:?}"))
                    .collect::<Vec<_>>()
                    .join(" and ")
            ));
        }
        if interface == 0 {
            for i in 1..=device_channels.max(1) {
                map.insert(format!("default.{i}"), vec![i - 1]);
            }
        }
        for (name, dests) in &mut map {
            if dests.iter().any(|&d| d >= device_channels) {
                warnings.push(format!(
                    "{name} goes to interface channel {} but the interface has {device_channels}; it won't be heard there",
                    dests.iter().max().map_or(0, |d| d + 1)
                ));
                dests.retain(|&d| d < device_channels);
            }
        }
        warnings.sort();
        (
            Routing {
                channels: device_channels,
                map,
            },
            warnings,
        )
    }

    /// Whether any of these logical outputs ("mains.L") plays here.
    pub fn reaches<'a>(&self, mut names: impl Iterator<Item = &'a String>) -> bool {
        names.any(|n| self.map.get(n).is_some_and(|d| !d.is_empty()))
    }

    /// A voice's gain table (`[device channel * file channels + file channel]`) from the engine's values.
    pub fn gains(&self, values: &Values, file_channels: usize) -> Gains {
        let mut gains = vec![0.0f32; self.channels * file_channels];
        for (name, cells) in &values.gains {
            let Some(dests) = self.map.get(name) else {
                continue;
            };
            for (file_channel, db) in cells {
                let Ok(fc) = file_channel.parse::<usize>() else {
                    continue;
                };
                if fc == 0 || fc > file_channels || *db == f64::NEG_INFINITY {
                    continue;
                }
                let linear = 10f64.powf(db / 20.0) as f32;
                for &d in dests {
                    gains[d * file_channels + fc - 1] += linear;
                }
            }
        }
        gains.into_boxed_slice()
    }
}

/// A show's media, ready to play: its sounds decoded, its videos measured,
/// its pictures found. All by cue id.
#[derive(Debug, Clone, Default)]
pub struct LoadedMedia {
    /// Audio cues' sounds, and video cues' when they have one.
    pub clips: HashMap<String, Arc<Clip>>,
    /// Video cues' lengths in seconds, from the file (the picture's length).
    pub lengths: HashMap<String, f64>,
    /// Video and image cues' files.
    pub pictures: HashMap<String, PathBuf>,
    /// Problems that don't stop the show (a video's sound that can't be decoded).
    pub warnings: Vec<String>,
}

impl LoadedMedia {
    /// Drop what's loaded for a cue (its file changed): `load_more_media`
    /// then loads it again.
    pub fn forget(&mut self, cue: &str) {
        self.clips.remove(cue);
        self.lengths.remove(cue);
        self.pictures.remove(cue);
    }

    /// Just sounds (tests, and shows without video).
    pub fn sounds(clips: HashMap<String, Arc<Clip>>) -> LoadedMedia {
        LoadedMedia {
            clips,
            ..LoadedMedia::default()
        }
    }
}

/// How a show's sounds are loaded.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Loading {
    /// Every sound decoded whole into memory: for rendering, which runs
    /// faster than the disk can be relied on.
    #[default]
    Whole,
    /// Sounds over this many seconds stream from disk as they play: for
    /// playing live (by default [`STREAM_OVER`](crate::decode::STREAM_OVER)).
    Stream(f64),
}

/// Decode every sound the show plays, and measure its videos. Errors name the cue and file.
pub fn load_media(show: &Show, files: &MediaFiles) -> Result<LoadedMedia, Vec<String>> {
    load_more_media(show, files, &LoadedMedia::default(), Loading::Whole)
}

/// As [`load_media`], for playing live: long sounds stream.
pub fn load_media_live(show: &Show, files: &MediaFiles) -> Result<LoadedMedia, Vec<String>> {
    load_more_media(
        show,
        files,
        &LoadedMedia::default(),
        Loading::Stream(crate::decode::STREAM_OVER),
    )
}

/// Whether a cue's loaded sound suits it: a streamed one holds its first
/// seconds from where the cue starts.
fn suits(clip: &Clip, cue: &Cue) -> bool {
    let Some(stream) = &clip.stream else {
        return true;
    };
    let start = cue.playback().map_or(0.0, |p| p.start);
    let frame = (start * f64::from(clip.rate)).floor().max(0.0) as usize;
    frame.min(stream.frames) == stream.offset
}

/// As `load_media`, keeping what `known` has loaded already (by cue id): only
/// cues it hasn't got are decoded. Cues it has that the show hasn't are kept.
pub fn load_more_media(
    show: &Show,
    files: &MediaFiles,
    known: &LoadedMedia,
    loading: Loading,
) -> Result<LoadedMedia, Vec<String>> {
    // Whole sounds by file; streamed ones by file and where their cue starts.
    let mut decoded: HashMap<PathBuf, Option<Arc<Clip>>> = HashMap::new();
    let mut heads: HashMap<(PathBuf, u64), Arc<Clip>> = HashMap::new();
    let stream = match loading {
        Loading::Whole => None,
        Loading::Stream(over) => Some(over),
    };
    let mut media = known.clone();
    let mut errors = Vec::new();
    for cue in show.walk() {
        let Some(m) = cue.media() else { continue };
        let loaded = if cue.playback().is_some() {
            match known.clips.get(&cue.id) {
                Some(clip) => suits(clip, cue),
                None => known.lengths.contains_key(&cue.id),
            }
        } else {
            known.pictures.contains_key(&cue.id)
        };
        if loaded {
            continue;
        }
        let path = show.media_path(m);
        let file = match files.resolve(&path) {
            Ok(file) => file,
            Err(e) => {
                errors.push(format!("{}: {e}", cue.label()));
                continue;
            }
        };
        let is_video = matches!(cue.kind, CueKind::Video { .. });
        if cue.visual().is_some() {
            media.pictures.insert(cue.id.clone(), file.clone());
        }
        if cue.playback().is_none() {
            continue; // an image: nothing to decode
        }
        let start = cue.playback().map_or(0.0, |p| p.start);
        let head = heads.get(&(file.clone(), start.to_bits())).cloned();
        let clip = match decoded.get(&file) {
            Some(clip) => clip.clone(),
            None if head.is_some() => head,
            None => {
                let clip = match load_sound(&file, start, stream) {
                    Ok(Some(clip)) if clip.stream.is_some() => {
                        let clip = Arc::new(clip);
                        heads.insert((file.clone(), start.to_bits()), clip.clone());
                        Some(clip)
                    }
                    Ok(clip) => {
                        let clip = clip.map(Arc::new);
                        decoded.insert(file.clone(), clip.clone());
                        clip
                    }
                    Err(e) if is_video => {
                        media
                            .warnings
                            .push(format!("{}: its sound won't play ({e})", cue.label()));
                        None
                    }
                    Err(e) => {
                        errors.push(format!("{}: {e}", cue.label()));
                        continue;
                    }
                };
                if clip.is_none() {
                    decoded.insert(file.clone(), None);
                }
                clip
            }
        };
        if is_video {
            match container_length(&file) {
                Ok(Some(length)) => {
                    media.lengths.insert(cue.id.clone(), length);
                }
                Ok(None) if clip.is_some() => {} // the sound's length stands in
                Ok(None) => errors.push(format!(
                    "{}: can't tell how long {} is; use an MP4 or MOV file",
                    cue.label(),
                    file.display()
                )),
                Err(e) => errors.push(format!("{}: {e}", cue.label())),
            }
        } else if clip.is_none() {
            errors.push(format!("{}: {} has no sound", cue.label(), file.display()));
            continue;
        }
        if let Some(clip) = clip {
            media.clips.insert(cue.id.clone(), clip);
        }
    }
    if errors.is_empty() {
        Ok(media)
    } else {
        Err(errors)
    }
}

/// An engine for a show whose media is loaded: lengths and channels come
/// from the clips, and videos' lengths from their files.
pub fn engine_for(show: Show, media: &LoadedMedia) -> Result<Engine, EngineError> {
    let by_path: HashMap<String, MediaInfo> = show
        .walk()
        .into_iter()
        .filter_map(|cue| {
            let path = show.media_path(&cue.playback()?.media);
            let clip = media.clips.get(&cue.id);
            let length = media
                .lengths
                .get(&cue.id)
                .copied()
                .or_else(|| clip.map(|c| c.length()))?;
            Some((
                path,
                MediaInfo {
                    length,
                    channels: clip.map_or(0, |c| c.channels),
                },
            ))
        })
        .collect();
    Engine::new(show, |path| by_path.get(path).copied())
}

struct Voice {
    id: VoiceId,
    channels: usize,
    /// The lanes it plays in.
    lanes: Vec<usize>,
    /// A streamed sound's rings (one a lane), to tell of trouble.
    rings: Vec<Arc<Ring>>,
    label: String,
    told_error: bool,
}

impl Voice {
    /// Tell of a stream that failed (once).
    fn tell_error(&mut self, cx: &mut Cx) {
        if self.told_error {
            return;
        }
        if let Some(e) = self.rings.iter().find_map(|r| r.error()) {
            cx.note(format!("{}: stopped streaming: {e}", self.label));
            self.told_error = true;
        }
    }

    /// Tell how much played as silence for want of the disk (when it's over).
    fn tell_missed(&self, cx: &mut Cx, rate: u32) {
        let missed = self.rings.iter().map(|r| r.missed()).max().unwrap_or(0);
        if missed > 0 {
            cx.note(format!(
                "{}: the disk didn't keep up, so {:.0} ms of it played as silence",
                self.label,
                missed as f64 * 1000.0 / f64::from(rate.max(1))
            ));
        }
    }
}

/// One mixer (one interface) and how the show's outputs reach it.
struct Lane {
    rate: u32,
    routing: Routing,
    commands: rtrb::Producer<Command>,
    garbage: rtrb::Consumer<Garbage>,
    /// Commands the mixer's queue had no room for, sent on the next sync.
    backlog: Vec<Command>,
}

impl Lane {
    fn frame_of(&self, t: f64) -> u64 {
        (t * f64::from(self.rate)).round().max(0.0) as u64
    }

    fn send(&mut self, command: Command) {
        if !self.backlog.is_empty() {
            self.backlog.push(command);
            return;
        }
        if let Err(rtrb::PushError::Full(command)) = self.commands.push(command) {
            self.backlog.push(command);
        }
    }

    fn flush(&mut self) {
        while self.garbage.pop().is_ok() {}
        let backlog = std::mem::take(&mut self.backlog);
        for command in backlog {
            self.send(command);
        }
    }
}

/// Plays audio cues (and video cues' sound) through one mixer per interface.
///
/// Times become mixer frames: show time `t` is frame `t * rate`, so whoever
/// drives the [`Runner`](cute_engine::Runner) must keep show time on the
/// first mixer's clock (frames played / rate, plus a lookahead), and keep
/// any others' clocks with it (see [`ClockSync`](crate::sync::ClockSync)).
pub struct AudioOutput {
    lanes: Vec<Lane>,
    clips: HashMap<String, Arc<Clip>>,
    voices: HashMap<String, Voice>,
    next_id: VoiceId,
}

impl AudioOutput {
    /// Playing through one mixer: the main interface.
    pub fn new(
        clips: HashMap<String, Arc<Clip>>,
        routing: Routing,
        rate: u32,
        commands: rtrb::Producer<Command>,
        garbage: rtrb::Consumer<Garbage>,
    ) -> AudioOutput {
        AudioOutput {
            lanes: Vec::new(),
            clips,
            voices: HashMap::new(),
            next_id: 1,
        }
        .with_mixer(routing, rate, commands, garbage)
    }

    /// Also play through another mixer (another interface).
    pub fn with_mixer(
        mut self,
        routing: Routing,
        rate: u32,
        commands: rtrb::Producer<Command>,
        garbage: rtrb::Consumer<Garbage>,
    ) -> AudioOutput {
        self.lanes.push(Lane {
            rate,
            routing,
            commands,
            garbage,
            backlog: Vec::new(),
        });
        self
    }

    /// The main mixer's frame for show time `t`.
    pub fn frame_of(&self, t: f64) -> u64 {
        self.lanes[0].frame_of(t)
    }

    /// Send to each of a voice's lanes, at show time `t`.
    fn send_all(&mut self, lanes: &[usize], t: f64, make: impl Fn(u64) -> Command) {
        for &l in lanes {
            let lane = &mut self.lanes[l];
            let command = make(lane.frame_of(t));
            lane.send(command);
        }
    }
}

/// Show time for a mixer that has played `frame` frames: what's heard, plus the lookahead.
pub fn show_time(frame: u64, rate: u32, lookahead: f64) -> f64 {
    frame as f64 / f64::from(rate) + lookahead
}

impl CueOutput for AudioOutput {
    fn name(&self) -> &str {
        "audio"
    }

    fn handles(&self, cue: &Cue) -> bool {
        cue.playback().is_some() && self.clips.contains_key(&cue.id)
    }

    fn covers(&self, cue: &Cue) -> bool {
        matches!(cue.kind, CueKind::Audio(_)) && self.handles(cue)
    }

    fn event(&mut self, cx: &mut Cx, cue: &Cue, event: &Event) {
        let cue_id = cue.id.clone();
        let t = event.at;
        match event.kind {
            EventKind::Action => {
                let Some(playback) = cue.playback() else {
                    return;
                };
                let Some(clip) = self.clips.get(&cue_id).cloned() else {
                    return;
                };
                let Some(values) = cx.engine.values(&cue_id) else {
                    return;
                };
                let channels = clip.channels as usize;
                let file_rate = f64::from(clip.rate);
                let end = playback.end.map_or(clip.frames() as f64, |e| {
                    (e * file_rate).min(clip.frames() as f64)
                });
                let id = self.next_id;
                self.next_id += 1;
                // Only the interfaces its outputs reach (the first, if none do,
                // so it still runs its course somewhere).
                let mut lanes: Vec<usize> = (0..self.lanes.len())
                    .filter(|&l| {
                        self.lanes[l]
                            .routing
                            .reaches(values.gains.iter().map(|(n, _)| n))
                    })
                    .collect();
                if lanes.is_empty() {
                    lanes.push(0);
                }
                let start = playback.start * file_rate;
                // The engine ends play counts and devamps: the voice just loops until told.
                let looped = playback.looped || playback.play_count > 1;
                // A streamed sound: a ring a lane, the feeder filling each.
                let layout = Layout::of(&clip, start, end);
                let rings: Vec<Arc<Ring>> = match &clip.stream {
                    Some(source) if layout.streams() => lanes
                        .iter()
                        .map(|_| {
                            let ring = Arc::new(Ring::new(channels, clip.rate));
                            stream::feed(Job {
                                ring: ring.clone(),
                                path: source.path.clone(),
                                layout,
                                looped,
                            });
                            ring
                        })
                        .collect(),
                    _ => Vec::new(),
                };
                let voice = Voice {
                    id,
                    channels,
                    lanes: lanes.clone(),
                    rings: rings.clone(),
                    label: cue.label(),
                    told_error: false,
                };
                if let Some(old) = self.voices.insert(cue_id, voice) {
                    self.send_all(&old.lanes, t, |at| Command::Stop { id: old.id, at });
                    old.tell_missed(cx, self.lanes[0].rate);
                }
                for (i, l) in lanes.into_iter().enumerate() {
                    let lane = &mut self.lanes[l];
                    let gains = lane.routing.gains(&values, channels);
                    let at = lane.frame_of(t);
                    lane.send(Command::Start {
                        id,
                        clip: clip.clone(),
                        at,
                        start,
                        end,
                        looped,
                        ring: rings.get(i).cloned(),
                        rate: values.rate,
                        target: gains.clone(),
                        gains,
                        stretch: playback
                            .preserve_pitch
                            .then(|| Box::new(Stretch::new(clip.rate, lane.rate))),
                    });
                }
            }
            EventKind::End | EventKind::Stopped => {
                if let Some(voice) = self.voices.remove(&cue_id) {
                    self.send_all(&voice.lanes, t, |at| Command::Stop { id: voice.id, at });
                    voice.tell_missed(cx, self.lanes[0].rate);
                }
            }
            EventKind::Paused => {
                if let Some(voice) = self.voices.get(&cue_id) {
                    let (id, lanes) = (voice.id, voice.lanes.clone());
                    self.send_all(&lanes, t, |at| Command::Pause { id, at });
                }
            }
            EventKind::Resumed => {
                if let Some(voice) = self.voices.get(&cue_id) {
                    let (id, lanes) = (voice.id, voice.lanes.clone());
                    self.send_all(&lanes, t, |at| Command::Resume { id, at });
                }
            }
            _ => {}
        }
    }

    /// Refresh every sound's gains and rate for `cx.engine.now`.
    fn sync(&mut self, cx: &mut Cx) {
        let t = cx.engine.now;
        for (cue, voice) in &mut self.voices {
            voice.tell_error(cx);
            let Some(values) = cx.engine.values(cue) else {
                continue;
            };
            for &l in &voice.lanes {
                let lane = &mut self.lanes[l];
                let at = lane.frame_of(t);
                let gains = lane.routing.gains(&values, voice.channels);
                lane.send(Command::Gains {
                    id: voice.id,
                    at,
                    gains,
                });
                lane.send(Command::Rate {
                    id: voice.id,
                    at,
                    rate: values.rate,
                });
            }
        }
        for lane in &mut self.lanes {
            lane.flush();
        }
    }
}
