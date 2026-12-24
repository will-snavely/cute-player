//! The audio output: tells the mixer what to play as the engine runs.
//!
//! The engine runs a little ahead of what is being heard (`lookahead`), so a
//! sound it starts can be scheduled on its exact output frame. The price is
//! that a GO is heard `lookahead` after it is pressed.
//!
//! Also here: routing, decoding a show's sounds, and an engine that knows their lengths.

use crate::decode::{Clip, decode_file};
use crate::media::MediaFiles;
use crate::mixer::{Command, Gains, Garbage, VoiceId};
use cute_engine::show::{Cue, CueKind, Show};
use cute_engine::{CueOutput, Cx, Engine, EngineError, Event, EventKind, MediaInfo, Values};
use std::collections::HashMap;
use std::sync::Arc;

pub const LOOKAHEAD: f64 = 0.02;

/// Where each logical output channel ("mains.L") plays: device channels, from 0.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Routing {
    pub channels: usize,
    pub map: HashMap<String, Vec<usize>>,
}

impl Routing {
    /// The show's first audio device's routes, or else its outputs' channels in
    /// order on the device's channels. Also returns warnings about channels the
    /// device doesn't have.
    pub fn for_show(show: &Show, device_channels: usize) -> (Routing, Vec<String>) {
        let mut map: HashMap<String, Vec<usize>> = HashMap::new();
        let mut warnings = Vec::new();
        if let Some(device) = show.audio.devices.first() {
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
                    map.entry(format!("{out}.{c}"))
                        .or_default()
                        .push(d as usize - 1);
                }
            }
        } else {
            let mut next = 0;
            for output in &show.audio.outputs {
                for c in &output.channels {
                    map.insert(format!("{}.{c}", output.id), vec![next]);
                    next += 1;
                }
            }
        }
        for i in 1..=device_channels.max(1) {
            map.insert(format!("default.{i}"), vec![i - 1]);
        }
        for (name, dests) in &mut map {
            if dests.iter().any(|&d| d >= device_channels) {
                warnings.push(format!(
                    "{name} goes to device channel {} but the device has {device_channels}; it won't be heard there",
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

/// Decode every sound the show plays, by cue id. Errors name the cue and file.
pub fn load_media(
    show: &Show,
    files: &MediaFiles,
) -> Result<HashMap<String, Arc<Clip>>, Vec<String>> {
    let mut by_path: HashMap<String, Arc<Clip>> = HashMap::new();
    let mut clips = HashMap::new();
    let mut errors = Vec::new();
    for cue in show.walk() {
        let Some(playback) = cue.playback() else {
            continue;
        };
        let path = show.media_path(&playback.media);
        let clip = match by_path.get(&path) {
            Some(clip) => clip.clone(),
            None => match files.resolve(&path).and_then(|file| decode_file(&file)) {
                Ok(clip) => {
                    let clip = Arc::new(clip);
                    by_path.insert(path.clone(), clip.clone());
                    clip
                }
                Err(e) => {
                    errors.push(format!("{}: {e}", cue.label()));
                    continue;
                }
            },
        };
        clips.insert(cue.id.clone(), clip);
    }
    if errors.is_empty() {
        Ok(clips)
    } else {
        Err(errors)
    }
}

/// An engine for a show whose sounds are decoded: lengths and channels come from the clips.
pub fn engine_for(show: Show, clips: &HashMap<String, Arc<Clip>>) -> Result<Engine, EngineError> {
    let by_path: HashMap<String, MediaInfo> = show
        .walk()
        .into_iter()
        .filter_map(|cue| {
            let clip = clips.get(&cue.id)?;
            let path = show.media_path(&cue.playback()?.media);
            Some((
                path,
                MediaInfo {
                    length: clip.length(),
                    channels: clip.channels,
                },
            ))
        })
        .collect();
    Engine::new(show, |path| by_path.get(path).copied())
}

struct Voice {
    id: VoiceId,
    channels: usize,
}

/// Plays audio cues (and video cues' sound) through the mixer.
///
/// Times become mixer frames: show time `t` is frame `t * rate`, so whoever
/// drives the [`Runner`](cute_engine::Runner) must keep show time on the
/// mixer's clock (frames played / rate, plus a lookahead).
pub struct AudioOutput {
    pub rate: u32,
    pub routing: Routing,
    clips: HashMap<String, Arc<Clip>>,
    commands: rtrb::Producer<Command>,
    garbage: rtrb::Consumer<Garbage>,
    voices: HashMap<String, Voice>,
    next_id: VoiceId,
    /// Commands the mixer's queue had no room for, sent on the next sync.
    backlog: Vec<Command>,
}

impl AudioOutput {
    pub fn new(
        clips: HashMap<String, Arc<Clip>>,
        routing: Routing,
        rate: u32,
        commands: rtrb::Producer<Command>,
        garbage: rtrb::Consumer<Garbage>,
    ) -> AudioOutput {
        AudioOutput {
            rate,
            routing,
            clips,
            commands,
            garbage,
            voices: HashMap::new(),
            next_id: 1,
            backlog: Vec::new(),
        }
    }

    pub fn frame_of(&self, t: f64) -> u64 {
        (t * f64::from(self.rate)).round().max(0.0) as u64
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
        let at = self.frame_of(event.at);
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
                let gains = self.routing.gains(&values, channels);
                let file_rate = f64::from(clip.rate);
                let end = playback.end.map_or(clip.frames() as f64, |e| {
                    (e * file_rate).min(clip.frames() as f64)
                });
                let id = self.next_id;
                self.next_id += 1;
                if let Some(old) = self.voices.insert(cue_id, Voice { id, channels }) {
                    self.send(Command::Stop { id: old.id, at });
                }
                self.send(Command::Start {
                    id,
                    clip,
                    at,
                    start: playback.start * file_rate,
                    end,
                    // The engine ends play counts and devamps: the voice just loops until told.
                    looped: playback.looped || playback.play_count > 1,
                    rate: values.rate,
                    target: gains.clone(),
                    gains,
                });
            }
            EventKind::End | EventKind::Stopped => {
                if let Some(voice) = self.voices.remove(&cue_id) {
                    self.send(Command::Stop { id: voice.id, at });
                }
            }
            EventKind::Paused => {
                if let Some(voice) = self.voices.get(&cue_id) {
                    let id = voice.id;
                    self.send(Command::Pause { id, at });
                }
            }
            EventKind::Resumed => {
                if let Some(voice) = self.voices.get(&cue_id) {
                    let id = voice.id;
                    self.send(Command::Resume { id, at });
                }
            }
            _ => {}
        }
    }

    /// Refresh every sound's gains and rate for `cx.engine.now`.
    fn sync(&mut self, cx: &mut Cx) {
        while self.garbage.pop().is_ok() {}
        let at = self.frame_of(cx.engine.now);
        let cues: Vec<String> = self.voices.keys().cloned().collect();
        for cue in cues {
            let Some(values) = cx.engine.values(&cue) else {
                continue;
            };
            let voice = &self.voices[&cue];
            let (id, channels) = (voice.id, voice.channels);
            let gains = self.routing.gains(&values, channels);
            self.send(Command::Gains { id, at, gains });
            self.send(Command::Rate {
                id,
                at,
                rate: values.rate,
            });
        }
        self.flush();
    }
}

impl AudioOutput {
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
        let backlog = std::mem::take(&mut self.backlog);
        for command in backlog {
            self.send(command);
        }
    }
}
