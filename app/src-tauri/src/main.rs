//! cute player: the desktop app. The window is a web page (../src); this is
//! the native side, which plays the show.

// No console window behind the app on Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod control;
mod editing;
mod osc;
mod video;

use control::{Command, EditView, OpenError, Patch, PatchHow, SaveProblem, ShowView};
use cute_audio::patch_file::{self, PatchFile};
use editing::{CueDetail, EditRequest, SetupDetail, SetupRequest};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender};
use tauri::{AppHandle, Manager, State};

struct Control(Sender<Command>);

/// A show named on the command line (`cute-player-app show.yaml`), opened at start.
struct Initial(Option<String>);

impl Control {
    fn send(&self, command: Command) -> Result<(), String> {
        self.0
            .send(command)
            .map_err(|_| "the player has stopped: restart the app".to_string())
    }
}

#[derive(Serialize)]
struct Device {
    name: String,
    channels: u16,
    rate: u32,
    default: bool,
}

/// Load a show and decode its sounds (here, off the main and control threads),
/// then hand it to the control thread, which opens the device. A show already
/// open keeps playing until the new one is ready. `patch`: the one saved for
/// this show; without one, the show's device names are matched to what's
/// connected, or else `fallback_device` plays. Sounds longer than
/// `stream_over` seconds stream from disk (none, if None).
#[tauri::command(async)]
#[allow(clippy::too_many_arguments)] // each is a field the window sends
fn open_show(
    control: State<'_, Control>,
    path: String,
    media_folder: Option<String>,
    patch: Option<Patch>,
    fallback_device: Option<String>,
    display_patch: Option<video::DisplayPatch>,
    stream_over: Option<f64>,
    placements: State<'_, video::Placements>,
) -> Result<ShowView, OpenError> {
    let loaded = control::load(
        &PathBuf::from(path),
        media_folder.map(PathBuf::from),
        stream_over,
    )?;
    // Read by the control thread as it opens the show's display windows.
    *placements.0.lock().expect("placements lock") = display_patch;
    let (patch, how) = match patch {
        Some(p) => (p, PatchHow::Saved),
        None => control::auto_patch(loaded.show(), fallback_device),
    };
    let (reply, answer) = mpsc::channel();
    control.send(Command::Open {
        loaded: Box::new(loaded),
        patch,
        how,
        reply,
    })?;
    Ok(answer
        .recv()
        .map_err(|_| "the player stopped while opening the show".to_string())??)
}

/// Play the open show with another device patch.
#[tauri::command(async)]
fn set_patch(control: State<'_, Control>, patch: Patch) -> Result<ShowView, String> {
    let (reply, answer) = mpsc::channel();
    control.send(Command::SetPatch { patch, reply })?;
    answer
        .recv()
        .map_err(|_| "the player stopped while changing device".to_string())?
}

fn ask_edit(control: &Control, change: control::Change) -> Result<EditView, String> {
    let (reply, answer) = mpsc::channel();
    control.send(Command::Edit { change, reply })?;
    answer
        .recv()
        .map_err(|_| "the player stopped while editing".to_string())?
}

/// Change a cue of the open show (the window keeps the result to save).
#[tauri::command(async)]
fn edit_cue(control: State<'_, Control>, edit: EditRequest) -> Result<EditView, String> {
    ask_edit(&control, control::Change::Edit(edit.into()))
}

/// Change the open show's setup: its title and media folder, audio outputs
/// and devices. A change to its audio or media folder reopens it (not while
/// cues run).
#[tauri::command(async)]
fn edit_setup(control: State<'_, Control>, edit: SetupRequest) -> Result<EditView, String> {
    ask_edit(&control, control::Change::Edit(edit.into()))
}

/// The open show's setup, as edited, for the Show Setup window.
#[tauri::command(async)]
fn setup_detail(control: State<'_, Control>) -> Result<SetupDetail, String> {
    let (reply, answer) = mpsc::channel();
    control.send(Command::Setup { reply })?;
    answer
        .recv()
        .map_err(|_| "the player stopped".to_string())?
}

/// Store the levels ridden on a running cue in the cue: an edit, undone and saved like any.
#[tauri::command(async)]
fn keep_levels(control: State<'_, Control>, cue: String) -> Result<EditView, String> {
    ask_edit(&control, control::Change::Keep(cue))
}

/// Add a cue of `kind` after `after` (or at the end of `list`): numbered to
/// fit, acting on `after` for fades, starts, stops and pauses; `file` is the
/// picked file for audio, video and image cues. Not while cues run.
#[tauri::command(async)]
fn add_cue(
    control: State<'_, Control>,
    list: String,
    after: Option<String>,
    kind: String,
    file: Option<String>,
) -> Result<EditView, String> {
    ask_edit(
        &control,
        control::Change::Add {
            list,
            after,
            kind,
            file,
        },
    )
}

