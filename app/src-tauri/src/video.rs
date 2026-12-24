//! Display windows: one per video display, each a page (../display.html) that
//! draws its part of a stage from the video output's messages.
//!
//! Where each display shows is its placement: full screen on a monitor, in
//! an ordinary window (a preview), or not at all. The display patch, chosen
//! in the window and saved there per show, says; without one, a display
//! named after a monitor (as the system names it) fills that monitor and
//! the others get windows.

use cute_video::{Batch, DisplayView, Message, Replay};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{
    AppHandle, Emitter, EventTarget, Manager, Monitor, PhysicalPosition, PhysicalSize, WebviewUrl,
    WebviewWindowBuilder,
};

const PREFIX: &str = "display-";

/// A monitor, as the system places it: its name, and where it is on the desktop (physical pixels).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct MonitorRef {
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// A connected monitor, numbered left to right as Identify shows them.
#[derive(Serialize, Clone, Debug)]
pub struct MonitorInfo {
    #[serde(flatten)]
    pub at: MonitorRef,
    pub number: usize,
    pub primary: bool,
    pub scale: f64,
}

/// Where a display shows.
#[derive(Deserialize, Serialize, Clone, Debug, PartialEq)]
#[serde(tag = "show", rename_all = "snake_case")]
pub enum Placement {
    /// Full screen on this monitor.
    Monitor { monitor: MonitorRef },
    /// In an ordinary window.
    Window,
    /// Not shown.
    Off,
}

/// Display id -> where it shows. Displays not here are placed by the show's monitor names.
#[derive(Deserialize, Serialize, Clone, Debug, Default)]
pub struct DisplayPatch {
    #[serde(default)]
    pub displays: HashMap<String, Placement>,
}

/// The display patch in force: the one saved for the open show, if any.
#[derive(Default)]
pub struct Placements(pub Mutex<Option<DisplayPatch>>);

/// The connected monitors, left to right (then top to bottom).
pub fn monitors(app: &AppHandle) -> Vec<(Monitor, MonitorInfo)> {
    let primary = app.primary_monitor().ok().flatten();
    let mut list: Vec<Monitor> = app.available_monitors().unwrap_or_default();
    list.sort_by_key(|m| (m.position().x, m.position().y));
    list.into_iter()
        .enumerate()
        .map(|(i, m)| {
            let at = MonitorRef {
                name: m.name().cloned().unwrap_or_default(),
                x: m.position().x,
                y: m.position().y,
                width: m.size().width,
                height: m.size().height,
            };
            let info = MonitorInfo {
                primary: primary
                    .as_ref()
                    .is_some_and(|p| p.position() == m.position() && p.size() == m.size()),
                scale: m.scale_factor(),
                number: i + 1,
                at,
            };
            (m, info)
        })
        .collect()
}

/// The connected monitor a saved one means: the one in the same place at
/// the same size (names can change when monitors are plugged in again),
/// else the one by the same name.
pub fn find_monitor(monitors: &[MonitorInfo], wanted: &MonitorRef) -> Option<usize> {
    monitors
        .iter()
        .position(|m| {
            (m.at.x, m.at.y, m.at.width, m.at.height)
                == (wanted.x, wanted.y, wanted.width, wanted.height)
        })
        .or_else(|| {
            monitors.iter().position(|m| {
                !wanted.name.is_empty() && m.at.name.eq_ignore_ascii_case(&wanted.name)
            })
        })
}

/// The monitor a show's display name means: named exactly, else in part (ignoring case).
pub fn find_named(monitors: &[MonitorInfo], name: &str) -> Option<usize> {
    let wanted = name.trim().to_lowercase();
    if wanted.is_empty() {
        return None;
    }
    monitors
        .iter()
        .position(|m| m.at.name.to_lowercase() == wanted)
        .or_else(|| {
            monitors
                .iter()
                .position(|m| m.at.name.to_lowercase().contains(&wanted))
        })
}

