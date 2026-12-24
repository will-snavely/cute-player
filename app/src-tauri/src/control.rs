//! The control thread: owns the show's engine, mixer queue and sound device.
//!
//! The engine and the device stream can't move between threads, so everything
//! about a running show lives here. The window talks to it over a channel, and
//! hears back through events: `cue-event` for each thing that happens, `status`
//! about 30 times a second, `player-error` for problems. Display windows hear
//! `video` (see video.rs).

use crate::video::{self, Shared};
use cute_audio::mixer::mixer;
use cute_audio::output::{self, Output};
use cute_audio::{
    AudioOutput, LoadedMedia, MediaFiles, Routing, SlotRoute, engine_for, load_media, show_time,
};
use cute_engine::Runner;
use cute_engine::show::{ContinueMode, Cue, CueKind, Show};
use cute_engine::{Event, EventKind};
use cute_video::VideoOutput;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};

/// How far ahead of what's heard the engine runs.
const LOOKAHEAD: f64 = 0.05;
const TICK: Duration = Duration::from_millis(2);
const STATUS_EVERY: Duration = Duration::from_millis(33);

pub enum Command {
    /// Swap in a loaded show: the old one stops only once this one is ready.
    Open {
        loaded: Box<Loaded>,
        patch: Patch,
        how: PatchHow,
        reply: Sender<Result<ShowView, String>>,
    },
    Close,
    /// Play the open show with another device patch. Not while cues run.
    SetPatch {
        patch: Patch,
        reply: Sender<Result<ShowView, String>>,
    },
    /// GO on a list (the first if none).
    Go(Option<String>),
    Start(String),
    Stop(String),
    StopAll,
    Pause(String),
    Resume(String),
    Standby {
        list: String,
        cue: Option<String>,
    },
}

/// A show read and its media loaded, off the control thread (decoding takes a while).
/// Cloning shares the decoded sounds.
#[derive(Clone)]
pub struct Loaded {
    show: Show,
    media: LoadedMedia,
    path: PathBuf,
    media_folder: Option<PathBuf>,
}

/// Where the show's audio devices (slots) play on this machine: one
/// interface for now, and for each slot whether it plays and where its
/// channel 1 lands. Chosen in the window, saved there per show.
#[derive(Deserialize, Serialize, Clone, Debug, Default)]
pub struct Patch {
    /// The interface's name; None: the system default.
    pub device: Option<String>,
    /// Slot id ("" for a show without audio devices) -> how it plays. Slots
    /// not here keep the default: the first plays from channel 1, others don't.
    #[serde(default)]
    pub slots: HashMap<String, SlotPatch>,
}

#[derive(Deserialize, Serialize, Clone, Copy, Debug)]
pub struct SlotPatch {
    pub play: bool,
    /// The interface channel the slot's lowest routed channel lands on;
    /// None: where the show puts it.
    pub first_channel: Option<u32>,
}

/// Where a show's patch came from.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PatchHow {
    /// Saved for this show on this machine.
    Saved,
    /// A device named in the show is connected.
    Matched,
    /// Nothing saved or matched: the app's usual device.
    Default,
}

/// A patch for a show opened without one: the first of the show's audio
/// devices whose name matches a connected device (exactly, else in part),
/// or else `fallback`.
pub fn auto_patch(show: &Show, fallback: Option<String>) -> (Patch, PatchHow) {
    let connected: Vec<String> = output::devices()
        .map(|list| list.into_iter().map(|d| d.name).collect())
        .unwrap_or_default();
    for (index, d) in show.audio.devices.iter().enumerate() {
        let wanted = d.name.trim().to_lowercase();
        if wanted.is_empty() {
            continue;
        }
        let found = connected
            .iter()
            .find(|c| c.to_lowercase() == wanted)
            .or_else(|| {
                connected
                    .iter()
                    .find(|c| c.to_lowercase().contains(&wanted))
            });
        if let Some(name) = found {
            let mut slots = HashMap::new();
            // The matched device's slot plays; the others keep the default.
            if index > 0 {
                slots.insert(
                    d.id.clone(),
                    SlotPatch {
                        play: true,
                        first_channel: None,
                    },
                );
                if let Some(first) = show.audio.devices.first() {
                    slots.insert(
                        first.id.clone(),
                        SlotPatch {
                            play: false,
                            first_channel: None,
                        },
                    );
                }
            }
            return (
                Patch {
                    device: Some(name.clone()),
                    slots,
                },
                PatchHow::Matched,
            );
        }
    }
    (
        Patch {
            device: fallback,
            slots: HashMap::new(),
        },
        PatchHow::Default,
    )
}