// The cue commands below act on the cues selected, one or several (each a
// group with its cues, one undo for all); not while cues run.

/// Delete cues; refused while cues not among them point at them.
#[tauri::command(async)]
fn delete_cues(control: State<'_, Control>, cues: Vec<String>) -> Result<EditView, String> {
    ask_edit(&control, control::Change::Delete(cues))
}

/// Where the window moves a cue: `{"before": id}`, `{"after": id}` or
/// `{"into": group}` (last in it).
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum SpotRequest {
    Before(String),
    After(String),
    Into(String),
}

impl From<SpotRequest> for control::Spot {
    fn from(to: SpotRequest) -> Self {
        match to {
            SpotRequest::Before(id) => control::Spot::Before(id),
            SpotRequest::After(id) => control::Spot::After(id),
            SpotRequest::Into(id) => control::Spot::Into(id),
        }
    }
}

/// A file dropped on the window, for a cue: its kind (`audio`, `video`,
/// `image`) and path.
#[derive(Deserialize)]
struct DroppedFile {
    kind: String,
    path: String,
}

/// Add a media cue for each file, one after another, at a spot in `list`
/// (at its end if none): the view's `added_all`. Not while cues run.
#[tauri::command(async)]
fn add_files(
    control: State<'_, Control>,
    list: String,
    to: Option<SpotRequest>,
    files: Vec<DroppedFile>,
) -> Result<EditView, String> {
    ask_edit(
        &control,
        control::Change::AddFiles {
            list,
            to: to.map(Into::into),
            files: files.into_iter().map(|f| (f.kind, f.path)).collect(),
        },
    )
}

/// Move cues to one place, together, in the order they're in.
#[tauri::command(async)]
fn move_cues(
    control: State<'_, Control>,
    cues: Vec<String>,
    to: SpotRequest,
) -> Result<EditView, String> {
    ask_edit(
        &control,
        control::Change::Move {
            cues,
            to: to.into(),
        },
    )
}

/// Move Up (`up`) or Down: the cues together, past the next cue at the
/// level of the first (last), or out of its group.
#[tauri::command(async)]
fn nudge_cues(
    control: State<'_, Control>,
    cues: Vec<String>,
    up: bool,
) -> Result<EditView, String> {
    ask_edit(&control, control::Change::Nudge { cues, up })
}

/// Put cues in one new group (the view's `added`).
#[tauri::command(async)]
fn group_cues(control: State<'_, Control>, cues: Vec<String>) -> Result<EditView, String> {
    ask_edit(&control, control::Change::Group(cues))
}

/// Replace groups with their cues; refused while others point at a group.
#[tauri::command(async)]
fn ungroup_cues(control: State<'_, Control>, cues: Vec<String>) -> Result<EditView, String> {
    ask_edit(&control, control::Change::Ungroup(cues))
}

/// Copy cues together just after the last of them (the view's `added_all`).
#[tauri::command(async)]
fn duplicate_cues(control: State<'_, Control>, cues: Vec<String>) -> Result<EditView, String> {
    ask_edit(&control, control::Change::Duplicate(cues))
}

/// Give a media cue another file (as picked); not while cues run.
#[tauri::command(async)]
fn change_file(control: State<'_, Control>, cue: String, file: String) -> Result<EditView, String> {
    ask_edit(&control, control::Change::File { cue, file })
}

/// Write a new blank show at `path` (as picked in the save dialog), to be
/// opened next with `open_show`.
#[tauri::command(async)]
fn new_show(path: String) -> Result<(), String> {
    cute_engine::showfile::create(std::path::Path::new(&path))
}

/// Add an empty cue list, last (the view's `added_list`). Not while cues run.
#[tauri::command(async)]
fn add_list(control: State<'_, Control>) -> Result<EditView, String> {
    ask_edit(&control, control::Change::AddList)
}

/// Name a cue list (blank: no name).
#[tauri::command(async)]
fn rename_list(
    control: State<'_, Control>,
    list: String,
    name: String,
) -> Result<EditView, String> {
    ask_edit(&control, control::Change::RenameList { list, name })
}

/// Delete a cue list with its cues; refused for the last list, while cues
/// elsewhere point at its cues, or while cues run.
#[tauri::command(async)]
fn delete_list(control: State<'_, Control>, list: String) -> Result<EditView, String> {
    ask_edit(&control, control::Change::DeleteList(list))
}