/// Where a display shows now: on monitor `Some(index)`, in a window, or
/// not at all; and a problem, if it can't go where it should.
#[derive(Debug, Clone, PartialEq)]
pub enum Placed {
    Monitor(usize),
    Window(Option<String>),
    Off,
}

pub fn place(
    display: &DisplayView,
    patch: Option<&DisplayPatch>,
    monitors: &[MonitorInfo],
) -> Placed {
    let what = describe(display);
    match patch.and_then(|p| p.displays.get(&display.id)) {
        Some(Placement::Off) => Placed::Off,
        Some(Placement::Window) => Placed::Window(None),
        Some(Placement::Monitor { monitor }) => match find_monitor(monitors, monitor) {
            Some(i) => Placed::Monitor(i),
            None => Placed::Window(Some(format!(
                "{what} goes on the monitor {:?} ({}×{}), which isn't connected: showing it in a window.",
                monitor.name, monitor.width, monitor.height
            ))),
        },
        None => match find_named(monitors, &display.name) {
            Some(i) => Placed::Monitor(i),
            None if display.name.trim().is_empty() => Placed::Window(None),
            None => Placed::Window(Some(format!(
                "{what} wants the monitor {:?}, which isn't connected (monitors: {}): showing it in a window.",
                display.name,
                monitors
                    .iter()
                    .map(|m| m.at.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ))),
        },
    }
}

fn describe(display: &DisplayView) -> String {
    if display.id == "preview" {
        "The video preview".to_string()
    } else {
        format!("Display {:?}", display.id)
    }
}

/// The display patch as the window shows it.
#[derive(Serialize, Clone)]
pub struct DisplayPatchView {
    /// Whether a patch was saved for this show (else the show's monitor names decide).
    pub saved: bool,
    pub monitors: Vec<MonitorInfo>,
    pub displays: Vec<DisplaySlotView>,
}

#[derive(Serialize, Clone)]
pub struct DisplaySlotView {
    pub id: String,
    /// The monitor the show names for it ("" for none).
    pub name: String,
    /// Whether a monitor by that name is connected.
    pub named_connected: bool,
    pub stage: String,
    /// The size of the part of the stage it shows.
    pub width: u32,
    pub height: u32,
    /// "monitor", "window" or "off": where it shows now.
    pub show: &'static str,
    /// The monitor it's on (index into `monitors`).
    pub monitor: Option<usize>,
    /// The saved monitor it should be on, when that isn't connected.
    pub missing: Option<MonitorRef>,
}

/// The open show's displays and where they show.
pub fn patch_view(app: &AppHandle, setup: Option<&Message>) -> DisplayPatchView {
    let displays: &[DisplayView] = match setup {
        Some(Message::Setup { displays, .. }) => displays,
        _ => &[],
    };
    let monitors: Vec<MonitorInfo> = monitors(app).into_iter().map(|(_, i)| i).collect();
    let patch = app
        .state::<Placements>()
        .0
        .lock()
        .expect("placements lock")
        .clone();
    let slots = displays
        .iter()
        .map(|d| {
            let placed = place(d, patch.as_ref(), &monitors);
            let missing = match patch.as_ref().and_then(|p| p.displays.get(&d.id)) {
                Some(Placement::Monitor { monitor })
                    if find_monitor(&monitors, monitor).is_none() =>
                {
                    Some(monitor.clone())
                }
                _ => None,
            };
            DisplaySlotView {
                id: d.id.clone(),
                name: d.name.clone(),
                named_connected: find_named(&monitors, &d.name).is_some(),
                stage: d.stage.clone(),
                width: d.region.2,
                height: d.region.3,
                show: match placed {
                    Placed::Monitor(_) => "monitor",
                    Placed::Window(_) => "window",
                    Placed::Off => "off",
                },
                monitor: match placed {
                    Placed::Monitor(i) => Some(i),
                    _ => None,
                },
                missing,
            }
        })
        .collect();
    DisplayPatchView {
        saved: patch.is_some(),
        monitors,
        displays: slots,
    }
}

/// Where each display shows now, to save in a patch file: the monitor it's
/// on (or the saved one it should be on, if that isn't connected), a
/// window, or off. None for a show with no displays.
pub fn placements_now(view: &DisplayPatchView) -> Option<BTreeMap<String, Placement>> {
    if view.displays.is_empty() {
        return None;
    }
    Some(
        view.displays
            .iter()
            .map(|d| {
                let placement = match (&d.missing, d.show, d.monitor) {
                    (Some(m), _, _) => Placement::Monitor { monitor: m.clone() },
                    (None, "monitor", Some(i)) if i < view.monitors.len() => Placement::Monitor {
                        monitor: view.monitors[i].at.clone(),
                    },
                    (None, "off", _) => Placement::Off,
                    _ => Placement::Window,
                };
                (d.id.clone(), placement)
            })
            .collect(),
    )
}

static IDENTIFY: AtomicU64 = AtomicU64::new(0);

/// Show each monitor's number and name on it, for a few seconds.
pub fn identify(app: &AppHandle) -> Result<(), String> {
    let mut labels = Vec::new();
    for (m, info) in monitors(app) {
        let label = format!("identify-{}", IDENTIFY.fetch_add(1, Ordering::Relaxed));
        let scale = m.scale_factor();
        let pos = m.position().to_logical::<f64>(scale);
        let size = m.size().to_logical::<f64>(scale);
        let (w, h) = (520.0, 260.0);
        let data = serde_json::json!({
            "number": info.number,
            "name": info.at.name,
            "size": format!("{}×{}", info.at.width, info.at.height),
            "primary": info.primary,
        });
        WebviewWindowBuilder::new(app, &label, WebviewUrl::App("identify.html".into()))
            .title("cute player: identify")
            .initialization_script(format!("window.__identify = {data};"))
            .position(
                pos.x + (size.width - w) / 2.0,
                pos.y + (size.height - h) / 2.0,
            )
            .inner_size(w, h)
            .decorations(false)
            .resizable(false)
            .always_on_top(true)
            .skip_taskbar(true)
            .focused(false)
            .build()
            .map_err(|e| e.to_string())?;
        labels.push(label);
    }
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(3));
        for label in labels {
            if let Some(w) = app.get_webview_window(&label) {
                let _ = w.close();
            }
        }
    });
    Ok(())
}

