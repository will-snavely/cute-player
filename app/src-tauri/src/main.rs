//! cute player: the desktop app. The window is a web page (../src); this is
//! the native side, which plays the show.

// No console window behind the app on Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod control;

use control::{Command, OpenError, ShowView};
use serde::Serialize;
use std::path::PathBuf;
use std::sync::mpsc::{self, Sender};
use tauri::{Manager, State};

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
/// open keeps playing until the new one is ready.
#[tauri::command(async)]
fn open_show(
    control: State<'_, Control>,
    path: String,
    device: Option<String>,
    media_folder: Option<String>,
) -> Result<ShowView, OpenError> {
    let loaded = control::load(&PathBuf::from(path), media_folder.map(PathBuf::from))?;
    let (reply, answer) = mpsc::channel();
    control.send(Command::Open {
        loaded: Box::new(loaded),
        device,
        reply,
    })?;
    Ok(answer
        .recv()
        .map_err(|_| "the player stopped while opening the show".to_string())??)
}

/// Play the open show on another output device (None: the system default).
#[tauri::command(async)]
fn set_device(control: State<'_, Control>, device: Option<String>) -> Result<ShowView, String> {
    let (reply, answer) = mpsc::channel();
    control.send(Command::SetDevice { device, reply })?;
    answer
        .recv()
        .map_err(|_| "the player stopped while changing device".to_string())?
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

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let control = control::spawn(app.handle().clone());
            app.manage(Control(control));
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
            set_device,
            initial_show,
            close_show,
            devices,
            go,
            start,
            stop,
            stop_all,
            pause,
            resume,
            standby
        ])
        .run(tauri::generate_context!())
        .expect("error while running cute player");
}
