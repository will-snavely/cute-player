//! The control thread: owns the show's engine, mixer queues and sound devices.
//!
//! The engine and the device stream can't move between threads, so everything
//! about a running show lives here. The window talks to it over a channel, and
//! hears back through events: `cue-event` for each thing that happens, `status`
//! about 30 times a second, `player-error` for problems. Display windows hear
//! `video` (see video.rs).

use crate::editing::{self, CueDetail, Db, SetupDetail};
use crate::osc;
use crate::video::{self, Shared};
use cute_audio::output::{self, Output};
use cute_audio::patch::{self, Follower};
use cute_audio::{
    LoadedMedia, Loading, MediaFiles, SlotRoute, engine_for, load_more_media, show_time,
};
use cute_engine::Runner;
pub use cute_engine::edit::Spot;
use cute_engine::edit::{self, Document, Edit};
use cute_engine::show::{ContinueMode, Cue, CueKind, Show};
use cute_engine::showfile::{SaveError, ShowFile};
use cute_engine::{Engine, Event, EventKind};
use cute_video::VideoOutput;
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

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
    /// A key pressed in the window: starts the cues it's the shortcut of
    /// (their hotkey triggers), not moving the standby.
    Key(String),
    /// Ride a running cue's level live ("level" or "outputs.{output}.level"):
    /// this playback only, not the show (see `Change::Keep`).
    Ride {
        cue: String,
        key: String,
        db: f64,
    },
    /// Change the open show's cues (see `cute_engine::edit`): running cues
    /// play on as they started; edits apply from each cue's next start.
    Edit {
        change: Change,
        reply: Sender<Result<EditView, String>>,
    },
    /// Write the show file. `overwrite`: even if it changed on disk.
    Save {
        overwrite: bool,
        reply: Sender<Result<EditView, SaveProblem>>,
    },
    /// A cue's fields, as edited, for the inspector.
    Detail {
        cue: String,
        reply: Sender<Result<CueDetail, String>>,
    },
    /// The show's setup, as edited, for the Show Setup window.
    Setup {
        reply: Sender<Result<SetupDetail, String>>,
    },
    /// The cue list the window shows: the one remote GO and standby moves act on.
    ShowList(String),
    /// A remote control's command or question (see `osc`): its data, if any.
    Osc {
        call: osc::Call,
        reply: Sender<Result<Option<serde_json::Value>, String>>,
    },
}

/// What an edit command does.
pub enum Change {
    Edit(Edit),
    /// Store the levels ridden on a running cue in the cue (one undo).
    Keep(String),
    /// Add a cue of a type after another (or at the end of a list), with a
    /// file for audio, video and image cues (a path as picked). Not while
    /// cues run.
    Add {
        list: String,
        after: Option<String>,
        kind: String,
        file: Option<String>,
    },
    /// Add media cues for files (each its kind, audio, video or image, and a
    /// path as dropped) one after another at a spot, or at the end of the
    /// list; numbered to fit there. One undo. Not while cues run.
    AddFiles {
        list: String,
        to: Option<Spot>,
        files: Vec<(String, String)>,
    },
    // These act on the cues selected: one or several, each a group with its
    // cues. Not while cues run.
    /// Delete the cues.
    Delete(Vec<String>),
    /// Move the cues to one place, together.
    Move {
        cues: Vec<String>,
        to: Spot,
    },
    /// Move Up (or Down): past the cue before the first (after the last) at
    /// its level, or out of its group; the cues go together.
    Nudge {
        cues: Vec<String>,
        up: bool,
    },
    /// Put the cues in one new group, which is then the cue to select.
    Group(Vec<String>),
    /// Replace groups with their cues.
    Ungroup(Vec<String>),
    /// Copy the cues together just after the last of them; the copies are
    /// then the cues to select.
    Duplicate(Vec<String>),
    /// Give a media cue another file (a path as picked); it's loaded again.
    File {
        cue: String,
        file: String,
    },
    /// Add an empty cue list, last, named `List N` (the view's `added_list`).
    AddList,
    /// Name a cue list (blank: no name).
    RenameList {
        list: String,
        name: String,
    },
    /// Delete a cue list with its cues. Not while cues run.
    DeleteList(String),
    Undo,
    Redo,
}

/// A show read and its media loaded, off the control thread (decoding takes a while).
pub struct Loaded {
    source: Source,
    editing: Editing,
}

/// The show as loaded, to play it again on another device without
/// decoding. Cloning shares the decoded sounds.
#[derive(Clone)]
struct Source {
    show: Show,
    media: LoadedMedia,
    path: PathBuf,
    media_folder: Option<PathBuf>,
    /// How its sounds were loaded (and are again, after an edit).
    loading: Loading,
}

/// The show's file and the document read from it, with its edits.
struct Editing {
    file: ShowFile,
    doc: Document,
}

