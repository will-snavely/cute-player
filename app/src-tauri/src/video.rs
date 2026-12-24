//! Display windows: one per video display, each a page (../display.html) that
//! draws its part of a stage from the video output's messages.
//!
//! A display named after a monitor fills that monitor; others (and shows
//! that name no displays) get an ordinary window, as a preview.

use cute_video::{Batch, DisplayView, Message, Replay};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, EventTarget, Manager, WebviewUrl, WebviewWindowBuilder};

const PREFIX: &str = "display-";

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

/// Open a window for each display that hasn't one, and close windows of
/// displays the show doesn't have. Returns warnings (a monitor that isn't there).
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
    let monitors = app.available_monitors().unwrap_or_default();
    let mut warnings = Vec::new();
    for display in displays {
        let label = label(display);
        if app.get_webview_window(&label).is_some() {
            continue;
        }
        let wanted = display.name.trim().to_lowercase();
        let monitor = (!wanted.is_empty())
            .then(|| {
                monitors
                    .iter()
                    .find(|m| m.name().is_some_and(|n| n.to_lowercase() == wanted))
                    .or_else(|| {
                        monitors
                            .iter()
                            .find(|m| m.name().is_some_and(|n| n.to_lowercase().contains(&wanted)))
                    })
            })
            .flatten();
        let what = if display.id == "preview" {
            "Video preview".to_string()
        } else {
            format!("Display {:?}", display.id)
        };
        let builder =
            WebviewWindowBuilder::new(app, &label, WebviewUrl::App("display.html".into()))
                .title(format!("cute player: {what}"));
        let built = match monitor {
            Some(m) => {
                let scale = m.scale_factor();
                let pos = m.position().to_logical::<f64>(scale);
                let size = m.size().to_logical::<f64>(scale);
                builder
                    .position(pos.x, pos.y)
                    .inner_size(size.width, size.height)
                    .decorations(false)
                    .fullscreen(true)
                    .focused(false)
                    .build()
            }
            None => {
                if !wanted.is_empty() {
                    let names: Vec<String> =
                        monitors.iter().filter_map(|m| m.name().cloned()).collect();
                    warnings.push(format!(
                        "Display {:?} wants the monitor {:?}, which isn't connected (monitors: {}): \
                         showing it in a window.",
                        display.id,
                        display.name,
                        names.join(", ")
                    ));
                }
                let (_, _, w, h) = display.region;
                let width = 640.0;
                let height = width * f64::from(h) / f64::from(w.max(1));
                builder
                    .inner_size(width, height.clamp(120.0, 900.0))
                    .focused(false)
                    .build()
            }
        };
        if let Err(e) = built {
            warnings.push(format!("Couldn't open a window for {what}: {e}"));
        }
    }
    warnings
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
