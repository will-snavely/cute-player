//! The show model: what the engine needs from a cute show file.
//!
//! A cute file is YAML or JSON (JSON is read as YAML). This reads the forms
//! the cute format allows (durations like `5s` or `1:23.5`, levels like
//! `-6dB` or `-inf`, send shorthands, channel counts) and checks what the
//! engine relies on: unique ids and references that exist. Full validation
//! is `cute validate`'s job; keys the engine doesn't use are ignored.

use serde_yaml_ng::{Mapping, Value};
use std::collections::HashSet;
use std::fmt;
use std::path::Path;

pub const FORMAT_VERSION: i64 = 1;
pub const DEFAULT_MEDIA_DIR: &str = "media";

#[derive(Debug, Clone, PartialEq)]
pub struct LoadError(pub String);

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for LoadError {}

type Result<T> = std::result::Result<T, LoadError>;

fn fail<T>(message: impl Into<String>) -> Result<T> {
    Err(LoadError(message.into()))
}

// --- The model --------------------------------------------------------------

#[derive(Debug, Clone, Default)]
pub struct Show {
    pub title: String,
    pub media_dir: String,
    pub audio: AudioSetup,
    pub video: VideoSetup,
    pub cue_lists: Vec<CueList>,
}

/// Stages (logical canvases cues are placed on) and the displays that show them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct VideoSetup {
    pub stages: Vec<Stage>,
    pub displays: Vec<Display>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Stage {
    pub id: String,
    pub name: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Display {
    pub id: String,
    /// The output's name as the computer shows it.
    pub name: String,
    pub stage: String,
    /// The part of the stage it shows; the whole stage if None.
    pub region: Option<Region>,
}

/// A rectangle of a stage, in pixels from its top-left corner.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Region {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// How a cue's media is sized to its stage, before `scale` applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fit {
    /// As large as fits, keeping its shape.
    Fit,
    /// Covers the stage, keeping its shape (may crop).
    Fill,
    /// Covers the stage exactly (may distort).
    Stretch,
    /// One media pixel per stage pixel.
    None,
}

impl Fit {
    pub fn name(self) -> &'static str {
        match self {
            Fit::Fit => "fit",
            Fit::Fill => "fill",
            Fit::Stretch => "stretch",
            Fit::None => "none",
        }
    }
}

/// Where and how a video or image cue shows (screen conventions: pixels, y down).
#[derive(Debug, Clone, PartialEq)]
pub struct Visual {
    /// The stage it plays on; the first stage if None.
    pub stage: Option<String>,
    /// Stacking order, 0-1000, higher on top; the player's choice if None.
    pub layer: Option<u32>,
    /// 0-100.
    pub opacity: f64,
    pub fit: Fit,
    /// Offset of its center from the stage's center.
    pub position: (f64, f64),
    pub scale: (f64, f64),
    /// Degrees clockwise.
    pub rotation: f64,
}

impl Default for Visual {
    fn default() -> Visual {
        Visual {
            stage: None,
            layer: None,
            opacity: 100.0,
            fit: Fit::Fit,
            position: (0.0, 0.0),
            scale: (1.0, 1.0),
            rotation: 0.0,
        }
    }
}

impl VideoSetup {
    pub fn stage(&self, id: &str) -> Option<&Stage> {
        self.stages.iter().find(|s| s.id == id)
    }