/// What a display window that opens (or reloads) mid-show needs to catch up.
#[derive(Clone, Default)]
pub struct Shared(pub Arc<Mutex<Replay>>);

impl Shared {
    pub fn reset(&self) {
        *self.0.lock().expect("replay lock") = Replay::default();
    }

    pub fn catch_up(&self) -> Batch {
        self.0.lock().expect("replay lock").catch_up()
    }
}

/// Where the video output's messages go: to every display window, and kept for latecomers.
pub fn sink(app: AppHandle, shared: Shared) -> Box<dyn FnMut(Batch)> {
    Box::new(move |batch: Batch| {
        shared.0.lock().expect("replay lock").apply(&batch);
        let _ = app.emit_filter("video", &batch, |target| {
            matches!(target, EventTarget::WebviewWindow { label } if label.starts_with(PREFIX))
        });
    })
}

fn label(display: &DisplayView) -> String {
    let id: String = display
        .id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    format!("{PREFIX}{id}")
}

/// Put each display where the display patch (or the show's monitor names)
/// says: open windows that are missing, move ones already open, close ones
/// that are off or that the show doesn't have. Returns warnings (a monitor
/// that isn't there).
pub fn open_windows(app: &AppHandle, setup: Option<&Message>) -> Vec<String> {
    let displays: &[DisplayView] = match setup {
        Some(Message::Setup { displays, .. }) => displays,
        _ => &[],
    };
    let wanted: Vec<String> = displays.iter().map(label).collect();
    for (name, window) in app.webview_windows() {
        if name.starts_with(PREFIX) && !wanted.contains(&name) {
            let _ = window.close();
        }
    }
    let monitors = monitors(app);
    let infos: Vec<MonitorInfo> = monitors.iter().map(|(_, i)| i.clone()).collect();
    let patch = app
        .state::<Placements>()
        .0
        .lock()
        .expect("placements lock")
        .clone();
    let mut warnings = Vec::new();
    for display in displays {
        let label = label(display);
        let what = describe(display);
        let existing = app.get_webview_window(&label);
        let placed = place(display, patch.as_ref(), &infos);
        let result = match (&placed, existing) {
            (Placed::Off, Some(w)) => w.close(),
            (Placed::Off, None) => Ok(()),
            (Placed::Monitor(i), Some(w)) => {
                let m = &monitors[*i].0;
                let there = w.is_fullscreen().unwrap_or(false)
                    && w.current_monitor()
                        .ok()
                        .flatten()
                        .is_some_and(|c| c.position() == m.position() && c.size() == m.size());
                if there {
                    Ok(())
                } else {
                    w.set_fullscreen(false)
                        .and_then(|_| w.set_decorations(false))
                        .and_then(|_| {
                            w.set_position(PhysicalPosition::new(m.position().x, m.position().y))
                        })
                        .and_then(|_| {
                            w.set_size(PhysicalSize::new(m.size().width, m.size().height))
                        })
                        .and_then(|_| w.set_fullscreen(true))
                }
            }
            (Placed::Window(_), Some(w)) => {
                // A window already windowed stays as the operator left it.
                if w.is_fullscreen().unwrap_or(false) || !w.is_decorated().unwrap_or(true) {
                    let (width, height) = window_size(display);
                    w.set_fullscreen(false)
                        .and_then(|_| w.set_decorations(true))
                        .and_then(|_| w.set_size(tauri::LogicalSize::new(width, height)))
                        .and_then(|_| w.center())
                } else {
                    Ok(())
                }
            }
            (placed, None) => {
                // Black from the start: no white flash on the audience's screen.
                let builder =
                    WebviewWindowBuilder::new(app, &label, WebviewUrl::App("display.html".into()))
                        .title(format!("cute player: {what}"))
                        .background_color(tauri::window::Color(0, 0, 0, 255))
                        .focused(false);
                match placed {
                    Placed::Monitor(i) => {
                        let m = &monitors[*i].0;
                        let scale = m.scale_factor();
                        let pos = m.position().to_logical::<f64>(scale);
                        let size = m.size().to_logical::<f64>(scale);
                        builder
                            .position(pos.x, pos.y)
                            .inner_size(size.width, size.height)
                            .decorations(false)
                            .fullscreen(true)
                            .build()
                            .map(|_| ())
                    }
                    _ => {
                        let (width, height) = window_size(display);
                        builder.inner_size(width, height).build().map(|_| ())
                    }
                }
            }
        };
        if let Placed::Window(Some(problem)) = placed {
            warnings.push(problem);
        }
        if let Err(e) = result {
            warnings.push(format!("Couldn't place a window for {what}: {e}"));
        }
    }
    warnings
}