#[tauri::command(async)]
fn undo_edit(control: State<'_, Control>) -> Result<EditView, String> {
    ask_edit(&control, control::Change::Undo)
}

#[tauri::command(async)]
fn redo_edit(control: State<'_, Control>) -> Result<EditView, String> {
    ask_edit(&control, control::Change::Redo)
}

/// Write the open show's file, as cute writes it.
#[tauri::command(async)]
fn save_show(control: State<'_, Control>, overwrite: bool) -> Result<EditView, SaveProblem> {
    let (reply, answer) = mpsc::channel();
    let failed = |message: String| SaveProblem::Failed { message };
    control
        .send(Command::Save { overwrite, reply })
        .map_err(failed)?;
    answer
        .recv()
        .map_err(|_| failed("the player stopped while saving".to_string()))?
}

/// A cue's fields, as edited, for the inspector.
#[tauri::command(async)]
fn cue_detail(control: State<'_, Control>, cue: String) -> Result<CueDetail, String> {
    let (reply, answer) = mpsc::channel();
    control.send(Command::Detail { cue, reply })?;
    answer
        .recv()
        .map_err(|_| "the player stopped".to_string())?
}

#[tauri::command]
fn initial_show(initial: State<'_, Initial>) -> Option<String> {
    initial.0.clone()
}

#[tauri::command]
fn close_show(control: State<'_, Control>) -> Result<(), String> {
    control.send(Command::Close)
}

#[tauri::command(async)]
fn devices() -> Result<Vec<Device>, String> {
    Ok(cute_audio::output::devices()?
        .into_iter()
        .map(|d| Device {
            name: d.name,
            channels: d.channels,
            rate: d.rate,
            default: d.default,
        })
        .collect())
}

/// A display window's first question: the stages, and what's showing now.
#[tauri::command]
fn video_hello(shared: State<'_, video::Shared>) -> cute_video::Batch {
    shared.catch_up()
}

/// A display window couldn't load a picture: tell the operator.
#[tauri::command]
fn display_problem(app: AppHandle, message: String) {
    use tauri::Emitter;
    let _ = app.emit_to("main", "player-error", message);
}

/// The open show's displays, the monitors, and where each display shows.
#[tauri::command(async)]
fn display_patch(app: AppHandle, shared: State<'_, video::Shared>) -> video::DisplayPatchView {
    let batch = shared.catch_up();
    video::patch_view(&app, batch.messages.first())
}

#[derive(Serialize)]
struct DisplayPatchResult {
    view: video::DisplayPatchView,
    warnings: Vec<String>,
}

/// Place the open show's displays by `patch` (None: by the show's monitor
/// names), moving windows already open. Fine while cues run.
#[tauri::command(async)]
fn set_display_patch(
    app: AppHandle,
    shared: State<'_, video::Shared>,
    placements: State<'_, video::Placements>,
    patch: Option<video::DisplayPatch>,
) -> DisplayPatchResult {
    *placements.0.lock().expect("placements lock") = patch;
    let batch = shared.catch_up();
    let setup = batch.messages.first();
    let warnings = match setup {
        Some(setup @ cute_video::Message::Setup { .. }) => video::open_windows(&app, Some(setup)),
        _ => Vec::new(),
    };
    DisplayPatchResult {
        view: video::patch_view(&app, setup),
        warnings,
    }
}

/// Show each monitor's number and name on it for a few seconds. (Async: on
/// Windows, making a window in a synchronous command deadlocks.)
#[tauri::command(async)]
fn identify_monitors(app: AppHandle) -> Result<(), String> {
    video::identify(&app)
}

/// Reopen display windows that were closed. Returns warnings.
#[tauri::command(async)]
fn show_displays(app: AppHandle, shared: State<'_, video::Shared>) -> Vec<String> {
    let batch = shared.catch_up();
    match batch.messages.first() {
        Some(setup @ cute_video::Message::Setup { .. }) => video::open_windows(&app, Some(setup)),
        _ => vec!["The show has no pictures to show.".to_string()],
    }
}

/// A patch file as the app writes it: the audio patch, and display id ->
/// placement.
type AppPatchFile = PatchFile<BTreeMap<String, video::Placement>>;

/// A patch file, read.
#[derive(Serialize)]
struct PatchFileView {
    path: String,
    /// The show it was made for (its title), if it says.
    show: String,
    audio: Option<Patch>,
    displays: Option<video::DisplayPatch>,
}

#[tauri::command(async)]
fn read_patch_file(path: String) -> Result<PatchFileView, String> {
    let file: AppPatchFile = patch_file::read(Path::new(&path))?;
    Ok(PatchFileView {
        path,
        show: file.show,
        audio: file.audio,
        displays: file.displays.map(|d| video::DisplayPatch {
            displays: d.into_iter().collect(),
        }),
    })
}