    /// The stage a cue plays on: the one it names, else the first.
    pub fn stage_for(&self, visual: &Visual) -> Option<&Stage> {
        match &visual.stage {
            Some(id) => self.stage(id),
            None => self.stages.first(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct AudioSetup {
    pub outputs: Vec<AudioOutput>,
    pub devices: Vec<AudioDevice>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AudioOutput {
    pub id: String,
    pub name: String,
    pub channels: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AudioDevice {
    pub id: String,
    pub name: String,
    /// Output (`mains`) or output channel (`mains.L`) -> device channels, from 1.
    pub routes: Vec<(String, Vec<u32>)>,
}

#[derive(Debug, Clone)]
pub struct CueList {
    pub id: String,
    pub name: String,
    pub cues: Vec<Cue>,
}

#[derive(Debug, Clone)]
pub struct Cue {
    pub id: String,
    pub number: String,
    pub name: String,
    pub armed: bool,
    pub pre_wait: f64,
    pub post_wait: f64,
    pub continue_mode: ContinueMode,
    pub triggers: Vec<Trigger>,
    pub retrigger: Option<Retrigger>,
    pub kind: CueKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContinueMode {
    None,
    AutoContinue,
    AutoFollow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Retrigger {
    None,
    Restart,
    Stop,
    Pause,
    FadeAndStop,
    Devamp,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Trigger {
    Hotkey(String),
    Cue {
        cue: String,
        event: CueEvent,
        offset: f64,
    },
    /// midi, osc, timecode, wall_clock: not run yet.
    Other(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CueEvent {
    Start,
    End,
}

#[derive(Debug, Clone)]
pub enum CueKind {
    Memo,
    Wait {
        duration: f64,
    },
    Start {
        target: String,
    },
    Stop {
        target: String,
    },
    Pause {
        target: String,
    },
    Fade(Fade),
    Group {
        mode: GroupMode,
        cues: Vec<Cue>,
    },
    Audio(Playback),
    Video {
        playback: Playback,
        visual: Visual,
        hold_last_frame: bool,
    },
    Image {
        media: Media,
        visual: Visual,
        duration: Option<f64>,
    },
    Light {
        duration: f64,
        up: Option<f64>,
        down: Option<f64>,
    },
    /// A Luau script that drives the show (RUNTIME.md §4.4).
    Script {
        code: String,
    },
}

/// The longest a script cue's code may be, in characters.
pub const SCRIPT_MAX_LENGTH: usize = 65536;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupMode {
    Timeline,
    StartFirst,
    StartFirstAndEnter,
    StartRandom,
    Playlist,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FadeCurve {
    SCurve,
    Linear,
}

#[derive(Debug, Clone)]
pub struct Fade {
    pub target: String,
    pub duration: f64,
    pub curve: FadeCurve,
    pub relative: bool,
    pub level: Option<f64>,
    pub outputs: Vec<(String, Send)>,
    pub rate: Option<f64>,
    /// Picture targets: opacity (0-100), position, scale, rotation.
    pub opacity: Option<f64>,
    pub position: Option<(f64, f64)>,
    pub scale: Option<(f64, f64)>,
    pub rotation: Option<f64>,
    pub stop_target_when_done: bool,
}

impl Fade {
    /// Whether it moves a picture (opacity, position, scale or rotation).
    pub fn fades_picture(&self) -> bool {
        self.opacity.is_some()
            || self.position.is_some()
            || self.scale.is_some()
            || self.rotation.is_some()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    Url(String),
    GoogleDriveFile { id: String, name: Option<String> },
    Folder { folder: String, name: String },
}

#[derive(Debug, Clone)]
pub struct Media {
    pub file: Option<String>,
    pub source: Option<Source>,
    pub sha256: Option<String>,
    pub fade_in: f64,
    pub fade_out: f64,
}

#[derive(Debug, Clone)]
pub struct Playback {
    pub media: Media,
    pub file_channels: Option<u32>,
    pub start: f64,
    pub end: Option<f64>,
    pub play_count: u32,
    pub looped: bool,
    pub rate: f64,
    pub preserve_pitch: bool,
    pub level: f64,
    /// Output id -> send, in file order. Empty: the first output (RUNTIME.md §4.1.1).
    pub outputs: Vec<(String, Send)>,
}

/// Output channel -> [(file channel, dB)].
pub type Matrix = Vec<(String, Vec<(u32, f64)>)>;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Send {
    pub level: Option<f64>,
    pub matrix: Option<Matrix>,
}

impl Cue {
    /// How messages name the cue: `cue 12 "Rain"`, `cue 12`, `audio cue "Rain"`, `audio cue 'id'`.
    pub fn label(&self) -> String {
        let kind = format!("{} cue", self.kind.type_name());
        match (self.number.is_empty(), self.name.is_empty()) {
            (false, false) => format!("cue {} \"{}\"", self.number, self.name),
            (false, true) => format!("cue {}", self.number),
            (true, false) => format!("{kind} \"{}\"", self.name),
            (true, true) => format!("{kind} '{}'", self.id),
        }
    }

    pub fn playback(&self) -> Option<&Playback> {
        match &self.kind {
            CueKind::Audio(p) | CueKind::Video { playback: p, .. } => Some(p),
            _ => None,
        }
    }

    pub fn media(&self) -> Option<&Media> {
        match &self.kind {
            CueKind::Audio(p) | CueKind::Video { playback: p, .. } => Some(&p.media),
            CueKind::Image { media, .. } => Some(media),
            _ => None,
        }
    }

    /// Where a video or image cue shows.
    pub fn visual(&self) -> Option<&Visual> {
        match &self.kind {
            CueKind::Video { visual, .. } | CueKind::Image { visual, .. } => Some(visual),
            _ => None,
        }
    }

    pub fn children(&self) -> &[Cue] {
        match &self.kind {
            CueKind::Group { cues, .. } => cues,
            _ => &[],
        }
    }
}

impl CueKind {
    pub fn type_name(&self) -> &'static str {
        match self {
            CueKind::Memo => "memo",
            CueKind::Wait { .. } => "wait",
            CueKind::Start { .. } => "start",
            CueKind::Stop { .. } => "stop",
            CueKind::Pause { .. } => "pause",
            CueKind::Fade(_) => "fade",
            CueKind::Group { .. } => "group",
            CueKind::Audio(_) => "audio",
            CueKind::Video { .. } => "video",
            CueKind::Image { .. } => "image",
            CueKind::Light { .. } => "light",
            CueKind::Script { .. } => "script",
        }
    }
}

impl Show {
    /// A note naming the show's script cues, if it has any: they decide at
    /// run time, so the operator should know of them (RUNTIME.md §8).
    pub fn script_note(&self) -> Option<String> {
        let scripts: Vec<String> = self
            .walk()
            .into_iter()
            .filter(|c| matches!(c.kind, CueKind::Script { .. }))
            .map(Cue::label)
            .collect();
        (!scripts.is_empty()).then(|| {
            format!(
                "script cues decide what happens at run time: {}",
                scripts.join(", ")
            )
        })
    }

    /// Every cue, depth first, including those inside groups.
    pub fn walk(&self) -> Vec<&Cue> {
        fn add<'a>(cues: &'a [Cue], out: &mut Vec<&'a Cue>) {
            for cue in cues {
                out.push(cue);
                add(cue.children(), out);
            }
        }
        let mut out = Vec::new();
        for list in &self.cue_lists {
            add(&list.cues, &mut out);
        }
        out
    }

    pub fn find(&self, id: &str) -> Option<&Cue> {
        self.walk().into_iter().find(|c| c.id == id)
    }

    /// Whether two shows have the same lists and cues in the same places
    /// (each cue's list and group), whatever their fields.
    pub fn same_shape(&self, other: &Show) -> bool {
        fn shape(show: &Show) -> Vec<(&str, &str, Option<&str>)> {
            fn walk<'a>(
                cues: &'a [Cue],
                list: &'a str,
                parent: Option<&'a str>,
                out: &mut Vec<(&'a str, &'a str, Option<&'a str>)>,
            ) {
                for cue in cues {
                    out.push((&cue.id, list, parent));
                    walk(cue.children(), list, Some(&cue.id), out);
                }
            }
            let mut out = Vec::new();
            for list in &show.cue_lists {
                out.push((list.id.as_str(), "", None));
                walk(&list.cues, &list.id, None, &mut out);
            }
            out
        }
        shape(self) == shape(other)
    }

    pub fn output(&self, id: &str) -> Option<&AudioOutput> {
        self.audio.outputs.iter().find(|o| o.id == id)
    }

    /// Where a media cue's file is, relative to the show file (as `cute media fetch` stores it).
    pub fn media_path(&self, media: &Media) -> String {
        if let Some(file) = &media.file {
            return file.clone();
        }
        let name = match &media.source {
            Some(Source::Url(url)) => file_name_from_url(url),
            Some(Source::GoogleDriveFile { name, .. }) => name.clone().unwrap_or_default(),
            Some(Source::Folder { name, .. }) => name.clone(),
            None => String::new(),
        };
        format!("{}/{}", self.media_dir.trim_end_matches('/'), name)
    }
}

/// The last part of a URL's path, made safe as a file name (cute's `file_name_from_url`).
pub fn file_name_from_url(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let path = rest.find('/').map_or("", |i| &rest[i..]);
    let path = path.split(['?', '#']).next().unwrap_or("");
    let base = path.rsplit('/').next().unwrap_or("");
    let decoded = percent_decode(base);
    let cleaned: String = decoded
        .trim()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || "_ .()-".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    let cleaned = cleaned.trim_matches(|c| c == ' ' || c == '.').to_string();
    if cleaned.is_empty() {
        // cute names these from a SHA-1 of the URL; give such cues a `file`.
        "download".to_string()
    } else {
        cleaned
    }
}

fn percent_decode(text: &str) -> String {
    let hex = |b: u8| (b as char).to_digit(16).map(|d| d as u8);
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex(bytes[i + 1]), hex(bytes[i + 2]))
        {
            out.push(hi * 16 + lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

// --- Reading values ----------------------------------------------------------

/// A duration in seconds: 5, 2.5, "500ms", "5s", "2m", "1h", "1:23.5", "1:02:03".
pub fn parse_duration(value: &Value) -> std::result::Result<f64, String> {
    let seconds = match value {
        Value::Number(n) => n.as_f64().ok_or("not a number")?,
        Value::String(s) => parse_duration_text(s)?,
        _ => return Err("expected a duration".into()),
    };
    if !seconds.is_finite() || seconds < 0.0 {
        return Err("a duration must be zero or more seconds".into());
    }
    Ok(seconds)
}

fn parse_duration_text(text: &str) -> std::result::Result<f64, String> {
    let t = text.trim();
    let bad = || {
        format!(
            "cannot read {text:?} as a duration; use seconds (5, 2.5), a unit (500ms, 5s, 2m) or a clock time (1:23.5)"
        )
    };
    let plain = |s: &str| -> Option<f64> {
        let s = s.trim();
        if s.is_empty() || !s.chars().all(|c| c.is_ascii_digit() || c == '.') || s == "." {
            return None;
        }
        s.parse().ok()
    };
    if t.contains(':') {
        let parts: Vec<&str> = t.split(':').collect();
        let (h, m, s) = match parts.as_slice() {
            [m, s] => ("0", *m, *s),
            [h, m, s] => (*h, *m, *s),
            _ => return Err(bad()),
        };
        let digits = |x: &str| !x.is_empty() && x.chars().all(|c| c.is_ascii_digit());
        if !digits(h) || !digits(m) {
            return Err(bad());
        }
        let (h, m): (f64, f64) = (h.parse().map_err(|_| bad())?, m.parse().map_err(|_| bad())?);
        let s = plain(s).ok_or_else(bad)?;
        if s >= 60.0 || (parts.len() == 3 && m >= 60.0) {
            return Err(format!("{text:?} is not a valid clock time"));
        }
        return Ok(h * 3600.0 + m * 60.0 + s);
    }
    for (unit, scale) in [("ms", 0.001), ("s", 1.0), ("m", 60.0), ("h", 3600.0)] {
        if let Some(number) = t.strip_suffix(unit)
            && let Some(v) = plain(number)
        {
            return Ok(v * scale);
        }
    }
    plain(t).ok_or_else(bad)
}

/// The loudest level a show can have, in dB.
pub const MAX_LEVEL: f64 = 24.0;

/// A level in dB: -6, "-6dB", "-inf". Above +24 dB is refused.
pub fn parse_level(value: &Value) -> std::result::Result<f64, String> {
    let db = match value {
        Value::Number(n) => n.as_f64().ok_or("not a number")?,
        Value::String(s) => {
            let t = s.trim().to_ascii_lowercase();
            let t = t.strip_suffix("db").unwrap_or(&t).trim().to_string();
            match t.as_str() {
                "-inf" => f64::NEG_INFINITY,
                _ => t.parse::<f64>().map_err(|_| {
                    format!("cannot read {s:?} as a level; use dB (-6, \"-6dB\") or \"-inf\"")
                })?,
            }
        }
        _ => return Err("expected a level in dB".into()),
    };
    if db.is_nan() || db == f64::INFINITY {
        return Err("a level must be a number of dB or -inf".into());
    }
    if db > MAX_LEVEL {
        return Err(format!(
            "{db} dB is above the +24 dB limit; levels are in dB (0 = unity gain), not percent"
        ));
    }
    Ok(db)
}

/// 'Shift+T' -> 'shift+t', with modifiers in the order ctrl, alt, shift, cmd.
/// A key as cute takes it, normalized ('Shift+T' -> 'shift+t'), or why not:
/// modifiers shift, ctrl, alt, cmd (and their other names), then one
/// character or a named key (space, return, tab, f1...).
pub fn check_key(key: &str) -> std::result::Result<String, String> {
    const NAMED: [&str; 16] = [
        "space",
        "return",
        "enter",
        "tab",
        "escape",
        "delete",
        "backspace",
        "plus",
        "up",
        "down",
        "left",
        "right",
        "home",
        "end",
        "pageup",
        "pagedown",
    ];
    let lower = key.trim().to_lowercase();
    let mut parts: Vec<&str> = lower.split('+').map(str::trim).collect();
    let last = parts.pop().unwrap_or("");
    if last.is_empty() {
        return Err(format!("{key:?} has no key; write a plus as 'plus'"));
    }
    for m in &parts {
        if ![
            "shift", "ctrl", "control", "alt", "option", "opt", "cmd", "command",
        ]
        .contains(m)
        {
            return Err(format!(
                "unknown modifier {m:?}: use shift, ctrl, alt or cmd"
            ));
        }
    }
    let function = last
        .strip_prefix('f')
        .and_then(|n| n.parse::<u8>().ok())
        .is_some_and(|n| (1..=20).contains(&n));
    if last.chars().count() != 1 && !NAMED.contains(&last) && !function {
        return Err(format!(
            "unknown key {last:?}: use one character or a named key (space, return, tab, escape, delete, up, f1...)"
        ));
    }
    Ok(normalize_key(&lower))
}

pub fn normalize_key(key: &str) -> String {
    let lower = key.trim().to_lowercase();
    let mut parts: Vec<&str> = lower.split('+').map(str::trim).collect();
    let key_part = parts.pop().unwrap_or("");
    let key_part = if key_part.is_empty() {
        "plus"
    } else {
        key_part
    };
    let mut mods: Vec<&str> = parts
        .iter()
        .filter(|p| !p.is_empty())
        .map(|p| match *p {
            "control" => "ctrl",
            "option" | "opt" => "alt",
            "command" => "cmd",
            other => other,
        })
        .collect();
    let rank = |m: &str| {
        ["ctrl", "alt", "shift", "cmd"]
            .iter()
            .position(|x| *x == m)
            .unwrap_or(9)
    };
    mods.sort_by_key(|m| rank(m));
    mods.dedup();
    mods.push(key_part);
    mods.join("+")
}

fn scalar_text(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.trim().to_string()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// A mapping being read, with where it is for messages.
struct Obj<'a> {
    map: &'a Mapping,
    at: String,
}

impl<'a> Obj<'a> {
    fn new(value: &'a Value, at: impl Into<String>) -> Result<Self> {
        let at = at.into();
        match value {
            Value::Mapping(map) => Ok(Obj { map, at }),
            _ => fail(format!("{at}: expected a mapping")),
        }
    }

    fn get(&self, key: &str) -> Option<&'a Value> {
        self.map.get(key).filter(|v| !v.is_null())
    }

    fn err<T>(&self, key: &str, message: impl fmt::Display) -> Result<T> {
        fail(format!("{}: {key}: {message}", self.at))
    }

    fn text(&self, key: &str) -> Result<Option<String>> {
        match self.get(key) {
            None => Ok(None),
            Some(v) => scalar_text(v)
                .map(Some)
                .map_or_else(|| self.err(key, "expected text"), Ok),
        }
    }

    fn text_or(&self, key: &str, default: &str) -> Result<String> {
        Ok(self.text(key)?.unwrap_or_else(|| default.to_string()))
    }

    fn required(&self, key: &str) -> Result<String> {
        self.text(key)?
            .map_or_else(|| self.err(key, "is required"), Ok)
    }

    fn flag(&self, key: &str, default: bool) -> Result<bool> {
        match self.get(key) {
            None => Ok(default),
            Some(Value::Bool(b)) => Ok(*b),
            Some(_) => self.err(key, "expected true or false"),
        }
    }

    fn duration(&self, key: &str) -> Result<Option<f64>> {
        self.get(key)
            .map(parse_duration)
            .transpose()
            .or_else(|e| self.err(key, e))
    }

    fn duration_or(&self, key: &str, default: f64) -> Result<f64> {
        Ok(self.duration(key)?.unwrap_or(default))
    }

    fn level(&self, key: &str) -> Result<Option<f64>> {
        self.get(key)
            .map(parse_level)
            .transpose()
            .or_else(|e| self.err(key, e))
    }

    fn number(&self, key: &str) -> Result<Option<f64>> {
        match self.get(key) {
            None => Ok(None),
            Some(Value::Number(n)) => Ok(n.as_f64()),
            Some(_) => self.err(key, "expected a number"),
        }
    }

    fn count(&self, key: &str) -> Result<Option<u32>> {
        match self.get(key) {
            None => Ok(None),
            Some(Value::Number(n)) => match n.as_u64() {
                Some(v) if v >= 1 && v <= u32::MAX as u64 => Ok(Some(v as u32)),
                _ => self.err(key, "expected a whole number, 1 or more"),
            },
            Some(_) => self.err(key, "expected a whole number"),
        }
    }

    fn list(&self, key: &str) -> Result<&'a [Value]> {
        match self.get(key) {
            None => Ok(&[]),
            Some(Value::Sequence(items)) => Ok(items),
            Some(_) => self.err(key, "expected a list"),
        }
    }

    fn choice<T: Copy>(&self, key: &str, options: &[(&str, T)], default: T) -> Result<T> {
        match self.text(key)? {
            None => Ok(default),
            Some(text) => options
                .iter()
                .find(|(name, _)| *name == text)
                .map(|(_, v)| *v)
                .map_or_else(
                    || {
                        let names: Vec<&str> = options.iter().map(|(n, _)| *n).collect();
                        self.err(key, format!("{text:?} isn't one of {}", names.join(", ")))
                    },
                    Ok,
                ),
        }
    }
}

// --- Loading ------------------------------------------------------------------

/// Read a show from YAML or JSON text.
pub fn load_str(text: &str) -> Result<Show> {
    let value: Value = serde_yaml_ng::from_str(text)
        .map_err(|e| LoadError(format!("can't read the show: {e}")))?;
    Show::from_value(&value)
}

pub fn load_file(path: &Path) -> Result<Show> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| LoadError(format!("can't open {}: {e}", path.display())))?;
    load_str(&text)
}

struct Loader {
    generated: u32,
}

impl Show {
    pub fn from_value(value: &Value) -> Result<Show> {
        let top = Obj::new(value, "show")?;
        match top.get("cute") {
            Some(Value::Number(n)) if n.as_i64() == Some(FORMAT_VERSION) => {}
            Some(other) => {
                return fail(format!(
                    "this player reads cute format version {FORMAT_VERSION}, not {other:?}"
                ));
            }
            None => return fail("not a cute show: the 'cute: 1' line is missing"),
        }
        let mut loader = Loader { generated: 0 };
        let mut show = Show {
            title: top.text_or("title", "")?,
            media_dir: top.text_or("media_dir", DEFAULT_MEDIA_DIR)?,
            audio: AudioSetup::default(),
            video: VideoSetup::default(),
            cue_lists: Vec::new(),
        };
        if let Some(audio) = top.get("audio") {
            show.audio = load_audio(&Obj::new(audio, "audio")?)?;
        }
        if let Some(video) = top.get("video") {
            show.video = load_video(&Obj::new(video, "video")?)?;
        }
        for (i, item) in top.list("cue_lists")?.iter().enumerate() {
            let obj = Obj::new(item, format!("cue list {}", i + 1))?;
            let id = obj.text("id")?.unwrap_or_else(|| loader.new_id("list"));
            let mut cues = Vec::new();
            for (j, cue) in obj.list("cues")?.iter().enumerate() {
                cues.push(loader.cue(cue, &format!("{} cue in list {id:?}", ordinal(j + 1)))?);
            }
            show.cue_lists.push(CueList {
                id,
                name: obj.text_or("name", "")?,
                cues,
            });
        }
        show.check()?;
        Ok(show)
    }

    /// The show-wide checks the engine depends on.
    fn check(&self) -> Result<()> {
        let mut problems = Vec::new();
        let mut ids = HashSet::new();
        for list in &self.cue_lists {
            if !ids.insert(list.id.as_str()) {
                problems.push(format!("duplicate id {:?}", list.id));
            }
        }
        let cues = self.walk();
        for cue in &cues {
            if !ids.insert(cue.id.as_str()) {
                problems.push(format!("duplicate id {:?}", cue.id));
            }
        }
        for cue in &cues {
            let target = match &cue.kind {
                CueKind::Start { target }
                | CueKind::Stop { target }
                | CueKind::Pause { target } => Some(target),
                CueKind::Fade(f) => Some(&f.target),
                _ => None,
            };
            if let Some(target) = target {
                if target == &cue.id {
                    problems.push(format!("{} targets itself", cue.label()));
                } else if !ids.contains(target.as_str()) {
                    problems.push(format!("{} targets unknown id {target:?}", cue.label()));
                }
            }
            for trigger in &cue.triggers {
                if let Trigger::Cue { cue: other, .. } = trigger
                    && (!ids.contains(other.as_str()) || other == &cue.id)
                {
                    problems.push(format!(
                        "{} has a cue trigger on {}",
                        cue.label(),
                        if other == &cue.id {
                            "itself".to_string()
                        } else {
                            format!("unknown cue {other:?}")
                        }
                    ));
                }
            }
            if let Some(p) = cue.playback() {
                for (out, _) in &p.outputs {
                    if self.output(out).is_none() {
                        problems.push(format!(
                            "{} sends to unknown audio output {out:?}",
                            cue.label()
                        ));
                    }
                }
            }
            if let Some(stage) = cue.visual().and_then(|v| v.stage.as_ref())
                && self.video.stage(stage).is_none()
            {
                problems.push(format!("{} plays on unknown stage {stage:?}", cue.label()));
            }
        }
        let mut seen = HashSet::new();
        for stage in &self.video.stages {
            if !seen.insert(stage.id.as_str()) {
                problems.push(format!("duplicate stage id {:?}", stage.id));
            }
        }
        let mut seen = HashSet::new();
        for display in &self.video.displays {
            if !seen.insert(display.id.as_str()) {
                problems.push(format!("duplicate display id {:?}", display.id));
            }
            let Some(stage) = self.video.stage(&display.stage) else {
                problems.push(format!(
                    "display {:?} shows unknown stage {:?}",
                    display.id, display.stage
                ));
                continue;
            };
            if let Some(r) = display.region
                && (r.x + r.width > stage.width || r.y + r.height > stage.height)
            {
                problems.push(format!(
                    "display {:?}: region goes outside stage {:?} ({}x{})",
                    display.id, stage.id, stage.width, stage.height
                ));
            }
        }
        if problems.is_empty() {
            Ok(())
        } else {
            fail(problems.join("; "))
        }
    }
}

fn ordinal(n: usize) -> String {
    let suffix = match (n % 10, n % 100) {
        (1, 11) | (2, 12) | (3, 13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("{n}{suffix}")
}

fn load_audio(obj: &Obj) -> Result<AudioSetup> {
    let mut setup = AudioSetup::default();
    for (i, item) in obj.list("outputs")?.iter().enumerate() {
        let o = Obj::new(item, format!("audio output {}", i + 1))?;
        let id = o.required("id")?;
        let channels = match o.get("channels") {
            None => vec!["1".to_string()],
            Some(Value::Number(n)) => match n.as_u64() {
                Some(count) if count >= 1 => (1..=count).map(|c| c.to_string()).collect(),
                _ => return o.err("channels", "an output needs at least one channel"),
            },
            Some(Value::Sequence(names)) if !names.is_empty() => names
                .iter()
                .map(|n| {
                    scalar_text(n).map_or_else(|| o.err("channels", "expected channel names"), Ok)
                })
                .collect::<Result<Vec<_>>>()?,
            Some(_) => return o.err("channels", "expected a channel count or a list of names"),
        };
        setup.outputs.push(AudioOutput {
            id,
            name: o.text_or("name", "")?,
            channels,
        });
    }
    for (i, item) in obj.list("devices")?.iter().enumerate() {
        let d = Obj::new(item, format!("audio device {}", i + 1))?;
        let mut routes = Vec::new();
        if let Some(Value::Mapping(map)) = d.get("routes") {
            for (k, v) in map {
                let key = scalar_text(k).unwrap_or_default();
                let dests = match v {
                    Value::Number(n) => vec![n.as_u64().unwrap_or(0) as u32],
                    Value::Sequence(items) => items
                        .iter()
                        .map(|x| x.as_u64().unwrap_or(0) as u32)
                        .collect(),
                    _ => return d.err("routes", format!("{key}: expected device channel numbers")),
                };
                if dests.contains(&0) {
                    return d.err("routes", format!("{key}: device channels count from 1"));
                }
                routes.push((key, dests));
            }
        }
        setup.devices.push(AudioDevice {
            id: d.required("id")?,
            name: d.text_or("name", "")?,
            routes,
        });
    }
    Ok(setup)
}

fn load_video(obj: &Obj) -> Result<VideoSetup> {
    let mut setup = VideoSetup::default();
    for (i, item) in obj.list("stages")?.iter().enumerate() {
        let s = Obj::new(item, format!("stage {}", i + 1))?;
        setup.stages.push(Stage {
            id: s.required("id")?,
            name: s.text_or("name", "")?,
            width: s
                .pixels("width", 1)?
                .map_or_else(|| s.err("width", "is required"), Ok)?,
            height: s
                .pixels("height", 1)?
                .map_or_else(|| s.err("height", "is required"), Ok)?,
        });
    }
    for (i, item) in obj.list("displays")?.iter().enumerate() {
        let d = Obj::new(item, format!("display {}", i + 1))?;
        let region = match d.get("region") {
            None => None,
            Some(v) => {
                let r = Obj::new(v, format!("{}: region", d.at))?;
                let need = |key: &str| {
                    r.pixels(key, 1)?
                        .map_or_else(|| r.err(key, "is required"), Ok)
                };
                Some(Region {
                    x: r.pixels("x", 0)?.unwrap_or(0),
                    y: r.pixels("y", 0)?.unwrap_or(0),
                    width: need("width")?,
                    height: need("height")?,
                })
            }
        };
        setup.displays.push(Display {
            id: d.required("id")?,
            name: d.text_or("name", "")?,
            stage: d.required("stage")?,
            region,
        });
    }
    Ok(setup)
}

/// A percentage, 0-100: 50 or "50%".
fn parse_percent(value: &Value) -> std::result::Result<f64, String> {
    let v = match value {
        Value::Number(n) => n.as_f64().ok_or("not a number")?,
        Value::String(s) => s
            .trim()
            .strip_suffix('%')
            .unwrap_or(s.trim())
            .trim()
            .parse::<f64>()
            .map_err(|_| format!("cannot read {s:?} as a percentage; use 0-100 or \"50%\""))?,
        _ => return Err("expected a percentage, 0-100".into()),
    };
    if !(0.0..=100.0).contains(&v) {
        return Err(format!("{v} is outside 0-100"));
    }
    Ok(v)
}

impl Obj<'_> {
    /// A whole number of pixels, at least `min`.
    fn pixels(&self, key: &str, min: u64) -> Result<Option<u32>> {
        match self.get(key) {
            None => Ok(None),
            Some(Value::Number(n)) => match n.as_u64() {
                Some(v) if v >= min && v <= u32::MAX as u64 => Ok(Some(v as u32)),
                _ => self.err(
                    key,
                    format!("expected a whole number of pixels, {min} or more"),
                ),
            },
            Some(_) => self.err(key, "expected a whole number of pixels"),
        }
    }

    fn percent(&self, key: &str) -> Result<Option<f64>> {
        self.get(key)
            .map(parse_percent)
            .transpose()
            .or_else(|e| self.err(key, e))
    }

    /// {x, y} in pixels.
    fn point(&self, key: &str) -> Result<Option<(f64, f64)>> {
        let Some(v) = self.get(key) else {
            return Ok(None);
        };
        let p = Obj::new(v, format!("{}: {key}", self.at))?;
        Ok(Some((
            p.number("x")?.unwrap_or(0.0),
            p.number("y")?.unwrap_or(0.0),
        )))
    }

    /// One number for both directions, or {x, y}; each more than 0.
    fn scale(&self, key: &str) -> Result<Option<(f64, f64)>> {
        let scale = match self.get(key) {
            None => return Ok(None),
            Some(Value::Number(n)) => {
                let v = n.as_f64().unwrap_or(0.0);
                (v, v)
            }
            Some(v @ Value::Mapping(_)) => {
                let s = Obj::new(v, format!("{}: {key}", self.at))?;
                (s.number("x")?.unwrap_or(1.0), s.number("y")?.unwrap_or(1.0))
            }
            Some(_) => return self.err(key, "expected a number or {x, y}"),
        };
        if scale.0 <= 0.0 || scale.1 <= 0.0 {
            return self.err(key, "must be more than 0");
        }
        Ok(Some(scale))
    }
}

fn visual(obj: &Obj) -> Result<Visual> {
    let layer = match obj.number("layer")? {
        None => None,
        Some(l) if l.fract() == 0.0 && (0.0..=1000.0).contains(&l) => Some(l as u32),
        Some(_) => return obj.err("layer", "expected a whole number, 0-1000"),
    };
    Ok(Visual {
        stage: obj.text("stage")?,
        layer,
        opacity: obj.percent("opacity")?.unwrap_or(100.0),
        fit: obj.choice(
            "fit",
            &[
                ("fit", Fit::Fit),
                ("fill", Fit::Fill),
                ("stretch", Fit::Stretch),
                ("none", Fit::None),
            ],
            Fit::Fit,
        )?,
        position: obj.point("position")?.unwrap_or((0.0, 0.0)),
        scale: obj.scale("scale")?.unwrap_or((1.0, 1.0)),
        rotation: obj.number("rotation")?.unwrap_or(0.0),
    })
}

impl Loader {
    fn new_id(&mut self, kind: &str) -> String {
        self.generated += 1;
        format!("{kind}-{}", self.generated)
    }

    fn cue(&mut self, value: &Value, at: &str) -> Result<Cue> {
        let obj = Obj::new(value, at)?;
        let type_name = obj.required("type")?;
        let id = obj.text("id")?.unwrap_or_else(|| self.new_id("cue"));
        let number = obj.text_or("number", "")?;
        let name = obj.text_or("name", "")?;
        let label = if !number.is_empty() {
            format!("cue {number}")
        } else {
            format!("{type_name} cue {id:?}")
        };
        let obj = Obj {
            map: obj.map,
            at: label.clone(),
        };

        let mut triggers = Vec::new();
        for (i, t) in obj.list("triggers")?.iter().enumerate() {
            let t = Obj::new(t, format!("{label}: trigger {}", i + 1))?;
            triggers.push(match t.required("type")?.as_str() {
                "hotkey" => Trigger::Hotkey(normalize_key(&t.required("key")?)),
                "cue" => Trigger::Cue {
                    cue: t.required("cue")?,
                    event: t.choice(
                        "event",
                        &[("start", CueEvent::Start), ("end", CueEvent::End)],
                        CueEvent::End,
                    )?,
                    offset: t.duration_or("offset", 0.0)?,
                },
                other => Trigger::Other(other.to_string()),
            });
        }

        let kind = match type_name.as_str() {
            "memo" => CueKind::Memo,
            "wait" => CueKind::Wait {
                duration: obj.duration_or("duration", 0.0)?,
            },
            "start" => CueKind::Start {
                target: obj.required("target")?,
            },
            "stop" => CueKind::Stop {
                target: obj.required("target")?,
            },
            "pause" => CueKind::Pause {
                target: obj.required("target")?,
            },
            "fade" => CueKind::Fade(Fade {
                target: obj.required("target")?,
                duration: obj.duration_or("duration", 5.0)?,
                curve: obj.choice(
                    "curve",
                    &[
                        ("s_curve", FadeCurve::SCurve),
                        ("linear", FadeCurve::Linear),
                    ],
                    FadeCurve::SCurve,
                )?,
                relative: obj.choice("mode", &[("absolute", false), ("relative", true)], false)?,
                level: obj.level("level")?,
                outputs: sends(&obj)?,
                rate: match obj.number("rate")? {
                    Some(r) if r <= 0.0 => return obj.err("rate", "must be more than 0"),
                    r => r,
                },
                opacity: obj.percent("opacity")?,
                position: obj.point("position")?,
                scale: obj.scale("scale")?,
                rotation: obj.number("rotation")?,
                stop_target_when_done: obj.flag("stop_target_when_done", false)?,
            }),
            "group" => {
                let mut cues = Vec::new();
                for (j, c) in obj.list("cues")?.iter().enumerate() {
                    cues.push(self.cue(c, &format!("{} cue in {label}", ordinal(j + 1)))?);
                }
                let mode = obj.choice(
                    "mode",
                    &[
                        ("timeline", GroupMode::Timeline),
                        ("start_first", GroupMode::StartFirst),
                        ("start_first_and_enter", GroupMode::StartFirstAndEnter),
                        ("start_random", GroupMode::StartRandom),
                        ("playlist", GroupMode::Playlist),
                    ],
                    GroupMode::Timeline,
                )?;
                CueKind::Group { mode, cues }
            }
            "audio" => CueKind::Audio(playback(&obj)?),
            "video" => CueKind::Video {
                playback: playback(&obj)?,
                visual: visual(&obj)?,
                hold_last_frame: obj.flag("hold_last_frame", false)?,
            },
            "image" => CueKind::Image {
                media: media(&obj)?,
                visual: visual(&obj)?,
                duration: obj.duration("duration")?,
            },
            "light" => CueKind::Light {
                duration: obj.duration_or("duration", 3.0)?,
                up: obj.duration("up")?,
                down: obj.duration("down")?,
            },
            "script" => {
                obj.choice("language", &[("luau", ())], ())?;
                let code = obj.text_or("code", "")?;
                if code.chars().count() > SCRIPT_MAX_LENGTH {
                    return obj.err(
                        "code",
                        format!("is longer than {SCRIPT_MAX_LENGTH} characters"),
                    );
                }
                CueKind::Script { code }
            }
            other => return fail(format!("{at}: unknown cue type {other:?}")),
        };

        Ok(Cue {
            id,
            number,
            name,
            armed: obj.flag("armed", true)?,
            pre_wait: obj.duration_or("pre_wait", 0.0)?,
            post_wait: obj.duration_or("post_wait", 0.0)?,
            continue_mode: obj.choice(
                "continue",
                &[
                    ("none", ContinueMode::None),
                    ("auto_continue", ContinueMode::AutoContinue),
                    ("auto_follow", ContinueMode::AutoFollow),
                ],
                ContinueMode::None,
            )?,
            triggers,
            retrigger: match obj.get("retrigger") {
                None => None,
                Some(_) => Some(obj.choice(
                    "retrigger",
                    &[
                        ("none", Retrigger::None),
                        ("restart", Retrigger::Restart),
                        ("stop", Retrigger::Stop),
                        ("pause", Retrigger::Pause),
                        ("fade_and_stop", Retrigger::FadeAndStop),
                        ("devamp", Retrigger::Devamp),
                    ],
                    Retrigger::None,
                )?),
            },
            kind,
        })
    }
}

fn media(obj: &Obj) -> Result<Media> {
    let source = match obj.get("source") {
        None => None,
        Some(Value::String(url)) => Some(Source::Url(url.clone())),
        Some(v @ Value::Mapping(_)) => {
            let s = Obj::new(v, format!("{}: source", obj.at))?;
            if let Some(id) = s.text("google_drive_file")? {
                Some(Source::GoogleDriveFile {
                    id,
                    name: s.text("name")?,
                })
            } else if let Some(folder) = s.text("folder")? {
                Some(Source::Folder {
                    folder,
                    name: s.required("name")?,
                })
            } else {
                return obj.err(
                    "source",
                    "expected a URL, {google_drive_file, name} or {folder, name}",
                );
            }
        }
        Some(_) => return obj.err("source", "expected a URL or a mapping"),
    };
    let file = obj.text("file")?;
    if file.is_none() && source.is_none() {
        return fail(format!("{}: give a file, a source, or both", obj.at));
    }
    if file.is_none() && matches!(source, Some(Source::GoogleDriveFile { name: None, .. })) {
        return fail(format!(
            "{}: a google_drive_file source needs a name (or give the cue a file)",
            obj.at
        ));
    }
    Ok(Media {
        file,
        source,
        sha256: obj.text("sha256")?.map(|s| s.to_lowercase()),
        fade_in: obj.duration_or("fade_in", 0.0)?,
        fade_out: obj.duration_or("fade_out", 0.0)?,
    })
}

fn playback(obj: &Obj) -> Result<Playback> {
    let start = obj.duration_or("start", 0.0)?;
    let end = obj.duration("end")?;
    if let Some(end) = end
        && end <= start
    {
        return obj.err("end", "must be after start");
    }
    let rate = obj.number("rate")?.unwrap_or(1.0);
    if rate <= 0.0 {
        return obj.err("rate", "must be more than 0");
    }
    Ok(Playback {
        media: media(obj)?,
        file_channels: obj.count("file_channels")?,
        start,
        end,
        play_count: obj.count("play_count")?.unwrap_or(1),
        looped: obj.flag("loop", false)?,
        rate,
        preserve_pitch: obj.flag("preserve_pitch", true)?,
        level: obj.level("level")?.unwrap_or(0.0),
        outputs: sends(obj)?,
    })
}

fn sends(obj: &Obj) -> Result<Vec<(String, Send)>> {
    let Some(value) = obj.get("outputs") else {
        return Ok(Vec::new());
    };
    let Value::Mapping(map) = value else {
        return obj.err("outputs", "expected output id -> send");
    };
    let mut out = Vec::new();
    for (k, v) in map {
        let id = scalar_text(k).unwrap_or_default();
        let send = match v {
            Value::Mapping(_) => {
                let s = Obj::new(v, format!("{}: outputs: {id}", obj.at))?;
                let matrix = match s.get("matrix") {
                    None => None,
                    Some(Value::Mapping(rows)) => {
                        let mut matrix = Vec::new();
                        for (ch, sources) in rows {
                            let Value::Mapping(sources) = sources else {
                                return s.err(
                                    "matrix",
                                    "expected output channel -> {file channel: dB}",
                                );
                            };
                            let mut row = Vec::new();
                            for (fc, db) in sources {
                                // A number, or its text (JSON keys are always text).
                                let fc = fc
                                    .as_u64()
                                    .or_else(|| fc.as_str().and_then(|s| s.trim().parse().ok()))
                                    .filter(|n| *n >= 1)
                                    .ok_or_else(|| {
                                        LoadError(format!(
                                            "{}: matrix: file channels count from 1",
                                            s.at
                                        ))
                                    })?;
                                row.push((
                                    fc as u32,
                                    parse_level(db)
                                        .map_err(|e| LoadError(format!("{}: matrix: {e}", s.at)))?,
                                ));
                            }
                            matrix.push((scalar_text(ch).unwrap_or_default(), row));
                        }
                        Some(matrix)
                    }
                    Some(_) => {
                        return s.err("matrix", "expected output channel -> {file channel: dB}");
                    }
                };
                Send {
                    level: s.level("level")?,
                    matrix,
                }
            }
            other => Send {
                level: Some(
                    parse_level(other)
                        .map_err(|e| LoadError(format!("{}: outputs: {id}: {e}", obj.at)))?,
                ),
                matrix: None,
            },
        };
        out.push((id, send));
    }
    Ok(out)
}

/// The routing used when a send gives no matrix (RUNTIME.md §4.1.1).
pub fn default_matrix(
    file_channels: u32,
    output_channels: &[String],
) -> Vec<(String, Vec<(u32, f64)>)> {
    if file_channels == 1 {
        return output_channels
            .iter()
            .map(|c| (c.clone(), vec![(1, 0.0)]))
            .collect();
    }
    if output_channels.len() == 1 {
        return vec![(
            output_channels[0].clone(),
            (1..=file_channels).map(|i| (i, -3.0)).collect(),
        )];
    }
    output_channels
        .iter()
        .enumerate()
        .filter(|(i, _)| (*i as u32) < file_channels)
        .map(|(i, c)| (c.clone(), vec![(i as u32 + 1, 0.0)]))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations() {
        let d = |s: &str| parse_duration(&Value::String(s.into()));
        assert_eq!(d("500ms"), Ok(0.5));
        assert_eq!(d("5s"), Ok(5.0));
        assert_eq!(d("2m"), Ok(120.0));
        assert_eq!(d("1:23.5"), Ok(83.5));
        assert_eq!(d("1:02:03"), Ok(3723.0));
        assert!(d("1:60").is_err());
        assert!(d("-1").is_err());
        assert!(d("soon").is_err());
    }

    #[test]
    fn levels() {
        let l = |s: &str| parse_level(&Value::String(s.into()));
        assert_eq!(l("-6dB"), Ok(-6.0));
        assert_eq!(l("-inf"), Ok(f64::NEG_INFINITY));
        assert_eq!(l("-inf dB"), Ok(f64::NEG_INFINITY));
        assert!(l("80").is_err());
    }

    #[test]
    fn keys() {
        assert_eq!(normalize_key("Shift+T"), "shift+t");
        assert_eq!(normalize_key("Command+Option+X"), "alt+cmd+x");
        assert_eq!(normalize_key("F5"), "f5");
    }

    #[test]
    fn file_names_from_urls() {
        assert_eq!(
            file_name_from_url("https://example.com/sfx/thunder%20clap.wav?x=1"),
            "thunder clap.wav"
        );
        assert_eq!(
            file_name_from_url("https://example.com/a/b:c.wav"),
            "b_c.wav"
        );
    }

    #[test]
    fn loads_a_show() {
        let show = load_str(
            r#"
cute: 1
title: Test
audio:
  outputs: [{id: mains, channels: [L, R]}, {id: sub, channels: 1}]
cue_lists:
  - id: main
    cues:
      - {type: audio, id: rain, number: 1, source: "https://x.org/rain.wav", outputs: {mains: -6, sub: {level: 0, matrix: {"1": {1: -3, 2: -3}}}}}
      - {type: group, id: g, mode: playlist, cues: [{type: wait, id: w, duration: 2s}]}
      - {type: fade, id: f, target: rain, level: -inf, duration: "1:00"}
"#,
        )
        .unwrap();
        assert_eq!(show.cue_lists[0].cues.len(), 3);
        let rain = show.find("rain").unwrap();
        assert_eq!(rain.number, "1");
        let p = rain.playback().unwrap();
        assert_eq!(show.media_path(&p.media), "media/rain.wav");
        assert_eq!(
            p.outputs[0],
            (
                "mains".into(),
                Send {
                    level: Some(-6.0),
                    matrix: None
                }
            )
        );
        assert_eq!(
            p.outputs[1].1.matrix.as_ref().unwrap()[0],
            ("1".into(), vec![(1, -3.0), (2, -3.0)])
        );
        assert!(
            matches!(show.find("w").unwrap().kind, CueKind::Wait { duration } if duration == 2.0)
        );
        assert!(
            matches!(&show.find("f").unwrap().kind, CueKind::Fade(f) if f.level == Some(f64::NEG_INFINITY) && f.duration == 60.0)
        );
    }

    #[test]
    fn reports_problems() {
        let err = load_str("cute: 1\ncue_lists: [{id: m, cues: [{type: stop, id: s, target: nope}, {type: memo, id: s}]}]").unwrap_err();
        assert!(err.0.contains("duplicate id \"s\""), "{err}");
        assert!(err.0.contains("targets unknown id \"nope\""), "{err}");
        assert!(load_str("title: x").unwrap_err().0.contains("cute: 1"));
    }

    #[test]
    fn loads_video_setup_and_placement() {
        let show = load_str(
            "cute: 1
video:
  stages: [{id: main, width: 1920, height: 1080}, {id: cyc, width: 4000, height: 1000}]
  displays: [{id: l, name: DISPLAY2, stage: cyc, region: {x: 0, width: 2000, height: 1000}}]
cue_lists: [{id: m, cues: [
  {type: video, id: v, file: a.mp4, stage: cyc, layer: 3, opacity: '40%', fit: none,
   position: {x: 5}, scale: {x: 2}, rotation: -15, hold_last_frame: true},
  {type: image, id: i, file: b.png, scale: 0.5},
  {type: fade, id: f, target: i, opacity: 0, position: {x: 1, y: 2}, scale: 3}]}]",
        )
        .unwrap();
        assert_eq!(show.video.stages[1].width, 4000);
        let d = &show.video.displays[0];
        assert_eq!((d.name.as_str(), d.stage.as_str()), ("DISPLAY2", "cyc"));
        assert_eq!(
            d.region,
            Some(Region {
                x: 0,
                y: 0,
                width: 2000,
                height: 1000
            })
        );
        let v = show.find("v").unwrap().visual().unwrap();
        assert_eq!(
            v,
            &Visual {
                stage: Some("cyc".into()),
                layer: Some(3),
                opacity: 40.0,
                fit: Fit::None,
                position: (5.0, 0.0),
                scale: (2.0, 1.0),
                rotation: -15.0,
            }
        );
        let i = show.find("i").unwrap().visual().unwrap();
        assert_eq!((i.scale, i.opacity, i.fit), ((0.5, 0.5), 100.0, Fit::Fit));
        assert_eq!(show.video.stage_for(i).unwrap().id, "main");
        let CueKind::Fade(f) = &show.find("f").unwrap().kind else {
            panic!()
        };
        assert!(f.fades_picture());
        assert_eq!(
            (f.opacity, f.position, f.scale),
            (Some(0.0), Some((1.0, 2.0)), Some((3.0, 3.0)))
        );
    }

    #[test]
    fn reports_video_problems() {
        let err = load_str(
            "cute: 1
video:
  stages: [{id: main, width: 100, height: 100}]
  displays: [{id: d, stage: main, region: {x: 50, width: 60, height: 10}}, {id: e, stage: gone}]
cue_lists: [{id: m, cues: [{type: image, id: i, file: b.png, stage: nope}]}]",
        )
        .unwrap_err();
        assert!(err.0.contains("plays on unknown stage \"nope\""), "{err}");
        assert!(err.0.contains("region goes outside stage"), "{err}");
        assert!(err.0.contains("shows unknown stage \"gone\""), "{err}");
        let bad = |cue: &str| {
            load_str(&format!(
                "cute: 1\ncue_lists: [{{id: m, cues: [{{type: image, id: i, file: b.png, {cue}}}]}}]"
            ))
            .unwrap_err()
            .0
        };
        assert!(bad("opacity: 120").contains("outside 0-100"));
        assert!(bad("scale: 0").contains("more than 0"));
        assert!(bad("layer: 1001").contains("0-1000"));
        assert!(bad("fit: crop").contains("isn't one of"));
    }
}