/// The show after an edit, undo, redo or save.
#[derive(Serialize, Clone)]
pub struct EditView {
    pub title: String,
    pub lists: Vec<ListView>,
    /// Edited since it was opened or last saved.
    pub changed: bool,
    pub can_undo: bool,
    pub can_redo: bool,
    /// The cue just added, to select.
    pub added: Option<String>,
    /// All the cues just made, when several were (duplicated), to select.
    pub added_all: Vec<String>,
    /// The cue list the edit made (to show it).
    pub added_list: Option<String>,
    /// The show as reopened, when the edit reopened it (its interfaces,
    /// patch and warnings may have changed with its setup).
    pub reopened: Option<Box<ShowView>>,
    /// Displays renamed (old, new): the window moves their saved places.
    pub display_renames: Vec<(String, String)>,
}

/// Why the show wasn't saved.
#[derive(Serialize, Clone, Debug)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SaveProblem {
    /// The file changed on disk since it was opened: save again with
    /// `overwrite` (what's there now is kept as the `.bak`).
    ChangedOnDisk {
        message: String,
        backup: String,
    },
    Failed {
        message: String,
    },
}

/// The device patch (cute-audio's): chosen in the window, saved there per show.
pub use cute_audio::patch::{Patch, PatchHow};

/// A patch for a show opened without one: by the names of the devices
/// connected now (see `cute_audio::patch::auto_patch`).
pub fn auto_patch(show: &Show, fallback: Option<String>) -> (Patch, PatchHow) {
    patch::auto_patch(show, &output::devices().unwrap_or_default(), fallback)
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
    /// The interface it plays on, if not the main one.
    pub device: Option<String>,
}

/// An interface the show plays on.
#[derive(Serialize, Clone)]
pub struct InterfaceView {
    pub name: String,
    pub rate: u32,
    pub channels: usize,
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
        &self.source.show
    }
}

/// Read a show and load its media, looking in `media_folder` first;
/// sounds longer than `stream_over` seconds stream (never, if None).
pub fn load(
    path: &Path,
    media_folder: Option<PathBuf>,
    stream_over: Option<f64>,
) -> Result<Loaded, OpenError> {
    let loading = Loading::Stream(stream_over.unwrap_or(f64::INFINITY));
    let (file, doc) = ShowFile::read(path)?;
    let show = doc.show().clone();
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
    let media = load_more_media(&show, &files, &LoadedMedia::default(), loading)
        .map_err(|errors| errors.join("\n"))?;
    Ok(Loaded {
        source: Source {
            show,
            media,
            path: path.to_path_buf(),
            media_folder,
            loading,
        },
        editing: Editing { file, doc },
    })
}

#[derive(Serialize, Clone)]
pub struct ShowView {
    pub title: String,
    pub path: String,
    /// The chosen media folder (None: media is beside the show).
    pub media_folder: Option<String>,
    /// The main interface.
    pub device: String,
    pub rate: u32,
    pub channels: usize,
    /// Every interface it plays on, the main one first.
    pub interfaces: Vec<InterfaceView>,
    pub patch: PatchView,
    /// How many video displays the show has (0: no pictures).
    pub displays: usize,
    pub lists: Vec<ListView>,
    pub warnings: Vec<String>,
    /// Problems placing the display windows (a monitor that isn't
    /// connected...): apart, since placing them again replaces these.
    pub display_warnings: Vec<String>,
    /// Edited since it was opened or last saved (kept across a new patch).
    pub changed: bool,
    pub can_undo: bool,
    pub can_redo: bool,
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
    /// Its keyboard shortcuts (hotkey triggers), normalized: `shift+t`. The
    /// window edits the first.
    pub hotkeys: Vec<String>,
}

#[derive(Serialize, Clone)]
struct EventView {
    at: f64,
    cue: Option<String>,
    list: Option<String>,
    kind: &'static str,
    /// A script's log output, or its error message (naming the cue and line).
    text: Option<String>,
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
    /// A sounding cue's main level and send levels, to ride.
    levels: Vec<LevelView>,
}

#[derive(Serialize, Clone)]
struct LevelView {
    /// "level" or "outputs.{output}.level": what `ride` takes.
    key: String,
    output: Option<String>,
    db: Db,
    /// Ridden, and not taken over by a fade since: what Keep stores.
    ridden: bool,
}

#[derive(Serialize, Clone)]
struct StatusView {
    /// Show time, as heard.
    now: f64,
    playheads: Vec<(String, Option<String>)>,
    running: Vec<RunView>,
    /// How the other interfaces keep time with the main one.
    followers: Vec<FollowerView>,
}

#[derive(Serialize, Clone)]
struct FollowerView {
    name: String,
    /// Milliseconds ahead of the main interface, as heard (None: not measured yet).
    gap_ms: Option<f64>,
    /// Its speed trim, in parts per million.
    trim_ppm: f64,
    /// How often it has had to jump.
    jumps: u32,
}