/// The patch file beside a show (`show.patch.yaml`), if there is one.
#[tauri::command(async)]
fn patch_beside(show: String) -> Option<String> {
    let path = patch_file::beside(Path::new(&show));
    path.is_file().then(|| path.display().to_string())
}

/// The patch file to suggest saving as, for a show.
#[tauri::command]
fn patch_file_for(show: String) -> String {
    patch_file::beside(Path::new(&show)).display().to_string()
}

/// Save the open show's patch: `audio`, and where its displays show now.
#[tauri::command(async)]
fn save_patch_file(
    app: AppHandle,
    shared: State<'_, video::Shared>,
    path: String,
    title: String,
    audio: Patch,
) -> Result<(), String> {
    let batch = shared.catch_up();
    let view = video::patch_view(&app, batch.messages.first());
    let file: AppPatchFile = PatchFile::new(&title, Some(audio), video::placements_now(&view));
    patch_file::write(Path::new(&path), &file)
}

#[tauri::command]
fn go(control: State<'_, Control>, list: Option<String>) -> Result<(), String> {
    control.send(Command::Go(list))
}

#[tauri::command]
fn start(control: State<'_, Control>, cue: String) -> Result<(), String> {
    control.send(Command::Start(cue))
}

#[tauri::command]
fn stop(control: State<'_, Control>, cue: String) -> Result<(), String> {
    control.send(Command::Stop(cue))
}

#[tauri::command]
fn stop_all(control: State<'_, Control>) -> Result<(), String> {
    control.send(Command::StopAll)
}

#[tauri::command]
fn pause(control: State<'_, Control>, cue: String) -> Result<(), String> {
    control.send(Command::Pause(cue))
}

#[tauri::command]
fn resume(control: State<'_, Control>, cue: String) -> Result<(), String> {
    control.send(Command::Resume(cue))
}

#[tauri::command]
fn standby(control: State<'_, Control>, list: String, cue: Option<String>) -> Result<(), String> {
    control.send(Command::Standby { list, cue })
}

/// A key pressed in the window (normalized: `shift+t`): starts the cues it's
/// the shortcut of.
#[tauri::command]
fn press_key(control: State<'_, Control>, key: String) -> Result<(), String> {
    control.send(Command::Key(key))
}

/// Ride a running cue's level live (this playback only). `db`: null for silence.
#[tauri::command]
fn ride(
    control: State<'_, Control>,
    cue: String,
    key: String,
    db: Option<f64>,
) -> Result<(), String> {
    let db = db.unwrap_or(f64::NEG_INFINITY);
    control.send(Command::Ride { cue, key, db })
}

/// Listen for remote control (or stop), as the settings say.
#[tauri::command(async)]
fn set_osc(
    app: AppHandle,
    control: State<'_, Control>,
    listener: State<'_, osc::Osc>,
    settings: osc::Settings,
) -> osc::Status {
    listener.set(app.clone(), control.0.clone(), settings)
}

/// The cue list the window shows (remote GO acts on it).
#[tauri::command]
fn show_list(control: State<'_, Control>, list: String) -> Result<(), String> {
    control.send(Command::ShowList(list))
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let shared = video::Shared::default();
            let control = control::spawn(app.handle().clone(), shared.clone());
            app.manage(Control(control));
            app.manage(shared);
            app.manage(video::Placements::default());
            app.manage(osc::Osc::default());
            let initial = std::env::args_os()
                .nth(1)
                .map(PathBuf::from)
                .filter(|p| p.is_file())
                .map(|p| std::path::absolute(&p).unwrap_or(p).display().to_string());
            app.manage(Initial(initial));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            open_show,
            set_osc,
            press_key,
            show_list,
            set_patch,
            edit_cue,
            keep_levels,
            add_cue,
            add_files,
            delete_cues,
            move_cues,
            nudge_cues,
            group_cues,
            ungroup_cues,
            duplicate_cues,
            change_file,
            new_show,
            add_list,
            rename_list,
            delete_list,
            undo_edit,
            redo_edit,
            save_show,
            cue_detail,
            edit_setup,
            setup_detail,
            initial_show,
            close_show,
            devices,
            video_hello,
            display_problem,
            show_displays,
            display_patch,
            set_display_patch,
            identify_monitors,
            read_patch_file,
            patch_beside,
            patch_file_for,
            save_patch_file,
            go,
            start,
            stop,
            stop_all,
            pause,
            resume,
            standby,
            ride
        ])
        .run(tauri::generate_context!())
        .expect("error while running cute player");
}
