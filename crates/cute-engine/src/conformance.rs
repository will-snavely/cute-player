//! Runs cute's conformance cases (RUNTIME.md §10) against this engine.

use crate::engine::{Engine, Event, EventKind, Look, MediaInfo, Values};
use crate::show::Show;
use serde_yaml_ng::{Mapping, Value};
use std::path::{Path, PathBuf};

/// Every case file in a folder, in name order.
pub fn case_files(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| matches!(p.extension().and_then(|e| e.to_str()), Some("yaml" | "yml")))
        .filter(|p| p.file_name().and_then(|n| n.to_str()) != Some("README.md"))
        .collect();
    files.sort();
    Ok(files)
}

fn number(value: &Value) -> Option<f64> {
    match value {
        Value::Number(n) => n.as_f64(),
        Value::String(s) if s.trim() == "-inf" => Some(f64::NEG_INFINITY),
        _ => None,
    }
}

/// Run a case's script and return the events.
pub fn run_case(case: &Value) -> Result<Vec<Event>, String> {
    let show = Show::from_value(case.get("show").ok_or("the case has no show")?)
        .map_err(|e| e.to_string())?;
    let media = case
        .get("media")
        .and_then(Value::as_mapping)
        .cloned()
        .unwrap_or_default();
    let lookup = |path: &str| -> Option<MediaInfo> {
        let info = media.get(path)?;
        Some(MediaInfo {
            length: number(info.get("length")?)?,
            channels: info.get("channels").and_then(Value::as_u64).unwrap_or(2) as u32,
        })
    };
    let mut engine = Engine::new(show, lookup).map_err(|e| e.to_string())?;
    if let Some(seed) = case.get("seed").and_then(Value::as_u64) {
        engine.seed(seed);
    }
    if let Some(t) = case.get("panic_time").and_then(number) {
        engine.panic_time = t;
    }
    let mut steps: Vec<&Mapping> = case
        .get("script")
        .and_then(Value::as_sequence)
        .into_iter()
        .flatten()
        .filter_map(Value::as_mapping)
        .collect();
    steps.sort_by(|a, b| {
        let at = |m: &Mapping| m.get("at").and_then(number).unwrap_or(0.0);
        at(a).total_cmp(&at(b))
    });
    for step in steps {
        let at = step
            .get("at")
            .and_then(number)
            .ok_or("a script step has no 'at'")?;
        engine.advance(at).map_err(|e| e.to_string())?;
        for (key, value) in step {
            let key = key.as_str().unwrap_or("");
            let text = value.as_str().unwrap_or("");
            let result = match key {
                "at" => Ok(()),
                "go" => engine.go(text),
                "start" => engine.start(text),
                "stop" => engine.stop(text),
                "pause" => engine.pause(text),
                "resume" => engine.resume(text),
                "key" => engine.key(text),
                "stop_all" => {
                    engine.stop_all();
                    Ok(())
                }
                "probe" => {
                    engine.probe(text);
                    Ok(())
                }
                "look" => {
                    engine.probe_look(text);
                    Ok(())
                }
                "playhead" => {
                    for (list, cue) in value.as_mapping().into_iter().flatten() {
                        engine
                            .set_playhead(list.as_str().unwrap_or(""), cue.as_str())
                            .map_err(|e| e.to_string())?;
                    }
                    Ok(())
                }
                other => return Err(format!("unknown script step {other:?}")),
            };
            result.map_err(|e| e.to_string())?;
        }
    }
    let until = case.get("until").and_then(number).unwrap_or(3600.0);
    engine.run_until_idle(until).map_err(|e| e.to_string())?;
    Ok(engine.events)
}

fn close(expected: &Value, actual: f64) -> bool {
    match number(expected) {
        Some(e) if e.is_infinite() || actual.is_infinite() => e == actual,
        Some(e) => (e - actual).abs() < 1e-6,
        None => false,
    }
}

fn key_text(key: &Value) -> String {
    match key {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        other => format!("{other:?}"),
    }
}

fn same_map(expected: &Value, actual: &[(String, f64)]) -> bool {
    let Some(map) = expected.as_mapping() else {
        return false;
    };
    map.len() == actual.len()
        && map.iter().all(|(k, v)| {
            actual
                .iter()
                .any(|(name, a)| *name == key_text(k) && close(v, *a))
        })
}