/// A preview window's size: 640 wide, the region's shape.
fn window_size(display: &DisplayView) -> (f64, f64) {
    let (_, _, w, h) = display.region;
    let width = 640.0;
    let height = width * f64::from(h) / f64::from(w.max(1));
    (width, height.clamp(120.0, 900.0))
}

pub fn close_windows(app: &AppHandle) {
    let _ = open_windows(app, None);
}

/// Let display pages load the show's pictures (and nothing else) from disk.
pub fn allow_files<'a>(app: &AppHandle, files: impl IntoIterator<Item = &'a std::path::PathBuf>) {
    let scope = app.asset_protocol_scope();
    for file in files {
        let _ = scope.allow_file(file);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(name: &str, x: i32, width: u32) -> MonitorInfo {
        MonitorInfo {
            at: MonitorRef {
                name: name.into(),
                x,
                y: 0,
                width,
                height: 1080,
            },
            number: 0,
            primary: x == 0,
            scale: 1.0,
        }
    }

    fn display(id: &str, name: &str) -> DisplayView {
        DisplayView {
            id: id.into(),
            name: name.into(),
            stage: "stage".into(),
            region: (0, 0, 1920, 1080),
        }
    }

    #[test]
    fn a_saved_monitor_is_found_where_it_was_even_renamed() {
        let now = [
            monitor(r"\\.\DISPLAY1", 0, 1920),
            monitor(r"\\.\DISPLAY3", 1920, 1280),
        ];
        // Saved as DISPLAY2 at x 1920: plugged in again, it's DISPLAY3 there.
        let saved = MonitorRef {
            name: r"\\.\DISPLAY2".into(),
            x: 1920,
            y: 0,
            width: 1280,
            height: 1080,
        };
        assert_eq!(find_monitor(&now, &saved), Some(1));
        // Moved, but the same name: found by name.
        let moved = MonitorRef {
            x: 5000,
            ..now[0].at.clone()
        };
        assert_eq!(find_monitor(&now, &moved), Some(0));
        let gone = MonitorRef {
            name: "Projector".into(),
            x: 9000,
            ..saved
        };
        assert_eq!(find_monitor(&now, &gone), None);
    }

    #[test]
    fn show_names_match_exactly_then_in_part() {
        let now = [
            monitor(r"\\.\DISPLAY1", 0, 1920),
            monitor(r"\\.\DISPLAY12", 1920, 1920),
        ];
        assert_eq!(find_named(&now, r"\\.\display12"), Some(1));
        assert_eq!(
            find_named(&now, "DISPLAY1"),
            Some(0),
            "exact before partial"
        );
        assert_eq!(find_named(&now, "PLAY12"), Some(1));
        assert_eq!(find_named(&now, " "), None);
    }

    #[test]
    fn placements_follow_the_patch_then_the_show() {
        let now = [
            monitor(r"\\.\DISPLAY1", 0, 1920),
            monitor(r"\\.\DISPLAY2", 1920, 1920),
        ];
        let named = display("main", "DISPLAY2");
        let unnamed = display("side", "");
        let missing = display("rear", "Projector");
        // No patch: by name, else a window (with a problem if a name was given).
        assert_eq!(place(&named, None, &now), Placed::Monitor(1));
        assert_eq!(place(&unnamed, None, &now), Placed::Window(None));
        assert!(
            matches!(place(&missing, None, &now), Placed::Window(Some(p)) if p.contains("Projector"))
        );

        let patch = DisplayPatch {
            displays: HashMap::from([
                ("main".to_string(), Placement::Window),
                (
                    "side".to_string(),
                    Placement::Monitor {
                        monitor: now[0].at.clone(),
                    },
                ),
                ("rear".to_string(), Placement::Off),
            ]),
        };
        assert_eq!(place(&named, Some(&patch), &now), Placed::Window(None));
        assert_eq!(place(&unnamed, Some(&patch), &now), Placed::Monitor(0));
        assert_eq!(place(&missing, Some(&patch), &now), Placed::Off);
        // A saved monitor that's gone: a window, and a problem.
        let only_one = [now[1].clone()];
        let first = DisplayPatch {
            displays: HashMap::from([(
                "side".to_string(),
                Placement::Monitor {
                    monitor: now[0].at.clone(),
                },
            )]),
        };
        assert!(matches!(
            place(&unnamed, Some(&first), &only_one),
            Placed::Window(Some(_))
        ));
    }

    #[test]
    fn the_patch_reads_as_the_window_saves_it() {
        let json = r#"{"displays":{"a":{"show":"monitor","monitor":{"name":"M","x":0,"y":0,"width":1920,"height":1080}},"b":{"show":"window"},"c":{"show":"off"}}}"#;
        let patch: DisplayPatch = serde_json::from_str(json).unwrap();
        assert_eq!(patch.displays["b"], Placement::Window);
        assert_eq!(patch.displays["c"], Placement::Off);
        assert!(
            matches!(&patch.displays["a"], Placement::Monitor { monitor } if monitor.width == 1920)
        );
    }
}