/// The patch as the window shows it.
#[derive(Serialize, Clone)]
pub struct PatchView {
    /// The chosen interface (None: the system default).
    pub device: Option<String>,
    pub how: PatchHow,
    pub slots: Vec<SlotView>,
}

#[derive(Serialize, Clone)]
pub struct SlotView {
    /// The show's device id ("" when the show names none).
    pub id: String,
    /// Its name in the show (a hint: the device it was made on).
    pub name: String,
    /// Whether a device by that name is connected here.
    pub connected: bool,
    /// The lowest channel its routes use, as the show writes them.
    pub lowest: u32,
    /// How many channels its routes span.
    pub needs: u32,
    pub play: bool,
    /// Where its lowest channel lands on the interface.
    pub first_channel: u32,
}

/// Why a show didn't open.
#[derive(Serialize, Clone, Debug)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OpenError {
    /// Some media files weren't found: a media folder may help.
    MissingMedia {
        message: String,
        /// "cue 3 \"Door\": media/door.wav", one per file.
        missing: Vec<String>,
        /// The folder that was searched, if any.
        folder: Option<String>,
    },
    Failed {
        message: String,
    },
}

impl From<String> for OpenError {
    fn from(message: String) -> OpenError {
        OpenError::Failed { message }
    }
}

impl Loaded {
    pub fn show(&self) -> &Show {
        &self.show
    }
}

/// Read a show and load its media, looking in `media_folder` first.
pub fn load(path: &Path, media_folder: Option<PathBuf>) -> Result<Loaded, OpenError> {
    let show = cute_engine::load_file(path).map_err(|e| e.to_string())?;
    if show.cue_lists.is_empty() {
        return Err("the show has no cue lists".to_string().into());
    }
    if let Some(f) = &media_folder
        && !f.is_dir()
    {
        return Err(format!("the media folder {} isn't there", f.display()).into());
    }
    let files = MediaFiles::new(&show, path).with_folder(media_folder.clone());
    let mut missing = Vec::new();
    for cue in show.walk() {
        if let Some(m) = cue.media() {
            let file = show.media_path(m);
            if files.resolve(&file).is_err() {
                missing.push(format!("{}: {file}", cue.label()));
            }
        }
    }
    if !missing.is_empty() {
        let message = match &media_folder {
            Some(f) => format!(
                "{} media file(s) aren't in {} or beside the show.",
                missing.len(),
                f.display()
            ),
            None => format!(
                "{} media file(s) aren't beside the show. Choose the folder that holds them.",
                missing.len()
            ),
        };
        return Err(OpenError::MissingMedia {
            message,
            missing,
            folder: media_folder.map(|f| f.display().to_string()),
        });
    }
    let media = load_media(&show, &files).map_err(|errors| errors.join("\n"))?;
    Ok(Loaded {
        show,
        media,
        path: path.to_path_buf(),
        media_folder,
    })
}

#[derive(Serialize, Clone)]
pub struct ShowView {
    pub title: String,
    pub path: String,
    /// The chosen media folder (None: media is beside the show).
    pub media_folder: Option<String>,
    pub device: String,
    pub rate: u32,
    pub channels: usize,
    pub patch: PatchView,
    /// How many video displays the show has (0: no pictures).
    pub displays: usize,
    pub lists: Vec<ListView>,
    pub warnings: Vec<String>,
}

#[derive(Serialize, Clone)]
pub struct ListView {
    pub id: String,
    pub name: String,
    pub cues: Vec<CueView>,
}

/// A cue as a row of the cue list (groups' cues follow them, one level deeper).
#[derive(Serialize, Clone)]
pub struct CueView {
    pub id: String,
    pub number: String,
    pub name: String,
    pub kind: &'static str,
    pub depth: usize,
    pub armed: bool,
    pub pre_wait: f64,
    pub post_wait: f64,
    #[serde(rename = "continue")]
    pub continue_mode: &'static str,
    /// The action's length when it can be known ahead: None for loops, groups and so on.
    pub duration: Option<f64>,
    pub target: Option<String>,
}