fn values_match(expected: &Mapping, v: &Values) -> bool {
    expected
        .iter()
        .all(|(k, e)| match k.as_str().unwrap_or("") {
            "at" | "cue" | "event" => true,
            "level" => close(e, v.level),
            "rate" => close(e, v.rate),
            "envelope" => close(e, v.envelope),
            "position" => close(e, v.position),
            "outputs" => same_map(e, &v.outputs),
            "gains" => e.as_mapping().is_some_and(|rows| {
                rows.len() == v.gains.len()
                    && rows.iter().all(|(name, row)| {
                        v.gains
                            .iter()
                            .any(|(n, cells)| *n == key_text(name) && same_map(row, cells))
                    })
            }),
            _ => false,
        })
}

/// `{x, y}` against a point: both given, both close.
fn same_point(expected: &Value, actual: (f64, f64)) -> bool {
    match (expected.get("x"), expected.get("y")) {
        (Some(x), Some(y)) => {
            expected.as_mapping().is_some_and(|m| m.len() == 2)
                && close(x, actual.0)
                && close(y, actual.1)
        }
        _ => false,
    }
}

fn look_match(expected: &Mapping, l: &Look) -> bool {
    expected
        .iter()
        .all(|(k, e)| match k.as_str().unwrap_or("") {
            "at" | "cue" | "event" => true,
            "opacity" => close(e, l.opacity),
            "position" => same_point(e, l.position),
            "scale" => same_point(e, l.scale),
            "rotation" => close(e, l.rotation),
            _ => false,
        })
}

/// Whether an event is the one a case expects. For `values` and `look`
/// events only the values given are compared.
pub fn matches(expected: &Value, actual: &Event) -> bool {
    let Some(e) = expected.as_mapping() else {
        return false;
    };
    let text = |k: &str| e.get(k).and_then(Value::as_str);
    if text("event") != Some(actual.kind.name())
        || !e.get("at").is_some_and(|at| close(at, actual.at))
    {
        return false;
    }
    match &actual.kind {
        EventKind::Values(v) => text("cue") == actual.cue.as_deref() && values_match(e, v),
        EventKind::Look(l) => text("cue") == actual.cue.as_deref() && look_match(e, l),
        EventKind::Log(log) => {
            e.len() == 4 && text("cue") == actual.cue.as_deref() && text("text") == Some(log)
        }
        // The message differs between players: it isn't compared (§10).
        EventKind::Error(_) => e.len() == 3 && text("cue") == actual.cue.as_deref(),
        EventKind::Playhead => {
            e.len() == 4
                && text("list") == actual.list.as_deref()
                && e.get("cue")
                    .is_some_and(|c| c.as_str() == actual.cue.as_deref())
        }
        _ => e.len() == 3 && text("cue") == actual.cue.as_deref(),
    }
}

/// Run a case file; Err says what went wrong.
pub fn check_file(path: &Path) -> Result<(), String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let case: Value = serde_yaml_ng::from_str(&text).map_err(|e| e.to_string())?;
    let name = case
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let actual = run_case(&case).map_err(|e| format!("{name}: {e}"))?;
    let expected = case
        .get("expect")
        .and_then(Value::as_sequence)
        .cloned()
        .unwrap_or_default();
    let shown = || {
        actual
            .iter()
            .map(|e| format!("  {e:?}"))
            .collect::<Vec<_>>()
            .join("\n")
    };
    for (i, e) in expected.iter().enumerate() {
        match actual.get(i) {
            Some(a) if matches(e, a) => {}
            Some(a) => {
                return Err(format!(
                    "{name}: event {i}: expected {e:?}, got {a:?}\nall events:\n{}",
                    shown()
                ));
            }
            None => {
                return Err(format!(
                    "{name}: expected {} events, got {}\nall events:\n{}",
                    expected.len(),
                    actual.len(),
                    shown()
                ));
            }
        }
    }
    if actual.len() != expected.len() {
        return Err(format!(
            "{name}: expected {} events, got {}\nall events:\n{}",
            expected.len(),
            actual.len(),
            shown()
        ));
    }
    Ok(())
}