/// Another interface, kept in time with the main one.
struct Live {
    runner: Runner,
    output: Output,
    followers: Vec<Follower>,
    first_list: String,
    /// The show as loaded (and edited), to play it again on another device
    /// without decoding.
    source: Source,
    editing: Editing,
    /// The device patch it plays with.
    patch: Patch,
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
    let mut shown: Option<String> = None;
    let mut last_status = Instant::now();
    loop {
        match rx.recv_timeout(TICK) {
            Ok(command) => handle(&app, &shared, &mut live, &mut shown, command),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        // Commands that came in together are handled before the next tick.
        while let Ok(command) = rx.try_recv() {
            handle(&app, &shared, &mut live, &mut shown, command);
        }
        let Some(show) = live.as_mut() else { continue };
        steer(show);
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

/// Keep the other interfaces in time with the main one.
fn steer(live: &mut Live) {
    patch::steer(&live.output, &mut live.followers);
}

fn handle(
    app: &AppHandle,
    shared: &Shared,
    live: &mut Option<Live>,
    shown: &mut Option<String>,
    command: Command,
) {
    let result = match command {
        Command::ShowList(list) => {
            *shown = Some(list);
            return;
        }
        Command::Osc { call, reply } => {
            let result = match live.as_mut() {
                None if call == osc::Call::Workspaces => Ok(Some(serde_json::json!([]))),
                None => Err("no show is open".to_string()),
                Some(show) => {
                    // The list shown, if it's in this show; else the first.
                    let list = shown
                        .clone()
                        .filter(|l| show.runner.engine.show.cue_lists.iter().any(|c| c.id == *l))
                        .unwrap_or_else(|| show.first_list.clone());
                    let answer = osc::answer(&mut show.runner.engine, &list, &call);
                    let events = show.runner.sync();
                    send_events(app, &events);
                    let _ = app.emit("status", status(show));
                    answer
                }
            };
            let _ = reply.send(result);
            return;
        }
        Command::Open {
            loaded,
            patch,
            how,
            reply,
        } => {
            // Let the old show's device go first: some systems allow one stream.
            *live = None;
            let Loaded { source, editing } = *loaded;
            let opened = open(app, shared, source, editing, patch, how);
            let view = opened
                .map(|(new, view)| {
                    *live = Some(new);
                    view
                })
                .map_err(|(e, _)| e);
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
        Command::Edit { change, reply } => {
            let _ = reply.send(edited(app, shared, live, change));
            return;
        }
        Command::Save { overwrite, reply } => {
            let result = match live.as_mut() {
                Some(show) => save(show, overwrite),
                None => Err(SaveProblem::Failed {
                    message: "no show is open".to_string(),
                }),
            };
            let _ = reply.send(result);
            return;
        }
        Command::Detail { cue, reply } => {
            let result = match live.as_ref() {
                Some(show) => editing::detail(&show.editing.doc, &show.source.media, &cue),
                None => Err("no show is open".to_string()),
            };
            let _ = reply.send(result);
            return;
        }
        Command::Setup { reply } => {
            let result = match live.as_ref() {
                Some(show) => Ok(editing::setup_detail(&show.editing.doc)),
                None => Err("no show is open".to_string()),
            };
            let _ = reply.send(result);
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
                Command::Key(key) => engine.key(&key),
                // A fader moved just as its cue ended is nothing to report.
                Command::Ride { cue, key, db } if engine.active().contains(&cue) => {
                    engine.ride(&cue, &key, db)
                }
                Command::Ride { .. } => Ok(()),
                Command::Open { .. }
                | Command::Close
                | Command::SetPatch { .. }
                | Command::Edit { .. }
                | Command::Save { .. }
                | Command::Detail { .. }
                | Command::Setup { .. }
                | Command::ShowList(_)
                | Command::Osc { .. } => unreachable!("handled above"),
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
    let playheads = current.runner.engine.playheads.clone();
    // Let the old device go first: some systems allow one stream.
    let Live {
        source,
        editing,
        patch: before,
        ..
    } = live.take().expect("checked above");
    let reopened = match open(app, shared, source.clone(), editing, patch, PatchHow::Saved) {
        Ok(opened) => Ok(opened),
        // Back to the patch it had, so the show (and its edits) stay open.
        Err((e, editing)) => match open(app, shared, source, *editing, before, PatchHow::Saved) {
            Ok((old, _)) => {
                *live = Some(old);
                restore(live, playheads);
                return Err(format!("{e} (kept the patch it had)"));
            }
            Err((again, _)) => Err(format!("{e}; reopening as it was: {again}")),
        },
    };
    let (new, view) = reopened?;
    *live = Some(new);
    restore(live, playheads);
    Ok(view)
}

fn restore(live: &mut Option<Live>, playheads: Vec<(String, Option<String>)>) {
    if let Some(show) = live {
        for (list, cue) in playheads {
            let _ = show.runner.engine.set_playhead(&list, cue.as_deref());
        }
    }
}

/// Make an edit, undo or redo: in the document, then in the engine (which
/// may refuse it: then it isn't made).
///
/// An edit that changes which cues there are (or an undo or redo of one)
/// needs nothing running: the show is reopened on its devices with the
/// new cues, their media loaded, each list's standby kept.
fn edited(
    app: &AppHandle,
    shared: &Shared,
    live: &mut Option<Live>,
    change: Change,
) -> Result<EditView, String> {
    let current = live.as_mut().ok_or("no show is open")?;
    let displays_before = display_ids(&current.runner.engine.show);
    let mut added = None;
    let mut added_all = Vec::new();
    let mut added_list = None;
    let undoing = matches!(change, Change::Undo);
    let edit = match change {
        Change::Edit(edit) => Some(edit),
        Change::Keep(ref cue) => Some(keep(
            &current.runner.engine,
            current.editing.doc.show(),
            cue,
        )?),
        Change::Add {
            ref list,
            ref after,
            ref kind,
            ref file,
        } => {
            let (edit, id) = add_edit(current, list, after.clone(), kind, file.clone())?;
            added = Some(id);
            Some(edit)
        }
        Change::AddFiles {
            ref list,
            ref to,
            ref files,
        } => {
            let (edit, made) = add_files_edit(current, list, to.clone(), files)?;
            added = made.first().cloned();
            added_all = made;
            Some(edit)
        }
        Change::Delete(ref cues) => Some(Edit::DeleteAll { cues: cues.clone() }),
        Change::Move { ref cues, ref to } => Some(Edit::MoveAll {
            cues: cues.clone(),
            to: to.clone(),
        }),
        Change::Nudge { ref cues, up } => {
            let show = current.editing.doc.show();
            let picked = edit::outermost(show, cues).map_err(|e| e.to_string())?;
            let (end, _) = if up {
                &picked[0]
            } else {
                &picked[picked.len() - 1]
            };
            let to = edit::nudge(show, end, up).map_err(|e| e.to_string())?;
            Some(Edit::MoveAll {
                cues: cues.clone(),
                to,
            })
        }
        Change::Group(ref cues) => {
            let id = edit::new_id();
            let mut group = edit::new_cue("group", &id, "", None, None);
            if let Some(m) = group.as_mapping_mut() {
                m.insert("name".into(), "Group".into());
            }
            added = Some(id);
            Some(Edit::GroupAll {
                cues: cues.clone(),
                group,
            })
        }
        Change::Ungroup(ref groups) => Some(Edit::UngroupAll {
            groups: groups.clone(),
        }),
        Change::Duplicate(ref cues) => {
            let (edit, made) =
                edit::duplicate_all(&current.editing.doc, cues).map_err(|e| e.to_string())?;
            added = made.first().cloned();
            added_all = made;
            Some(edit)
        }
        Change::File { ref cue, ref file } => {
            let show = current.editing.doc.show();
            Some(Edit::File {
                cue: cue.clone(),
                file: show_file_path(file, &current.source, show),
            })
        }
        Change::AddList => {
            let id = edit::new_id();
            let name = next_list_name(current.editing.doc.show());
            added_list = Some(id.clone());
            Some(Edit::AddList {
                list: edit::new_list(&id, &name),
            })
        }
        Change::RenameList { ref list, ref name } => Some(Edit::ListName {
            list: list.clone(),
            name: Some(name.clone()),
        }),
        Change::DeleteList(ref list) => Some(Edit::DeleteList { list: list.clone() }),
        Change::Undo | Change::Redo => None,
    };
    let reopened = match edit {
        Some(edit) => {
            let Some(tried) = current
                .editing
                .doc
                .try_edit(&edit)
                .map_err(|e| e.to_string())?
            else {
                return Ok(edit_view(current));
            };
            let reopened = take_show(app, shared, live, tried.show().clone())?;
            live.as_mut()
                .expect("open after take_show")
                .editing
                .doc
                .commit(tried);
            reopened
        }
        None => {
            let doc = &mut current.editing.doc;
            let moved = if undoing { doc.undo() } else { doc.redo() }.cloned();
            match moved.map(|show| take_show(app, shared, live, show)) {
                Some(Err(e)) => {
                    let doc = &mut live.as_mut().expect("still open").editing.doc;
                    if undoing {
                        doc.redo();
                    } else {
                        doc.undo();
                    }
                    return Err(e);
                }
                Some(Ok(reopened)) => reopened,
                None => None,
            }
        }
    };
    let current = live.as_mut().expect("still open");
    current.source.show = current.editing.doc.show().clone();
    let events = current.runner.sync();
    send_events(app, &events);
    let mut view = edit_view(current);
    view.added = added;
    view.added_all = added_all;
    view.added_list = added_list;
    view.reopened = reopened.map(Box::new);
    view.display_renames = renamed(&displays_before, &display_ids(&current.runner.engine.show));
    Ok(view)
}

/// A new list's name: `List N`, the first not taken from the next number on.
fn next_list_name(show: &Show) -> String {
    (show.cue_lists.len() + 1..)
        .map(|n| format!("List {n}"))
        .find(|name| !show.cue_lists.iter().any(|l| &l.name == name))
        .expect("some number is free")
}

/// Play an edited show: in the running engine when its cues are the same
/// ones in the same places (and its audio setup the same), else by
/// reopening it (nothing may be running): then the show as reopened.
/// On failure nothing has changed, and the show stays open.
fn take_show(
    app: &AppHandle,
    shared: &Shared,
    live: &mut Option<Live>,
    show: Show,
) -> Result<Option<ShowView>, String> {
    let current = live.as_mut().ok_or("no show is open")?;
    let old = &current.runner.engine.show;
    let refiled = new_files(old, &show);
    let resetup = show.audio != old.audio;
    let restage = show.video != old.video;
    // Where a chosen media folder finds files depends on media_dir.
    let refolder = show.media_dir != old.media_dir;
    if refiled.is_empty() && !resetup && !restage && !refolder && show.same_shape(old) {
        current
            .runner
            .update_show(show)
            .map_err(|e| e.to_string())?;
        return Ok(None);
    }
    if !current.runner.engine.active().is_empty() {
        return Err(if resetup {
            "stop the show before changing its audio setup"
        } else if restage {
            "stop the show before changing its stages or displays"
        } else if refolder {
            "stop the show before changing its media folder"
        } else if refiled.is_empty() {
            "stop the show before adding, moving or deleting cues or cue lists"
        } else {
            "stop the show before changing a cue's file"
        }
        .to_string());
    }
    // A device renamed keeps where it plays on this computer.
    let mut new_patch = current.patch.clone();
    for (old_id, new_id) in renamed(&device_ids(old), &device_ids(&show)) {
        if let Some(slot) = new_patch.slots.remove(&old_id) {
            new_patch.slots.insert(new_id, slot);
        }
    }
    // And a display renamed, where it shows.
    let redisplayed = renamed(&display_ids(old), &display_ids(&show));
    move_placements(app, &redisplayed, false);
    let source = &current.source;
    let files = MediaFiles::new(&show, &source.path).with_folder(source.media_folder.clone());
    let mut known = source.media.clone();
    for cue in &refiled {
        known.forget(cue);
    }
    let media = load_more_media(&show, &files, &known, source.loading).map_err(|e| e.join("\n"))?;
    let before = current.runner.engine.playheads.clone();
    let playheads = standby_after(&before, &current.runner.engine.show, &show);
    // Let the old device go first: some systems allow one stream.
    let Live {
        source,
        editing,
        patch,
        ..
    } = live.take().expect("checked above");
    let edited = Source {
        show,
        media,
        ..source.clone()
    };
    match open(app, shared, edited, editing, new_patch, PatchHow::Saved) {
        Ok((new, view)) => {
            *live = Some(new);
            restore(live, playheads);
            Ok(Some(view))
        }
        // Back as it was, so the show (and its edits) stay open.
        Err((e, editing)) => {
            move_placements(app, &redisplayed, true);
            match open(app, shared, source, *editing, patch, PatchHow::Saved) {
                Ok((old, _)) => {
                    *live = Some(old);
                    restore(live, before);
                    Err(e)
                }
                Err((again, _)) => Err(format!("{e}; reopening as it was: {again}")),
            }
        }
    }
}

fn device_ids(show: &Show) -> Vec<String> {
    show.audio.devices.iter().map(|d| d.id.clone()).collect()
}

fn display_ids(show: &Show) -> Vec<String> {
    show.video.displays.iter().map(|d| d.id.clone()).collect()
}

/// Ids renamed in place (a new id where an old one was, the old one gone,
/// as many as before): (old, new).
fn renamed(before: &[String], after: &[String]) -> Vec<(String, String)> {
    if before.len() != after.len() {
        return Vec::new();
    }
    before
        .iter()
        .zip(after)
        .filter(|(b, a)| b != a && !after.contains(b) && !before.contains(a))
        .map(|(b, a)| (b.clone(), a.clone()))
        .collect()
}

/// Move renamed displays' places in the display patch (back, with `undo`).
fn move_placements(app: &AppHandle, renames: &[(String, String)], undo: bool) {
    if renames.is_empty() {
        return;
    }
    let placements = app.state::<video::Placements>();
    let mut guard = placements.0.lock().expect("placements lock");
    if let Some(patch) = guard.as_mut() {
        for (old, new) in renames {
            let (from, to) = if undo { (new, old) } else { (old, new) };
            if let Some(p) = patch.displays.remove(from) {
                patch.displays.insert(to.clone(), p);
            }
        }
    }
}

/// Cues in both shows whose media is another file in `new` (or the same
/// file found another way: a source instead).
fn new_files(old: &Show, new: &Show) -> Vec<String> {
    new.walk()
        .into_iter()
        .filter_map(|cue| {
            let now = cue.media()?;
            let before = old.find(&cue.id)?.media()?;
            (old.media_path(before) != new.media_path(now)).then(|| cue.id.clone())
        })
        .collect()
}

/// Each list's standby in a changed show: the same cue, or if it's gone the
/// next one after it (in the show as it was) that's still there.
fn standby_after(
    playheads: &[(String, Option<String>)],
    old: &Show,
    new: &Show,
) -> Vec<(String, Option<String>)> {
    playheads
        .iter()
        .map(|(list, cue)| {
            let kept = cue.as_ref().and_then(|cue| {
                if new.find(cue).is_some() {
                    return Some(cue.clone());
                }
                let order: Vec<&str> = old
                    .cue_lists
                    .iter()
                    .find(|l| &l.id == list)
                    .map(|l| flat(&l.cues))
                    .unwrap_or_default();
                let at = order.iter().position(|id| id == cue)?;
                order[at + 1..]
                    .iter()
                    .find(|id| new.find(id).is_some())
                    .map(|id| id.to_string())
            });
            (list.clone(), kept)
        })
        .collect()
}

fn flat(cues: &[Cue]) -> Vec<&str> {
    let mut out = Vec::new();
    for c in cues {
        out.push(c.id.as_str());
        out.extend(flat(c.children()));
    }
    out
}

/// Cue types the window can add (scripts are written in cute's editor;
/// the player doesn't run lights).
const ADDABLE: [&str; 10] = [
    "memo", "wait", "audio", "video", "image", "fade", "start", "stop", "pause", "group",
];

/// The edit that adds a cue, and its id: numbered after `after`, acting on
/// it when the type needs a target, its file as the show would write it.
fn add_edit(
    live: &Live,
    list: &str,
    after: Option<String>,
    kind: &str,
    file: Option<String>,
) -> Result<(Edit, String), String> {
    if !ADDABLE.contains(&kind) {
        return Err(format!("{kind} cues can't be added here"));
    }
    let show = live.editing.doc.show();
    let selected = after.as_deref().and_then(|a| show.find(a));
    let target = match kind {
        "start" | "stop" | "pause" => Some(
            selected
                .ok_or("select the cue it acts on first")?
                .id
                .clone(),
        ),
        "fade" => {
            let cue = selected.ok_or("select the cue it fades first")?;
            if !matches!(
                cue.kind,
                CueKind::Audio(_)
                    | CueKind::Video { .. }
                    | CueKind::Image { .. }
                    | CueKind::Group { .. }
            ) {
                return Err(format!(
                    "{} has nothing to fade: select an audio, video, image or group cue",
                    cue.label()
                ));
            }
            Some(cue.id.clone())
        }
        _ => None,
    };
    let picked = match kind {
        "audio" | "video" | "image" => Some(file.ok_or("choose the cue's file")?),
        _ => None,
    };
    let file = picked
        .as_deref()
        .map(|f| show_file_path(f, &live.source, show));
    let id = edit::new_id();
    let number = edit::next_number(show, list, after.as_deref());
    let cue = edit::new_cue(kind, &id, &number, file.as_deref(), target.as_deref());
    // A media cue is named after its file.
    let cue = named(cue, &picked.as_deref().map(file_stem).unwrap_or_default());
    Ok((
        Edit::Insert {
            list: list.to_string(),
            after,
            cue,
        },
        id,
    ))
}

/// The edit that adds a media cue for each file at a spot, and their ids.
fn add_files_edit(
    live: &Live,
    list: &str,
    to: Option<Spot>,
    files: &[(String, String)],
) -> Result<(Edit, Vec<String>), String> {
    if files.is_empty() {
        return Err("which files?".to_string());
    }
    let show = live.editing.doc.show();
    let numbers = edit::numbers_at(show, list, to.as_ref(), files.len());
    let mut cues = Vec::new();
    let mut made = Vec::new();
    for ((kind, file), number) in files.iter().zip(numbers) {
        if !matches!(kind.as_str(), "audio" | "video" | "image") {
            return Err(format!("{kind} cues don't have a file"));
        }
        let id = edit::new_id();
        let name = file_stem(file);
        let file = show_file_path(file, &live.source, show);
        cues.push(named(
            edit::new_cue(kind, &id, &number, Some(&file), None),
            &name,
        ));
        made.push(id);
    }
    Ok((
        Edit::InsertAt {
            list: list.to_string(),
            to,
            cues,
        },
        made,
    ))
}

/// A file's name without its folder or extension: a new media cue's name.
fn file_stem(path: &str) -> String {
    // Either separator, whichever system the path is from.
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    match name.rfind('.') {
        Some(dot) if dot > 0 => name[..dot].to_string(),
        _ => name.to_string(),
    }
}

/// A new cue with a name, written after its number (before its file), as
/// cute writes one. A blank name: as it was.
fn named(cue: serde_yaml_ng::Value, name: &str) -> serde_yaml_ng::Value {
    let serde_yaml_ng::Value::Mapping(m) = cue else {
        return cue;
    };
    if name.trim().is_empty() {
        return serde_yaml_ng::Value::Mapping(m);
    }
    let mut out = serde_yaml_ng::Mapping::new();
    for (k, v) in m {
        if k.as_str() == Some("file") {
            out.insert("name".into(), name.into());
        }
        out.insert(k, v);
    }
    if !out.contains_key("name") {
        out.insert("name".into(), name.into());
    }
    serde_yaml_ng::Value::Mapping(out)
}

/// A picked file as the show writes it: relative to the show's folder (with
/// /), or inside the chosen media folder as under `media_dir`, else whole.
fn show_file_path(picked: &str, source: &Source, show: &Show) -> String {
    let file = Path::new(picked);
    let relative = |base: &Path| {
        file.strip_prefix(base).ok().map(|r| {
            r.components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/")
        })
    };
    if let Some(r) = source.path.parent().and_then(relative) {
        return r;
    }
    if let Some(r) = source.media_folder.as_deref().and_then(relative) {
        let dir = show.media_dir.trim_end_matches('/');
        return if dir.is_empty() {
            r
        } else {
            format!("{dir}/{r}")
        };
    }
    picked.to_string()
}

/// The edit that stores a running cue's ridden levels in it. (A send to the
/// stand-in output of a show with none can't be stored.)
fn keep(engine: &Engine, show: &Show, cue: &str) -> Result<Edit, String> {
    let run = engine
        .status()
        .into_iter()
        .find(|s| s.cue == cue)
        .ok_or_else(|| format!("cue {cue:?} isn't running"))?;
    let ridden = run.levels.into_iter().filter(|l| l.ridden);
    let (mut level, mut sends) = (None, Vec::new());
    for l in ridden {
        match l.output {
            None => level = Some(l.db),
            Some(out) if show.output(&out).is_some() => sends.push((out, l.db)),
            Some(_) => {}
        }
    }
    if level.is_none() && sends.is_empty() {
        return Err("no level of this cue has been ridden".to_string());
    }
    Ok(Edit::Levels {
        cue: cue.to_string(),
        level,
        sends,
    })
}

fn save(live: &mut Live, overwrite: bool) -> Result<EditView, SaveProblem> {
    let Editing { file, doc } = &mut live.editing;
    file.save(doc, overwrite).map_err(|e| match e {
        SaveError::ChangedOnDisk => SaveProblem::ChangedOnDisk {
            message: e.to_string(),
            backup: file.backup_path().display().to_string(),
        },
        SaveError::Failed(message) => SaveProblem::Failed { message },
    })?;
    Ok(edit_view(live))
}

fn edit_view(live: &Live) -> EditView {
    let doc = &live.editing.doc;
    EditView {
        title: doc.show().title.clone(),
        lists: lists(doc.show(), &live.source.media),
        changed: doc.changed(),
        can_undo: doc.can_undo(),
        can_redo: doc.can_redo(),
        added: None,
        added_all: Vec::new(),
        added_list: None,
        reopened: None,
        display_renames: Vec::new(),
    }
}

fn lists(show: &Show, media: &LoadedMedia) -> Vec<ListView> {
    show.cue_lists
        .iter()
        .map(|l| ListView {
            id: l.id.clone(),
            name: l.name.clone(),
            cues: rows(&l.cues, 0, media),
        })
        .collect()
}

/// Open a show on its devices. On failure, the edits come back, to try again.
fn open(
    app: &AppHandle,
    shared: &Shared,
    source: Source,
    editing: Editing,
    patch: Patch,
    how: PatchHow,
) -> Result<(Live, ShowView), (String, Box<Editing>)> {
    match open_source(app, shared, &source, &patch, how) {
        Ok((runner, output, followers, first_list, mut view)) => {
            view.changed = editing.doc.changed();
            view.can_undo = editing.doc.can_undo();
            view.can_redo = editing.doc.can_redo();
            Ok((
                Live {
                    runner,
                    output,
                    followers,
                    first_list,
                    source,
                    editing,
                    patch,
                },
                view,
            ))
        }
        Err(e) => Err((e, Box::new(editing))),
    }
}

type Opened = (Runner, Output, Vec<Follower>, String, ShowView);

fn open_source(
    app: &AppHandle,
    shared: &Shared,
    source: &Source,
    patch: &Patch,
    how: PatchHow,
) -> Result<Opened, String> {
    let Source {
        show,
        media,
        path,
        media_folder,
        ..
    } = source.clone();
    let first_list = show
        .cue_lists
        .first()
        .map(|l| l.id.clone())
        .ok_or("the show has no cue lists")?;
    let devices = output::devices().unwrap_or_default();
    let interfaces = patch::open(&show, patch, &devices)?;
    let (rate, channels) = (interfaces.main.rate, interfaces.main.channels);
    let mut warnings = interfaces.warnings.clone();
    let routes = &interfaces.routes;
    let connected: Vec<String> = devices.iter().map(|d| d.name.to_lowercase()).collect();
    let patch_view = PatchView {
        device: patch.device.clone(),
        how,
        slots: cute_audio::slots(&show)
            .into_iter()
            .enumerate()
            .map(|(index, slot)| {
                let route = routes.get(&slot.id).copied().unwrap_or(SlotRoute {
                    play: index == 0,
                    ..SlotRoute::default()
                });
                let asked = patch.slots.get(&slot.id);
                let wanted = slot.name.trim().to_lowercase();
                SlotView {
                    device: asked.and_then(|s| s.device.clone()),
                    // As asked, even if that interface isn't here now.
                    play: asked.map_or(route.play, |s| s.play),
                    connected: !wanted.is_empty() && connected.iter().any(|c| c.contains(&wanted)),
                    first_channel: route.first_channel.unwrap_or(slot.lowest),
                    lowest: slot.lowest,
                    needs: slot.needs,
                    id: slot.id,
                    name: slot.name,
                }
            })
            .collect(),
    };
    warnings.extend(media.warnings.iter().cloned());
    warnings.extend(cute_video::warnings(&show));
    let mut view = ShowView {
        title: show.title.clone(),
        path: path.display().to_string(),
        media_folder: media_folder.map(|f| f.display().to_string()),
        device: interfaces.main.name.clone(),
        rate,
        channels,
        interfaces: interfaces
            .all()
            .map(|o| InterfaceView {
                name: o.name.clone(),
                rate: o.rate,
                channels: o.channels,
            })
            .collect(),
        patch: patch_view,
        displays: 0,
        lists: lists(&show, &media),
        warnings,
        display_warnings: Vec::new(),
        changed: false,
        can_undo: false,
        can_redo: false,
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
    let (audio, output, followers) = interfaces.play(media.clips.clone());
    let mut runner = Runner::new(engine).with(Box::new(audio));
    if let Some(output) = pictures {
        let setup = output.setup().clone();
        if let cute_video::Message::Setup { displays, .. } = &setup {
            view.displays = displays.len();
        }
        runner.add(Box::new(output));
        view.display_warnings = video::open_windows(app, Some(&setup));
    } else {
        video::close_windows(app);
    }
    view.warnings.extend(runner.unplayed());
    view.warnings.extend(runner.engine.show.script_note());
    Ok((runner, output, followers, first_list, view))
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
            hotkeys: cue
                .triggers
                .iter()
                .filter_map(|t| match t {
                    cute_engine::show::Trigger::Hotkey(key) => Some(key.clone()),
                    _ => None,
                })
                .collect(),
        });
        out.extend(rows(cue.children(), depth + 1, media));
    }
    out
}

fn send_events(app: &AppHandle, events: &[Event]) {
    for e in events {
        let text = match &e.kind {
            EventKind::Values(_) | EventKind::Look(_) => continue,
            EventKind::Log(text) | EventKind::Error(text) => Some(text.clone()),
            _ => None,
        };
        let _ = app.emit(
            "cue-event",
            EventView {
                at: e.at,
                cue: e.cue.clone(),
                list: e.list.clone(),
                kind: e.kind.name(),
                text,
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
                levels: s
                    .levels
                    .into_iter()
                    .map(|l| LevelView {
                        key: l.key,
                        output: l.output,
                        db: Db(l.db),
                        ridden: l.ridden,
                    })
                    .collect(),
            })
            .collect(),
        followers: live
            .followers
            .iter()
            .map(|f| FollowerView {
                name: f.output.name.clone(),
                gap_ms: f.sync.gap().map(|g| g * 1000.0),
                trim_ppm: (f.sync.speed() - 1.0) * 1e6,
                jumps: f.sync.jumps(),
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_media_cue_is_named_after_its_file_before_its_file_field() {
        assert_eq!(file_stem(r"C:\shows\media\Door Slam.wav"), "Door Slam");
        assert_eq!(file_stem("media/rain.final.mp3"), "rain.final");
        let cue = named(
            edit::new_cue("audio", "x", "4", Some("media/door.wav"), None),
            "door",
        );
        let keys: Vec<_> = cue
            .as_mapping()
            .unwrap()
            .keys()
            .map(|k| k.as_str().unwrap())
            .collect();
        assert_eq!(keys, ["type", "id", "number", "name", "file"]);
        assert_eq!(cue["name"].as_str(), Some("door"));
        let memo = named(edit::new_cue("memo", "m", "", None, None), "");
        assert!(memo.get("name").is_none());
    }
}