#[derive(Serialize, Clone)]
struct EventView {
    at: f64,
    cue: Option<String>,
    list: Option<String>,
    kind: &'static str,
}

#[derive(Serialize, Clone)]
struct RunView {
    cue: String,
    list: String,
    paused: bool,
    acting: bool,
    stopping: bool,
    elapsed: f64,
    duration: Option<f64>,
}

#[derive(Serialize, Clone)]
struct StatusView {
    /// Show time, as heard.
    now: f64,
    playheads: Vec<(String, Option<String>)>,
    running: Vec<RunView>,
}

struct Live {
    runner: Runner,
    output: Output,
    first_list: String,
    /// The show as loaded, to play it again on another device without decoding.
    source: Loaded,
}

pub fn spawn(app: AppHandle, shared: Shared) -> Sender<Command> {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("cute-control".into())
        .spawn(move || run(app, shared, rx))
        .expect("starting the control thread");
    tx
}

fn run(app: AppHandle, shared: Shared, rx: Receiver<Command>) {
    let mut live: Option<Live> = None;
    let mut last_status = Instant::now();
    loop {
        match rx.recv_timeout(TICK) {
            Ok(command) => handle(&app, &shared, &mut live, command),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        // Commands that came in together are handled before the next tick.
        while let Ok(command) = rx.try_recv() {
            handle(&app, &shared, &mut live, command);
        }
        let Some(show) = live.as_mut() else { continue };
        let now = show_time(show.output.frame(), show.output.rate, LOOKAHEAD);
        match show.runner.advance(now) {
            Ok(events) => send_events(&app, &events),
            Err(e) => {
                let _ = app.emit("player-error", e.to_string());
                show.runner.engine.stop_all();
            }
        }
        for note in show.runner.take_notes() {
            let _ = app.emit("player-error", note);
        }
        if last_status.elapsed() >= STATUS_EVERY {
            last_status = Instant::now();
            let _ = app.emit("status", status(show));
        }
    }
}

fn handle(app: &AppHandle, shared: &Shared, live: &mut Option<Live>, command: Command) {
    let result = match command {
        Command::Open {
            loaded,
            patch,
            how,
            reply,
        } => {
            // Let the old show's device go first: some systems allow one stream.
            *live = None;
            let opened = open(app, shared, *loaded, patch, how);
            let view = opened.map(|(new, view)| {
                *live = Some(new);
                view
            });
            if view.is_err() {
                shared.reset();
                video::close_windows(app);
            }
            let _ = reply.send(view);
            return;
        }
        Command::Close => {
            *live = None;
            shared.reset();
            video::close_windows(app);
            return;
        }
        Command::SetPatch { patch, reply } => {
            let _ = reply.send(set_patch(app, shared, live, patch));
            return;
        }
        _ if live.is_none() => Err("no show is open".to_string()),
        command => {
            let show = live.as_mut().expect("checked above");
            let engine = &mut show.runner.engine;
            let done = match command {
                Command::Go(list) => engine.go(list.as_deref().unwrap_or(&show.first_list)),
                Command::Start(id) => engine.start(&id),
                Command::Stop(id) => engine.stop(&id),
                Command::StopAll => {
                    engine.stop_all();
                    Ok(())
                }
                Command::Pause(id) => engine.pause(&id),
                Command::Resume(id) => engine.resume(&id),
                Command::Standby { list, cue } => engine.set_playhead(&list, cue.as_deref()),
                Command::Open { .. } | Command::Close | Command::SetPatch { .. } => {
                    unreachable!("handled above")
                }
            };
            let events = show.runner.sync();
            send_events(app, &events);
            let _ = app.emit("status", status(show));
            done.map_err(|e| e.to_string())
        }
    };
    if let Err(e) = result {
        let _ = app.emit("player-error", e);
    }
}

/// Reopen the show with another patch, keeping where each list's playhead is.
fn set_patch(
    app: &AppHandle,
    shared: &Shared,
    live: &mut Option<Live>,
    patch: Patch,
) -> Result<ShowView, String> {
    let current = live.as_ref().ok_or("no show is open")?;
    if !current.runner.engine.active().is_empty() {
        return Err("stop the show before changing the device patch".to_string());
    }
    let source = current.source.clone();
    let playheads = current.runner.engine.playheads.clone();
    // Let the old device go first: some systems allow one stream.
    *live = None;
    let (mut new, view) = open(app, shared, source, patch, PatchHow::Saved)?;
    for (list, cue) in playheads {
        let _ = new.runner.engine.set_playhead(&list, cue.as_deref());
    }
    *live = Some(new);
    Ok(view)
}

/// The mixer playing on a device: the named one, else (with a warning) the default.
fn start_output(device: Option<&str>) -> Result<(Output, MixerQueues, Option<String>), String> {
    let attempt = |name: Option<&str>| -> Result<(Output, MixerQueues), String> {
        let (dev, rate, channels) = output::open_device(name)?;
        let (mix, commands, garbage) = mixer(rate, channels);
        let out = output::start(dev, mix)?;
        Ok((out, (commands, garbage)))
    };
    match attempt(device) {
        Ok((out, queues)) => Ok((out, queues, None)),
        Err(e) if device.is_some() => {
            let (out, queues) = attempt(None)?;
            let warning = format!(
                "Couldn't play on {:?} ({e}): using the default device, {}.",
                device.unwrap_or_default(),
                out.name
            );
            Ok((out, queues, Some(warning)))
        }
        Err(e) => Err(e),
    }
}

type MixerQueues = (
    rtrb::Producer<cute_audio::mixer::Command>,
    rtrb::Consumer<cute_audio::mixer::Garbage>,
);

fn open(
    app: &AppHandle,
    shared: &Shared,
    loaded: Loaded,
    patch: Patch,
    how: PatchHow,
) -> Result<(Live, ShowView), String> {
    let source = loaded.clone();
    let Loaded {
        show,
        media,
        path,
        media_folder,
    } = loaded;
    let first_list = show
        .cue_lists
        .first()
        .map(|l| l.id.clone())
        .ok_or("the show has no cue lists")?;
    let (output, (commands, garbage), device_warning) = start_output(patch.device.as_deref())?;
    let (rate, channels) = (output.rate, output.channels);
    let routes: HashMap<String, SlotRoute> = patch
        .slots
        .iter()
        .map(|(id, s)| {
            (
                id.clone(),
                SlotRoute {
                    play: s.play,
                    first_channel: s.first_channel,
                },
            )
        })
        .collect();
    let (routing, route_warnings) = Routing::patched(&show, channels, &routes);
    let connected: Vec<String> = output::devices()
        .map(|list| list.into_iter().map(|d| d.name.to_lowercase()).collect())
        .unwrap_or_default();
    let patch_view = PatchView {
        device: patch.device.clone(),
        how,
        slots: cute_audio::slots(&show)
            .into_iter()
            .enumerate()
            .map(|(index, slot)| {
                let route = routes.get(&slot.id).copied().unwrap_or(SlotRoute {
                    play: index == 0,
                    first_channel: None,
                });
                let wanted = slot.name.trim().to_lowercase();
                SlotView {
                    connected: !wanted.is_empty() && connected.iter().any(|c| c.contains(&wanted)),
                    first_channel: route.first_channel.unwrap_or(slot.lowest),
                    lowest: slot.lowest,
                    needs: slot.needs,
                    play: route.play,
                    id: slot.id,
                    name: slot.name,
                }
            })
            .collect(),
    };
    let mut warnings: Vec<String> = device_warning.into_iter().collect();
    warnings.extend(route_warnings);
    warnings.extend(media.warnings.iter().cloned());
    warnings.extend(cute_video::warnings(&show));
    let mut view = ShowView {
        title: show.title.clone(),
        path: path.display().to_string(),
        media_folder: media_folder.map(|f| f.display().to_string()),
        device: output.name.clone(),
        rate,
        channels,
        patch: patch_view,
        displays: 0,
        lists: show
            .cue_lists
            .iter()
            .map(|l| ListView {
                id: l.id.clone(),
                name: l.name.clone(),
                cues: rows(&l.cues, 0, &media),
            })
            .collect(),
        warnings,
    };
    // Pictures: the display windows draw them; the pages load the files.
    let pictures = if media.pictures.is_empty() {
        shared.reset();
        None
    } else {
        video::allow_files(app, media.pictures.values());
        let sources: HashMap<String, String> = media
            .pictures
            .iter()
            .map(|(cue, file)| (cue.clone(), file.display().to_string()))
            .collect();
        let lengths: HashMap<String, f64> = show
            .walk()
            .into_iter()
            .filter_map(|cue| {
                let length = media
                    .lengths
                    .get(&cue.id)
                    .copied()
                    .or_else(|| media.clips.get(&cue.id).map(|c| c.length()))?;
                Some((cue.id.clone(), length))
            })
            .collect();
        let output = VideoOutput::new(
            &show,
            &sources,
            &lengths,
            LOOKAHEAD,
            video::sink(app.clone(), shared.clone()),
        );
        Some(output)
    };
    let engine = engine_for(show, &media).map_err(|e| e.to_string())?;
    let mut runner = Runner::new(engine).with(Box::new(AudioOutput::new(
        media.clips.clone(),
        routing,
        rate,
        commands,
        garbage,
    )));
    if let Some(output) = pictures {
        let setup = output.setup().clone();
        if let cute_video::Message::Setup { displays, .. } = &setup {
            view.displays = displays.len();
        }
        runner.add(Box::new(output));
        view.warnings.extend(video::open_windows(app, Some(&setup)));
    } else {
        video::close_windows(app);
    }
    view.warnings.extend(runner.unplayed());
    Ok((
        Live {
            runner,
            output,
            first_list,
            source,
        },
        view,
    ))
}

fn rows(cues: &[Cue], depth: usize, media: &LoadedMedia) -> Vec<CueView> {
    let mut out = Vec::new();
    for cue in cues {
        let (duration, target) = match &cue.kind {
            CueKind::Memo => (Some(0.0), None),
            CueKind::Wait { duration } => (Some(*duration), None),
            CueKind::Fade(f) => (Some(f.duration), Some(f.target.clone())),
            CueKind::Start { target } | CueKind::Stop { target } | CueKind::Pause { target } => {
                (Some(0.0), Some(target.clone()))
            }
            CueKind::Audio(_) | CueKind::Video { .. } => {
                let p = cue.playback().expect("a playback cue");
                let length = media
                    .lengths
                    .get(&cue.id)
                    .copied()
                    .or_else(|| media.clips.get(&cue.id).map(|c| c.length()));
                let duration = length.filter(|_| !p.looped).map(|len| {
                    let pass = (p.end.unwrap_or(len).min(len) - p.start).max(0.0);
                    pass * f64::from(p.play_count.max(1)) / p.rate
                });
                (duration, None)
            }
            CueKind::Image { duration, .. } => (*duration, None),
            _ => (None, None),
        };
        out.push(CueView {
            id: cue.id.clone(),
            number: cue.number.clone(),
            name: cue.name.clone(),
            kind: cue.kind.type_name(),
            depth,
            armed: cue.armed,
            pre_wait: cue.pre_wait,
            post_wait: cue.post_wait,
            continue_mode: match cue.continue_mode {
                ContinueMode::None => "none",
                ContinueMode::AutoContinue => "auto_continue",
                ContinueMode::AutoFollow => "auto_follow",
            },
            duration,
            target,
        });
        out.extend(rows(cue.children(), depth + 1, media));
    }
    out
}

fn kind_name(kind: &EventKind) -> &'static str {
    match kind {
        EventKind::Start => "start",
        EventKind::Action => "action",
        EventKind::End => "end",
        EventKind::Stopped => "stopped",
        EventKind::Paused => "paused",
        EventKind::Resumed => "resumed",
        EventKind::Playhead => "playhead",
        EventKind::Values(_) => "values",
    }
}

fn send_events(app: &AppHandle, events: &[Event]) {
    for e in events {
        if matches!(e.kind, EventKind::Values(_)) {
            continue;
        }
        let _ = app.emit(
            "cue-event",
            EventView {
                at: e.at,
                cue: e.cue.clone(),
                list: e.list.clone(),
                kind: kind_name(&e.kind),
            },
        );
    }
}

fn status(live: &Live) -> StatusView {
    let engine = &live.runner.engine;
    let heard = show_time(live.output.frame(), live.output.rate, 0.0);
    // The engine runs a little ahead of the speakers: show what's heard.
    let behind = (engine.now - heard).max(0.0);
    StatusView {
        now: heard,
        playheads: engine.playheads.clone(),
        running: engine
            .status()
            .into_iter()
            .map(|s| RunView {
                elapsed: if s.paused {
                    s.elapsed
                } else {
                    s.elapsed - behind
                },
                cue: s.cue,
                list: s.list,
                paused: s.paused,
                acting: s.acting,
                stopping: s.stopping,
                duration: s.duration,
            })
            .collect(),
    }
}
