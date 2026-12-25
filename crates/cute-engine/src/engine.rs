//! The cue engine: runs a show as cute's RUNTIME.md describes.
//!
//! It is driven from outside: `advance(t)` runs everything due up to show
//! time `t`; `go`, `start`, `stop`, ... act at the current time. It decides
//! *what* happens and *when* (`events`) and what each sound's levels are
//! (`values`); playing audio is up to whoever drives it.
//!
//! This is a port of cute's reference engine (`cute.runtime`) and is checked
//! against the same conformance cases.

use crate::show::*;
use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap};
use std::fmt;
use std::rc::Rc;

pub const FLOOR_DB: f64 = -120.0;
pub const PANIC_TIME: f64 = 1.0;
pub const RETRIGGER_FADE: f64 = 1.0;
const MAX_EVENTS: usize = 100_000;
const INF: f64 = f64::INFINITY;

#[derive(Debug, Clone, PartialEq)]
pub struct EngineError(pub String);

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for EngineError {}

type Result<T> = std::result::Result<T, EngineError>;

/// What the engine needs to know about a media file.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MediaInfo {
    /// Seconds.
    pub length: f64,
    pub channels: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum EventKind {
    Start,
    Action,
    End,
    Stopped,
    Paused,
    Resumed,
    /// `list` has a new playhead: `cue`, or none.
    Playhead,
    Values(Box<Values>),
    Look(Look),
    /// A script cue's `show.log` or `print` output (§4.4).
    Log(String),
    /// A script cue's script failed or reached a limit: the message names the cue and line.
    Error(String),
}

impl EventKind {
    pub fn name(&self) -> &'static str {
        match self {
            EventKind::Log(_) => "log",
            EventKind::Error(_) => "error",
            EventKind::Start => "start",
            EventKind::Action => "action",
            EventKind::End => "end",
            EventKind::Stopped => "stopped",
            EventKind::Paused => "paused",
            EventKind::Resumed => "resumed",
            EventKind::Playhead => "playhead",
            EventKind::Values(_) => "values",
            EventKind::Look(_) => "look",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub at: f64,
    pub cue: Option<String>,
    pub list: Option<String>,
    pub kind: EventKind,
}

/// A sounding cue's values at a moment (RUNTIME.md §4.1).
#[derive(Debug, Clone, PartialEq)]
pub struct Values {
    pub level: f64,
    pub rate: f64,
    /// Output id -> send level.
    pub outputs: Vec<(String, f64)>,
    pub envelope: f64,
    /// File seconds played, across passes.
    pub position: f64,
    /// "output.channel" -> [(file channel, dB)]: everything added up.
    pub gains: Vec<(String, Vec<(String, f64)>)>,
}

/// How a picture (a video or image cue) looks at a moment: its visual fields
/// as fades have moved them (§4.2), with `fade_in`/`fade_out` taking opacity
/// up from and down to nothing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    /// 0-100.
    pub opacity: f64,
    pub position: (f64, f64),
    pub scale: (f64, f64),
    /// Degrees clockwise.
    pub rotation: f64,
}

/// The values a picture fade moves, as kept per run.
const PICTURE_KEYS: [&str; 6] = [
    "opacity",
    "position.x",
    "position.y",
    "scale.x",
    "scale.y",
    "rotation",
];

/// Whether a value is a level in dB (faded in dB, −inf at the floor).
fn is_level(key: &str) -> bool {
    matches!(key, "level" | "panic" | "retrigger") || key.starts_with("outputs.")
}

/// The output of a send level's key ("outputs.{output}.level").
fn send_output(key: &str) -> Option<&str> {
    let out = key.strip_prefix("outputs.")?.strip_suffix(".level")?;
    (!out.is_empty() && !out.contains('.')).then_some(out)
}

/// An active cue's progress (`Engine::status`).
#[derive(Debug, Clone, PartialEq)]
pub struct RunStatus {
    pub cue: String,
    pub list: String,
    pub paused: bool,
    /// Past its pre-wait.
    pub acting: bool,
    /// Being faded out by a retrigger's fade_and_stop. (A stop all's fade
    /// is `Engine::stop_all_ends`.)
    pub stopping: bool,
    /// Seconds of action on the cue's own clock: negative during the pre-wait.
    pub elapsed: f64,
    /// The action's whole length, when it is known and finite.
    pub duration: Option<f64>,
    /// A sounding cue's main level and send levels now, for riding (empty
    /// for other cues, and during the pre-wait).
    pub levels: Vec<LiveLevel>,
}

/// One of a sounding cue's levels, as it is now (`RunStatus::levels`).
#[derive(Debug, Clone, PartialEq)]
pub struct LiveLevel {
    /// "level", or "outputs.{output}.level": the key `Engine::ride` takes.
    pub key: String,
    /// The output, for a send level.
    pub output: Option<String>,
    /// dB now (with any fade), -inf for silence.
    pub db: f64,
    /// Set by a ride, and no fade has taken it over since.
    pub ridden: bool,
}

// --- Curves -------------------------------------------------------------------

fn shape(curve: FadeCurve, p: f64) -> f64 {
    let p = p.clamp(0.0, 1.0);
    match curve {
        FadeCurve::Linear => p,
        FadeCurve::SCurve => p * p * (3.0 - 2.0 * p),
    }
}

/// The integral of `shape` from 0 to p.
fn shape_integral(curve: FadeCurve, p: f64) -> f64 {
    let p = p.clamp(0.0, 1.0);
    match curve {
        FadeCurve::Linear => p * p / 2.0,
        FadeCurve::SCurve => p.powi(3) - p.powi(4) / 2.0,
    }
}

fn floor_db(v: f64) -> f64 {
    if v == f64::NEG_INFINITY { FLOOR_DB } else { v }
}

// --- Arenas -------------------------------------------------------------------

type RunId = usize;
type ClockId = usize;
type TimerId = usize;
type PendingId = usize;

/// A cue's own time: runs with the show clock, except while paused.
#[derive(Debug)]
struct Clock {
    offset: f64,
    paused_at: Option<f64>,
    generation: u64,
    timers: Vec<TimerId>,
}

#[derive(Debug, Clone, Copy)]
enum Act {
    Action(RunId),
    End(RunId),
    Fire(PendingId),
    StopTargets(RunId),
    SettleFade(RunId),
    Stop(RunId),
    StopEverything,
}

#[derive(Debug)]
struct Timer {
    /// Local time on `clock`, or show time with no clock.
    due: f64,
    clock: Option<ClockId>,
    act: Act,
    cancelled: bool,
}

#[derive(Debug, PartialEq)]
struct Entry {
    time: f64,
    seq: u64,
    timer: TimerId,
    generation: u64,
}

impl Eq for Entry {}

impl Ord for Entry {
    fn cmp(&self, other: &Self) -> Ordering {
        // BinaryHeap is a max-heap: reverse for earliest first, then first scheduled.
        other
            .time
            .total_cmp(&self.time)
            .then(other.seq.cmp(&self.seq))
    }
}

impl PartialOrd for Entry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Debug, Clone, Copy)]
enum Progress {
    /// A fade cue's: how far through its duration it is, on its clock.
    Fade {
        clock: ClockId,
        local0: f64,
        duration: f64,
    },
    /// Stop all's: show time.
    Show { start: f64, length: f64 },
    /// retrigger fade_and_stop's: the cue's own clock.
    Run {
        clock: ClockId,
        local0: f64,
        length: f64,
    },
}

#[derive(Debug, Clone, Copy)]
struct Ramp {
    start: f64,
    end: f64,
    curve: FadeCurve,
    progress: Progress,
    db: bool,
    fade: Option<RunId>,
}

#[derive(Debug, Clone, Copy)]
struct Param {
    value: f64,
    ramp: Option<Ramp>,
}

#[derive(Debug)]
struct Sound {
    pass_length: f64,
    needed: f64,
    position: f64,
    since: f64,
}

#[derive(Debug)]
struct Run {
    cue: String,
    /// The cue as it was when this run started: a run plays on as it
    /// started, even if the show is edited meanwhile (see `update_show`).
    def: Rc<Cue>,
    list: String,
    scope: Option<RunId>,
    clock: ClockId,
    acting: bool,
    stopping: bool,
    timers: Vec<TimerId>,
    pending: Vec<PendingId>,
    params: Vec<(String, Param)>,
    sound: Option<Sound>,
    faded: Vec<(RunId, String)>,
    fade_targets: Vec<RunId>,
    end_timer: Option<TimerId>,
    /// Levels the operator has ridden (`Engine::ride`), until a fade takes one over.
    ridden: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PendingKind {
    Continue,
    Playlist,
    Trigger,
}

#[derive(Debug)]
struct Pending {
    cue: String,
    kind: PendingKind,
    scope: Option<RunId>,
    list: String,
    clock: ClockId,
    timer: Option<TimerId>,
}

/// Where a cue sits in the show.
#[derive(Debug, Clone)]
struct Place {
    list: String,
    parent: Option<String>,
    /// The ids of its sequence (its list's or group's cues) and its index there.
    siblings: std::rc::Rc<Vec<String>>,
    index: usize,
    order: usize,
}

// --- The engine ------------------------------------------------------------------

pub struct Engine {
    pub show: Show,
    pub now: f64,
    pub events: Vec<Event>,
    pub panic_time: f64,
    pub playheads: Vec<(String, Option<String>)>,
    cues: HashMap<String, Rc<Cue>>,
    places: HashMap<String, Place>,
    media: HashMap<String, MediaInfo>,
    cue_triggers: HashMap<(String, bool), Vec<(String, f64)>>,
    hotkeys: HashMap<String, Vec<String>>,
    heap: BinaryHeap<Entry>,
    seq: u64,
    clocks: Vec<Clock>,
    timers: Vec<Timer>,
    runs: Vec<Run>,
    /// Active runs, in the order they started.
    active: Vec<RunId>,
    pendings: Vec<Pending>,
    /// Live pending starts, in the order they were made.
    live: Vec<PendingId>,
    panic: Option<TimerId>,
    bags: HashMap<String, Vec<String>>,
    rng: u64,
}

impl Engine {
    /// `media` gives each sound's length and channels by its path (`Show::media_path`).
    pub fn new(show: Show, media: impl Fn(&str) -> Option<MediaInfo>) -> Result<Engine> {
        let mut engine = Engine {
            now: 0.0,
            events: Vec::new(),
            panic_time: PANIC_TIME,
            playheads: show
                .cue_lists
                .iter()
                .map(|l| (l.id.clone(), l.cues.first().map(|c| c.id.clone())))
                .collect(),
            cues: HashMap::new(),
            places: HashMap::new(),
            media: HashMap::new(),
            cue_triggers: HashMap::new(),
            hotkeys: HashMap::new(),
            heap: BinaryHeap::new(),
            seq: 0,
            clocks: Vec::new(),
            timers: Vec::new(),
            runs: Vec::new(),
            active: Vec::new(),
            pendings: Vec::new(),
            live: Vec::new(),
            panic: None,
            bags: HashMap::new(),
            rng: 0x9E37_79B9_7F4A_7C15,
            show,
        };
        let mut order = 0;
        for list in engine.show.cue_lists.clone() {
            engine.index(&list.cues, &list.id, None, &mut order);
        }
        engine.index_triggers();
        let mut infos = HashMap::new();
        for cue in engine.show.walk() {
            if let Some(p) = cue.playback() {
                let path = engine.show.media_path(&p.media);
                let info = media(&path).ok_or_else(|| {
                    EngineError(format!("{}: no length known for {path:?}", cue.label()))
                })?;
                infos.insert(cue.id.clone(), info);
            }
        }
        engine.media = infos;
        // Every script must compile before the show (§8).
        for cue in engine.show.walk() {
            if let CueKind::Script { code } = &cue.kind {
                check_script(code, &cue.label())?;
            }
        }
        Ok(engine)
    }

    /// Seed for start_random groups.
    pub fn seed(&mut self, seed: u64) {
        self.rng = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    }

    /// Take in an edited show, whose cues are where they were (the same
    /// lists and cues, by id, in the same places) and play the same files.
    /// Cues use their new definitions from their next start; cues running
    /// now play on as they started. Playheads, pendings and clocks carry on.
    /// A show whose cues moved, came or went, or changed file isn't taken
    /// (reopen it instead).
    pub fn update_show(&mut self, show: Show) -> Result<()> {
        fn shape(show: &Show) -> Vec<(String, String, Option<String>)> {
            fn walk(
                cues: &[Cue],
                list: &str,
                parent: Option<&str>,
                out: &mut Vec<(String, String, Option<String>)>,
            ) {
                for cue in cues {
                    out.push((cue.id.clone(), list.to_string(), parent.map(str::to_string)));
                    walk(cue.children(), list, Some(&cue.id), out);
                }
            }
            let mut out = Vec::new();
            for list in &show.cue_lists {
                out.push((list.id.clone(), String::new(), None));
                walk(&list.cues, &list.id, None, &mut out);
            }
            out
        }
        if shape(&show) != shape(&self.show) {
            return Err(EngineError(
                "the show's cues were added, removed or moved: reopen it".into(),
            ));
        }
        let file = |s: &Show, id: &str| {
            s.find(id)
                .and_then(|c| c.playback())
                .map(|p| s.media_path(&p.media))
        };
        for cue in show.walk() {
            if file(&show, &cue.id) != file(&self.show, &cue.id) {
                return Err(EngineError(format!(
                    "{}: its file changed: reopen the show",
                    cue.label()
                )));
            }
        }
        for cue in show.walk() {
            self.cues.insert(cue.id.clone(), Rc::new(cue.clone()));
        }
        self.show = show;
        self.cue_triggers.clear();
        self.hotkeys.clear();
        self.index_triggers();
        Ok(())
    }

    /// Who triggers whom: cue triggers and hotkeys, from the show.
    fn index_triggers(&mut self) {
        for cue in self.show.walk() {
            for trigger in &cue.triggers {
                match trigger {
                    Trigger::Cue {
                        cue: source,
                        event,
                        offset,
                    } => self
                        .cue_triggers
                        .entry((source.clone(), *event == CueEvent::Start))
                        .or_default()
                        .push((cue.id.clone(), *offset)),
                    Trigger::Hotkey(key) => self
                        .hotkeys
                        .entry(key.clone())
                        .or_default()
                        .push(cue.id.clone()),
                    Trigger::Other(_) => {}
                }
            }
        }
    }

    fn index(&mut self, cues: &[Cue], list: &str, parent: Option<&str>, order: &mut usize) {
        let siblings = std::rc::Rc::new(cues.iter().map(|c| c.id.clone()).collect::<Vec<_>>());
        for (index, cue) in cues.iter().enumerate() {
            self.cues.insert(cue.id.clone(), Rc::new(cue.clone()));
            self.places.insert(
                cue.id.clone(),
                Place {
                    list: list.to_string(),
                    parent: parent.map(str::to_string),
                    siblings: siblings.clone(),
                    index,
                    order: *order,
                },
            );
            *order += 1;
            self.index(cue.children(), list, Some(&cue.id), order);
        }
    }

    // --- operator controls

    /// GO on a cue list: start the cue at its playhead and move the playhead (§2).
    pub fn go(&mut self, list: &str) -> Result<()> {
        let Some(slot) = self.playheads.iter().position(|(l, _)| l == list) else {
            return Err(EngineError(format!("no cue list {list:?}")));
        };
        let Some(cue) = self.playheads[slot].1.clone() else {
            return Ok(());
        };
        self.start(&cue)?;
        let next = self.after_go(&cue);
        self.set_playhead_now(list, next);
        Ok(())
    }

    pub fn set_playhead(&mut self, list: &str, cue: Option<&str>) -> Result<()> {
        if let Some(cue) = cue
            && self.places.get(cue).map(|p| p.list.as_str()) != Some(list)
        {
            return Err(EngineError(format!("cue {cue:?} isn't in list {list:?}")));
        }
        self.set_playhead_now(list, cue.map(str::to_string));
        Ok(())
    }

    pub fn playhead(&self, list: &str) -> Option<&str> {
        self.playheads
            .iter()
            .find(|(l, _)| l == list)
            .and_then(|(_, c)| c.as_deref())
    }

    /// Start a cue (§3), or GO on a cue list.
    pub fn start(&mut self, id: &str) -> Result<()> {
        self.start_in(id, None)
    }

    /// Stop a cue, group or cue list (§6).
    pub fn stop(&mut self, id: &str) -> Result<()> {
        if self.is_list(id) {
            let drop: Vec<PendingId> = self
                .live
                .iter()
                .copied()
                .filter(|&p| {
                    self.pendings[p].list == id && self.pendings[p].kind != PendingKind::Trigger
                })
                .collect();
            for p in drop {
                self.drop_pending(p);
            }
            for run in self.top_runs(|e, r| e.runs[r].list == id) {
                self.stop_run(run);
            }
            return Ok(());
        }
        self.cue(id)?;
        if let Some(run) = self.active_run(id) {
            self.stop_run(run);
        }
        Ok(())
    }

    /// End a cue's action now, as if it had played out (an output saying it's
    /// done: a video at its last frame, a script that exited). Its end triggers
    /// and auto-follow run. It does nothing unless the cue is running its
    /// action: not when it's inactive, in its pre-wait, or paused.
    pub fn end_cue(&mut self, id: &str) -> Result<()> {
        if matches!(self.cue(id)?.kind, CueKind::Group { .. }) {
            return Err(EngineError(format!(
                "{}: a group ends when its cues do",
                self.cues[id].label()
            )));
        }
        if let Some(run) = self.active_run(id)
            && self.runs[run].acting
            && !self.paused(self.runs[run].clock)
        {
            self.end(run);
        }
        Ok(())
    }

    pub fn pause(&mut self, id: &str) -> Result<()> {
        self.pause_or_resume(id, true)
    }

    pub fn resume(&mut self, id: &str) -> Result<()> {
        self.pause_or_resume(id, false)
    }

    /// Fade every sound out over `panic_time`, then stop everything; a second time: stop now (§6).
    pub fn stop_all(&mut self) {
        for p in self.live.clone() {
            self.drop_pending(p);
        }
        if self.panic.is_some() || self.panic_time <= 0.0 {
            if let Some(t) = self.panic.take() {
                self.timers[t].cancelled = true;
            }
            self.stop_everything();
            return;
        }
        let progress = Progress::Show {
            start: self.now,
            length: self.panic_time,
        };
        for run in self.active.clone() {
            if !self.runs[run].params.is_empty() {
                self.ramp(
                    run,
                    "panic",
                    f64::NEG_INFINITY,
                    FadeCurve::Linear,
                    progress,
                    None,
                    false,
                );
            }
        }
        self.panic = Some(self.at(None, self.now + self.panic_time, Act::StopEverything));
    }

    /// A key press, for hotkey triggers (§7).
    pub fn key(&mut self, key: &str) -> Result<()> {
        for cue in self
            .hotkeys
            .get(&normalize_key(key))
            .cloned()
            .unwrap_or_default()
        {
            self.start(&cue)?;
        }
        Ok(())
    }

    /// Run everything due up to `until` (show time), then set the clock there.
    pub fn advance(&mut self, until: f64) -> Result<()> {
        // The runaway guard counts this call's events, not the whole show's.
        let first = self.events.len();
        while let Some(top) = self.heap.peek() {
            if top.time > until + 1e-12 {
                break;
            }
            let entry = self.heap.pop().expect("peeked");
            let timer = &self.timers[entry.timer];
            let stale = timer.cancelled
                || timer
                    .clock
                    .is_some_and(|c| self.clocks[c].generation != entry.generation);
            if stale {
                continue;
            }
            self.now = self.now.max(entry.time);
            self.timers[entry.timer].cancelled = true;
            let act = self.timers[entry.timer].act;
            self.perform(act)?;
            if self.events.len() - first > MAX_EVENTS {
                return Err(EngineError(
                    "too many events: do cues start each other with no delay?".into(),
                ));
            }
        }
        self.now = self.now.max(until);
        Ok(())
    }

    /// When the next thing is due, if anything is.
    pub fn next_due(&self) -> Option<f64> {
        self.heap
            .iter()
            .filter(|e| {
                let t = &self.timers[e.timer];
                !t.cancelled
                    && t.clock
                        .is_none_or(|c| self.clocks[c].generation == e.generation)
            })
            .map(|e| e.time)
            .min_by(f64::total_cmp)
    }

    /// Advance until nothing more is due, or `limit`.
    pub fn run_until_idle(&mut self, limit: f64) -> Result<()> {
        while let Some(t) = self.next_due() {
            if t > limit {
                break;
            }
            self.advance(t)?;
        }
        Ok(())
    }

    // --- state

    /// Ids of the active cues (waiting, running or paused), in the order they started.
    pub fn active(&self) -> Vec<String> {
        self.active
            .iter()
            .map(|&r| self.runs[r].cue.clone())
            .collect()
    }

    /// Progress of every active cue, in the order they started: for an operator's display.
    pub fn status(&self) -> Vec<RunStatus> {
        self.active
            .iter()
            .map(|&run| {
                let r = &self.runs[run];
                let pre_wait = r.def.pre_wait;
                let elapsed = self.local(r.clock, self.now) - pre_wait;
                let duration = if !r.acting {
                    None
                } else if r.sound.is_some() {
                    let left = self.remaining(run);
                    (left < INF).then(|| elapsed + left.max(0.0))
                } else {
                    r.timers
                        .iter()
                        .map(|&t| &self.timers[t])
                        .find(|t| !t.cancelled && matches!(t.act, Act::End(_)))
                        .map(|t| t.due - pre_wait)
                };
                RunStatus {
                    cue: r.cue.clone(),
                    list: r.list.clone(),
                    paused: self.paused(r.clock),
                    acting: r.acting,
                    stopping: r.stopping,
                    elapsed,
                    duration,
                    levels: self.live_levels(run),
                }
            })
            .collect()
    }

    fn live_levels(&self, run: RunId) -> Vec<LiveLevel> {
        let r = &self.runs[run];
        if r.sound.is_none() {
            return Vec::new();
        }
        r.params
            .iter()
            .filter_map(|(key, p)| {
                let output = if key == "level" {
                    None
                } else {
                    Some(send_output(key)?.to_string())
                };
                Some(LiveLevel {
                    key: key.clone(),
                    output,
                    db: self.param_at(p, self.now),
                    ridden: r.ridden.contains(key),
                })
            })
            .collect()
    }

    /// Ride one of a sounding cue's levels: set it now, live. `key` is "level"
    /// or "outputs.{output}.level" (an output the cue sends to). It takes over
    /// from any fade moving that level; a later fade takes over from it. Only
    /// this playback changes, never the show.
    pub fn ride(&mut self, cue: &str, key: &str, db: f64) -> Result<()> {
        let run = self
            .active_run(cue)
            .ok_or_else(|| EngineError(format!("cue {cue:?} isn't running")))?;
        if self.runs[run].sound.is_none() {
            return Err(EngineError(format!("cue {cue:?} isn't sounding")));
        }
        if !self.runs[run].def.armed {
            return Err(EngineError(format!("cue {cue:?} is disarmed")));
        }
        if key != "level" && send_output(key).is_none() {
            return Err(EngineError(format!("can't ride {key:?}")));
        }
        if self.param(run, key).is_none() {
            return Err(EngineError(format!("cue {cue:?} has no {key:?}")));
        }
        if db.is_nan() || db > crate::show::MAX_LEVEL {
            return Err(EngineError(format!(
                "a level is a number of dB up to +{}",
                crate::show::MAX_LEVEL
            )));
        }
        let value = if db <= FLOOR_DB {
            f64::NEG_INFINITY
        } else {
            db
        };
        self.set_param(run, key, Param { value, ramp: None });
        let ridden = &mut self.runs[run].ridden;
        if !ridden.iter().any(|k| k == key) {
            ridden.push(key.to_string());
        }
        Ok(())
    }

    /// When the stop all fading everything out ends (show time), if one is.
    pub fn stop_all_ends(&self) -> Option<f64> {
        self.panic
            .map(|t| &self.timers[t])
            .filter(|t| !t.cancelled)
            .map(|t| t.due)
    }

    pub fn is_paused(&self, cue: &str) -> bool {
        self.active_run(cue)
            .is_some_and(|r| self.clocks[self.runs[r].clock].paused_at.is_some())
    }

    /// A sounding cue's values now.
    pub fn values(&self, cue: &str) -> Option<Values> {
        let run = self.active_run(cue)?;
        let r = &self.runs[run];
        r.sound.as_ref()?;
        let now = self.now;
        let p: Vec<(String, f64)> = r
            .params
            .iter()
            .map(|(k, v)| (k.clone(), self.param_at(v, now)))
            .collect();
        let get = |key: &str| p.iter().find(|(k, _)| k == key).map(|(_, v)| *v);
        let envelope = self.envelope(run);
        let main = get("level").unwrap_or(0.0)
            + get("panic").unwrap_or(0.0)
            + get("retrigger").unwrap_or(0.0)
            + envelope;
        let mut outputs = Vec::new();
        let mut gains: Vec<(String, Vec<(String, f64)>)> = Vec::new();
        for (key, value) in &p {
            let parts: Vec<&str> = key.split('.').collect();
            if parts[0] != "outputs" {
                continue;
            }
            if parts[2] == "level" {
                outputs.push((parts[1].to_string(), *value));
            } else {
                let total =
                    value + get(&format!("outputs.{}.level", parts[1])).unwrap_or(0.0) + main;
                let name = format!("{}.{}", parts[1], parts[3]);
                match gains.iter_mut().find(|(n, _)| *n == name) {
                    Some((_, row)) => row.push((parts[4].to_string(), total)),
                    None => gains.push((name, vec![(parts[4].to_string(), total)])),
                }
            }
        }
        Some(Values {
            level: get("level").unwrap_or(0.0),
            rate: get("rate").unwrap_or(1.0),
            outputs,
            envelope,
            position: self.position(run, now),
            gains,
        })
    }

    /// A picture cue's look now: None unless it's a video or image cue past its pre-wait.
    pub fn look(&self, cue: &str) -> Option<Look> {
        let run = self.active_run(cue)?;
        self.param(run, "opacity")?;
        let get = |key: &str| self.param_value(run, key);
        Some(Look {
            opacity: (get("opacity") * self.picture_envelope(run)).clamp(0.0, 100.0),
            position: (get("position.x"), get("position.y")),
            scale: (get("scale.x"), get("scale.y")),
            rotation: get("rotation"),
        })
    }

    /// Record a cue's values as an event (the conformance cases' `probe`).
    pub fn probe(&mut self, cue: &str) {
        let kind = match self.values(cue) {
            Some(v) => EventKind::Values(Box::new(v)),
            None => EventKind::Values(Box::new(Values {
                level: f64::NAN,
                rate: f64::NAN,
                outputs: vec![],
                envelope: f64::NAN,
                position: f64::NAN,
                gains: vec![],
            })),
        };
        self.emit(kind, Some(cue), None);
    }

    /// Record a picture's look as an event (the conformance cases' `look`).
    pub fn probe_look(&mut self, cue: &str) {
        let look = self.look(cue).unwrap_or(Look {
            opacity: f64::NAN,
            position: (f64::NAN, f64::NAN),
            scale: (f64::NAN, f64::NAN),
            rotation: f64::NAN,
        });
        self.emit(EventKind::Look(look), Some(cue), None);
    }

    // --- scheduling

    fn new_clock(&mut self) -> ClockId {
        self.clocks.push(Clock {
            offset: self.now,
            paused_at: None,
            generation: 0,
            timers: Vec::new(),
        });
        self.clocks.len() - 1
    }

    fn local(&self, clock: ClockId, now: f64) -> f64 {
        let c = &self.clocks[clock];
        c.paused_at.unwrap_or(now) - c.offset
    }

    fn paused(&self, clock: ClockId) -> bool {
        self.clocks[clock].paused_at.is_some()
    }

    fn at(&mut self, clock: Option<ClockId>, due: f64, act: Act) -> TimerId {
        self.timers.push(Timer {
            due,
            clock,
            act,
            cancelled: false,
        });
        let id = self.timers.len() - 1;
        if let Some(c) = clock {
            let timers = &self.timers;
            self.clocks[c].timers.retain(|&t| !timers[t].cancelled);
            self.clocks[c].timers.push(id);
        }
        self.push(id);
        id
    }

    fn push(&mut self, timer: TimerId) {
        let t = &self.timers[timer];
        let (time, generation) = match t.clock {
            Some(c) => {
                let clock = &self.clocks[c];
                if clock.paused_at.is_some() {
                    return;
                }
                (clock.offset + t.due, clock.generation)
            }
            None => (t.due, 0),
        };
        self.seq += 1;
        self.heap.push(Entry {
            time,
            seq: self.seq,
            timer,
            generation,
        });
    }

    fn cancel(&mut self, timer: Option<TimerId>) {
        if let Some(t) = timer {
            self.timers[t].cancelled = true;
        }
    }

    fn pause_clock(&mut self, clock: ClockId) {
        let c = &mut self.clocks[clock];
        if c.paused_at.is_none() {
            c.paused_at = Some(self.now);
            c.generation += 1;
        }
    }

    fn resume_clock(&mut self, clock: ClockId) {
        let Some(paused_at) = self.clocks[clock].paused_at else {
            return;
        };
        let c = &mut self.clocks[clock];
        c.offset += self.now - paused_at;
        c.paused_at = None;
        c.generation += 1;
        let mut live: Vec<TimerId> = c
            .timers
            .iter()
            .copied()
            .filter(|&t| !self.timers[t].cancelled)
            .collect();
        live.sort_by(|&a, &b| self.timers[a].due.total_cmp(&self.timers[b].due));
        for t in live {
            self.push(t);
        }
    }

    fn emit(&mut self, kind: EventKind, cue: Option<&str>, list: Option<&str>) {
        let at = (self.now * 1e9).round() / 1e9;
        self.events.push(Event {
            at,
            cue: cue.map(str::to_string),
            list: list.map(str::to_string),
            kind,
        });
    }

    fn perform(&mut self, act: Act) -> Result<()> {
        match act {
            Act::Action(run) => self.action(run)?,
            Act::End(run) => self.end(run),
            Act::Fire(p) => self.fire(p)?,
            Act::StopTargets(fade) => self.stop_targets(fade),
            Act::SettleFade(fade) => self.settle_fade(fade),
            Act::Stop(run) => self.stop_run(run),
            Act::StopEverything => self.stop_everything(),
        }
        Ok(())
    }

    // --- structure

    fn is_list(&self, id: &str) -> bool {
        self.show.cue_lists.iter().any(|l| l.id == id)
    }

    fn cue(&self, id: &str) -> Result<&Cue> {
        self.cues
            .get(id)
            .map(|c| c.as_ref())
            .ok_or_else(|| EngineError(format!("no cue {id:?}")))
    }

    fn active_run(&self, cue: &str) -> Option<RunId> {
        self.active
            .iter()
            .copied()
            .find(|&r| self.runs[r].cue == cue)
    }

    fn is_active(&self, run: RunId) -> bool {
        self.active.contains(&run)
    }

    /// Whether a cue's own continue applies where it is (§5).
    fn continues(&self, cue: &str) -> bool {
        match &self.places[cue].parent {
            None => true,
            Some(parent) => !matches!(
                &self.cues[parent].kind,
                CueKind::Group {
                    mode: GroupMode::Timeline | GroupMode::Playlist,
                    ..
                }
            ),
        }
    }

    fn next_in_sequence(&self, cue: &str) -> Option<String> {
        let place = &self.places[cue];
        place.siblings.get(place.index + 1).cloned()
    }

    /// Whether `cue` is inside `group`, at any depth.
    fn inside(&self, cue: &str, group: &str) -> bool {
        let mut parent = self.places.get(cue).and_then(|p| p.parent.clone());
        while let Some(p) = parent {
            if p == group {
                return true;
            }
            parent = self.places[&p].parent.clone();
        }
        false
    }

    fn by_order(&self, runs: &mut [RunId]) {
        runs.sort_by_key(|&r| self.places[&self.runs[r].cue].order);
    }

    /// Picked active runs not inside another picked active run, in show order.
    fn top_runs(&self, pick: impl Fn(&Engine, RunId) -> bool) -> Vec<RunId> {
        let picked: Vec<RunId> = self
            .active
            .iter()
            .copied()
            .filter(|&r| pick(self, r))
            .collect();
        let mut top: Vec<RunId> = picked
            .iter()
            .copied()
            .filter(|&r| {
                !picked
                    .iter()
                    .any(|&o| o != r && self.inside(&self.runs[r].cue, &self.runs[o].cue))
            })
            .collect();
        self.by_order(&mut top);
        top
    }

    fn runs_in(&self, group: &str) -> Vec<RunId> {
        let mut runs: Vec<RunId> = self
            .active
            .iter()
            .copied()
            .filter(|&r| self.inside(&self.runs[r].cue, group))
            .collect();
        self.by_order(&mut runs);
        runs
    }

    // --- playhead (§2.1)

    fn set_playhead_now(&mut self, list: &str, cue: Option<String>) {
        if let Some(slot) = self.playheads.iter_mut().find(|(l, _)| l == list) {
            slot.1 = cue.clone();
        }
        let at = (self.now * 1e9).round() / 1e9;
        self.events.push(Event {
            at,
            cue,
            list: Some(list.to_string()),
            kind: EventKind::Playhead,
        });
    }

    fn after_go(&self, cue: &str) -> Option<String> {
        if let CueKind::Group {
            mode: GroupMode::StartFirstAndEnter,
            cues,
        } = &self.cues[cue].kind
            && let Some(first) = cues.first()
        {
            return self.after_chain(&first.id);
        }
        self.after_chain(cue)
    }

    fn after_chain(&self, cue: &str) -> Option<String> {
        let place = &self.places[cue];
        let ids = &place.siblings;
        let mut i = place.index;
        while i + 1 < ids.len() && self.cues[&ids[i]].continue_mode != ContinueMode::None {
            i += 1;
        }
        if i + 1 < ids.len() {
            return Some(ids[i + 1].clone());
        }
        place.parent.as_ref().and_then(|p| self.after_chain(p))
    }

    // --- a cue's life (§3)

    fn start_in(&mut self, id: &str, scope: Option<RunId>) -> Result<()> {
        if self.is_list(id) {
            return self.go(id);
        }
        self.cue(id)?;
        let cue = Rc::clone(&self.cues[id]);
        if let Some(run) = self.active_run(id) {
            return self.retrigger(run, scope);
        }
        let clock = self.new_clock();
        self.runs.push(Run {
            cue: id.to_string(),
            def: Rc::clone(&cue),
            list: self.places[id].list.clone(),
            scope,
            clock,
            acting: false,
            stopping: false,
            timers: Vec::new(),
            pending: Vec::new(),
            params: Vec::new(),
            sound: None,
            faded: Vec::new(),
            fade_targets: Vec::new(),
            end_timer: None,
            ridden: Vec::new(),
        });
        let run = self.runs.len() - 1;
        self.active.push(run);
        self.emit(EventKind::Start, Some(id), None);
        let t = self.at(Some(clock), cue.pre_wait, Act::Action(run));
        self.runs[run].timers.push(t);
        if cue.continue_mode == ContinueMode::AutoContinue && self.continues(id) {
            self.add_continue(run, clock, cue.pre_wait + cue.post_wait, true);
        }
        self.fire_cue_triggers(id, true);
        Ok(())
    }

    fn action(&mut self, run: RunId) -> Result<()> {
        self.runs[run].acting = true;
        let id = self.runs[run].cue.clone();
        let cue = Rc::clone(&self.runs[run].def);
        self.emit(EventKind::Action, Some(&id), None);
        let armed = cue.armed;
        match &cue.kind {
            CueKind::Memo => self.end_after(run, 0.0),
            CueKind::Wait { duration } => self.end_after(run, *duration),
            CueKind::Start { target } | CueKind::Stop { target } | CueKind::Pause { target } => {
                if armed {
                    match &cue.kind {
                        CueKind::Start { .. } => self.start(target)?,
                        CueKind::Stop { .. } => self.stop(target)?,
                        _ => self.pause(target)?,
                    }
                }
                if self.is_active(run) {
                    self.end_after(run, 0.0);
                }
            }
            CueKind::Fade(fade) => {
                if armed {
                    self.start_fade(run, fade);
                }
                self.end_after(run, fade.duration);
            }
            CueKind::Group { .. } => {
                let started = if armed {
                    self.start_group(run, &cue)?
                } else {
                    false
                };
                if !started {
                    self.end_after(run, 0.0);
                }
            }
            CueKind::Audio(p) => self.start_sound(run, &cue, p),
            CueKind::Video {
                playback,
                visual,
                hold_last_frame,
            } => {
                self.start_sound(run, &cue, playback);
                self.add_picture(run, &cue, visual);
                if *hold_last_frame {
                    let t = self.runs[run].end_timer.take();
                    self.cancel(t);
                }
            }
            CueKind::Image {
                duration, visual, ..
            } => {
                self.add_picture(run, &cue, visual);
                self.end_after(run, duration.unwrap_or(INF))
            }
            CueKind::Light { duration, up, down } => {
                self.end_after(run, up.unwrap_or(*duration).max(down.unwrap_or(*duration)))
            }
            CueKind::Script { code } => {
                if armed {
                    self.run_script(&id, code, &cue.label());
                }
                // The script may have stopped or restarted its own cue.
                if self.is_active(run) {
                    self.end_after(run, 0.0);
                }
            }
        }
        Ok(())
    }

    /// Run a script cue's script (§4.4). An error ends the script, not the show.
    #[cfg(feature = "scripts")]
    fn run_script(&mut self, id: &str, code: &str, label: &str) {
        let result = crate::script::run(
            code,
            label,
            &mut ScriptHost {
                engine: self,
                cue: id.to_string(),
            },
        );
        if let Err(message) = result {
            self.emit(EventKind::Error(message), Some(id), None);
        }
    }

    #[cfg(not(feature = "scripts"))]
    fn run_script(&mut self, id: &str, _code: &str, label: &str) {
        let message = format!("{label}: this build can't run scripts");
        self.emit(EventKind::Error(message), Some(id), None);
    }

    fn end_after(&mut self, run: RunId, duration: f64) {
        if duration == 0.0 {
            self.end(run);
        } else if duration < INF {
            let clock = self.runs[run].clock;
            let local = self.local(clock, self.now);
            let t = self.at(Some(clock), local + duration, Act::End(run));
            self.runs[run].timers.push(t);
        }
    }

    /// A run's natural end.
    fn end(&mut self, run: RunId) {
        if !self.is_active(run) {
            return;
        }
        self.finish(run);
        let id = self.runs[run].cue.clone();
        self.emit(EventKind::End, Some(&id), None);
        self.fire_cue_triggers(&id, false);
        let cue = &self.runs[run].def;
        let (mode, post_wait) = (cue.continue_mode, cue.post_wait);
        if mode == ContinueMode::AutoFollow && self.continues(&id) {
            let clock = self.new_clock();
            self.add_continue(run, clock, post_wait, false);
        }
        let scope = self.runs[run].scope;
        if let Some(scope) = scope {
            let group = self.runs[scope].cue.clone();
            let playlist = matches!(
                self.cues[&group].kind,
                CueKind::Group {
                    mode: GroupMode::Playlist,
                    ..
                }
            );
            if playlist
                && self.places[&id].parent.as_deref() == Some(group.as_str())
                && let Some(next) = self.next_in_sequence(&id)
            {
                let clock = self.new_clock();
                self.schedule_start(&next, PendingKind::Playlist, Some(scope), clock, 0.0);
            }
        }
        self.check_group(scope);
    }

    /// Take a run out: cancel its timers and settle anything it was fading.
    fn finish(&mut self, run: RunId) {
        self.active.retain(|&r| r != run);
        for t in self.runs[run].timers.clone() {
            self.timers[t].cancelled = true;
        }
        let t = self.runs[run].end_timer;
        self.cancel(t);
        for (target, key) in self.runs[run].faded.clone() {
            if self
                .param(target, &key)
                .and_then(|p| p.ramp)
                .is_some_and(|r| r.fade == Some(run))
            {
                if key == "rate" {
                    self.rebase(target);
                }
                let value = self.param_value(target, &key);
                self.set_param(target, &key, Param { value, ramp: None });
                if key == "rate" {
                    self.rebase(target);
                }
            }
        }
        let live = self.live.clone();
        self.runs[run].pending.retain(|p| live.contains(p));
    }

    fn stop_run(&mut self, run: RunId) {
        if !self.is_active(run) || self.runs[run].stopping {
            return;
        }
        self.runs[run].stopping = true;
        let id = self.runs[run].cue.clone();
        if matches!(self.cues[&id].kind, CueKind::Group { .. }) {
            let drop: Vec<PendingId> = self
                .live
                .iter()
                .copied()
                .filter(|&p| {
                    self.pendings[p].kind != PendingKind::Trigger
                        && self.inside(&self.pendings[p].cue, &id)
                })
                .collect();
            for p in drop {
                self.drop_pending(p);
            }
            for inner in self.runs_in(&id) {
                self.stop_run(inner);
            }
        }
        for p in self.runs[run].pending.clone() {
            self.drop_pending(p);
        }
        self.finish(run);
        self.emit(EventKind::Stopped, Some(&id), None);
        let scope = self.runs[run].scope;
        self.check_group(scope);
    }

    fn stop_everything(&mut self) {
        self.panic = None;
        for p in self.live.clone() {
            self.drop_pending(p);
        }
        for run in self.top_runs(|_, _| true) {
            self.stop_run(run);
        }
    }

    /// Start a cue that's already active (§3.2).
    fn retrigger(&mut self, run: RunId, scope: Option<RunId>) -> Result<()> {
        let clock = self.runs[run].clock;
        if self.paused(clock) {
            self.resume_run(run);
            return Ok(());
        }
        let id = self.runs[run].cue.clone();
        match self.cues[&id].retrigger.unwrap_or(Retrigger::None) {
            Retrigger::None => {}
            Retrigger::Restart => {
                self.stop_run(run);
                self.start_in(&id, scope)?;
            }
            Retrigger::Stop => self.stop_run(run),
            Retrigger::Pause => self.pause_run(run),
            Retrigger::FadeAndStop => {
                let local0 = self.local(clock, self.now);
                if !self.runs[run].params.is_empty() {
                    let progress = Progress::Run {
                        clock,
                        local0,
                        length: RETRIGGER_FADE,
                    };
                    self.ramp(
                        run,
                        "retrigger",
                        f64::NEG_INFINITY,
                        FadeCurve::Linear,
                        progress,
                        None,
                        false,
                    );
                }
                let t = self.at(Some(clock), local0 + RETRIGGER_FADE, Act::Stop(run));
                self.runs[run].timers.push(t);
            }
            Retrigger::Devamp => {
                if self.runs[run].acting && self.runs[run].sound.is_some() {
                    let position = self.position(run, self.now);
                    let sound = self.runs[run].sound.as_mut().expect("checked");
                    sound.needed =
                        ((position / sound.pass_length + 1e-9).floor() + 1.0) * sound.pass_length;
                    self.rebase(run);
                }
            }
        }
        Ok(())
    }

    // --- pause (§6)

    fn pause_or_resume(&mut self, id: &str, pause: bool) -> Result<()> {
        let (runs, pendings): (Vec<RunId>, Vec<PendingId>) = if self.is_list(id) {
            (
                self.active
                    .iter()
                    .copied()
                    .filter(|&r| self.runs[r].list == id)
                    .collect(),
                self.live
                    .iter()
                    .copied()
                    .filter(|&p| {
                        self.pendings[p].list == id && self.pendings[p].kind != PendingKind::Trigger
                    })
                    .collect(),
            )
        } else {
            let is_group = matches!(self.cue(id)?.kind, CueKind::Group { .. });
            let mut runs: Vec<RunId> = self.active_run(id).into_iter().collect();
            let mut pendings = Vec::new();
            if is_group {
                runs.extend(self.runs_in(id));
                pendings = self
                    .live
                    .iter()
                    .copied()
                    .filter(|&p| {
                        self.pendings[p].kind != PendingKind::Trigger
                            && self.inside(&self.pendings[p].cue, id)
                    })
                    .collect();
            }
            (runs, pendings)
        };
        for p in pendings {
            let clock = self.pendings[p].clock;
            if pause {
                self.pause_clock(clock)
            } else {
                self.resume_clock(clock)
            }
        }
        for r in runs {
            if pause {
                self.pause_run(r)
            } else {
                self.resume_run(r)
            }
        }
        Ok(())
    }

    fn pause_run(&mut self, run: RunId) {
        let clock = self.runs[run].clock;
        if self.paused(clock) {
            return;
        }
        self.rebase_all();
        self.pause_clock(clock);
        let id = self.runs[run].cue.clone();
        self.emit(EventKind::Paused, Some(&id), None);
        self.rebase_all();
    }

    fn resume_run(&mut self, run: RunId) {
        let clock = self.runs[run].clock;
        if !self.paused(clock) {
            return;
        }
        self.rebase_all();
        self.resume_clock(clock);
        let id = self.runs[run].cue.clone();
        self.emit(EventKind::Resumed, Some(&id), None);
        self.rebase_all();
    }

    // --- continues and triggers

    fn add_continue(&mut self, run: RunId, clock: ClockId, due: f64, owned: bool) {
        let id = self.runs[run].cue.clone();
        let Some(next) = self.next_in_sequence(&id) else {
            return;
        };
        let scope = self.runs[run].scope;
        let pending = self.schedule_start(&next, PendingKind::Continue, scope, clock, due);
        if owned {
            self.runs[run].pending.push(pending);
        }
    }

    fn schedule_start(
        &mut self,
        cue: &str,
        kind: PendingKind,
        scope: Option<RunId>,
        clock: ClockId,
        due: f64,
    ) -> PendingId {
        self.pendings.push(Pending {
            cue: cue.to_string(),
            kind,
            scope,
            list: self.places[cue].list.clone(),
            clock,
            timer: None,
        });
        let id = self.pendings.len() - 1;
        self.live.push(id);
        let t = self.at(Some(clock), due, Act::Fire(id));
        self.pendings[id].timer = Some(t);
        id
    }

    fn fire(&mut self, pending: PendingId) -> Result<()> {
        if !self.live.contains(&pending) {
            return Ok(());
        }
        self.live.retain(|&p| p != pending);
        let (cue, scope) = (
            self.pendings[pending].cue.clone(),
            self.pendings[pending].scope,
        );
        self.start_in(&cue, scope)?;
        self.check_group(scope);
        Ok(())
    }

    fn drop_pending(&mut self, pending: PendingId) {
        if self.live.contains(&pending) {
            self.live.retain(|&p| p != pending);
            let t = self.pendings[pending].timer;
            self.cancel(t);
        }
    }

    fn fire_cue_triggers(&mut self, cue: &str, on_start: bool) {
        for (target, offset) in self
            .cue_triggers
            .get(&(cue.to_string(), on_start))
            .cloned()
            .unwrap_or_default()
        {
            let clock = self.new_clock();
            self.schedule_start(&target, PendingKind::Trigger, None, clock, offset);
        }
    }

    // --- groups (§5)

    fn start_group(&mut self, run: RunId, cue: &Cue) -> Result<bool> {
        let CueKind::Group { mode, cues } = &cue.kind else {
            return Ok(false);
        };
        if cues.is_empty() {
            return Ok(false);
        }
        match mode {
            GroupMode::Timeline => {
                for child in cues {
                    self.start_in(&child.id, Some(run))?;
                }
            }
            GroupMode::StartRandom => {
                let mut bag = self
                    .bags
                    .remove(&cue.id)
                    .filter(|b| !b.is_empty())
                    .unwrap_or_else(|| cues.iter().map(|c| c.id.clone()).collect());
                let choice = bag.remove(self.random(bag.len()));
                self.bags.insert(cue.id.clone(), bag);
                self.start_in(&choice, Some(run))?;
            }
            _ => self.start_in(&cues[0].id, Some(run))?,
        }
        self.check_group(Some(run));
        Ok(true)
    }

    fn random(&mut self, n: usize) -> usize {
        // xorshift64*
        self.rng ^= self.rng >> 12;
        self.rng ^= self.rng << 25;
        self.rng ^= self.rng >> 27;
        (self.rng.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 33) as usize % n.max(1)
    }

    /// End a group run once nothing it started is active or due (§5).
    fn check_group(&mut self, group: Option<RunId>) {
        let Some(group) = group else { return };
        let g = &self.runs[group];
        if g.stopping || !g.acting || !self.is_active(group) {
            return;
        }
        if self
            .active
            .iter()
            .any(|&r| self.runs[r].scope == Some(group))
        {
            return;
        }
        if self.live.iter().any(|&p| {
            self.pendings[p].scope == Some(group) && self.pendings[p].kind != PendingKind::Trigger
        }) {
            return;
        }
        self.end(group);
    }

    // --- sound (§4.1, §4.2)

    fn param(&self, run: RunId, key: &str) -> Option<Param> {
        self.runs[run]
            .params
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, p)| *p)
    }

    fn set_param(&mut self, run: RunId, key: &str, param: Param) {
        let params = &mut self.runs[run].params;
        match params.iter_mut().find(|(k, _)| k == key) {
            Some((_, p)) => *p = param,
            None => params.push((key.to_string(), param)),
        }
    }

    fn progress(&self, progress: Progress, now: f64) -> f64 {
        match progress {
            Progress::Fade {
                clock,
                local0,
                duration,
            } => {
                if duration == 0.0 {
                    1.0
                } else {
                    (self.local(clock, now) - local0) / duration
                }
            }
            Progress::Show { start, length } => (now - start) / length,
            Progress::Run {
                clock,
                local0,
                length,
            } => (self.local(clock, now) - local0) / length,
        }
    }

    fn ramp_value(&self, ramp: &Ramp, now: f64) -> f64 {
        let p = self.progress(ramp.progress, now);
        if p >= 1.0 {
            return ramp.end;
        }
        let s = shape(ramp.curve, p);
        if ramp.db {
            let (a, b) = (floor_db(ramp.start), floor_db(ramp.end));
            a + (b - a) * s
        } else {
            ramp.start + (ramp.end - ramp.start) * s
        }
    }

    fn param_at(&self, param: &Param, now: f64) -> f64 {
        param
            .ramp
            .as_ref()
            .map_or(param.value, |r| self.ramp_value(r, now))
    }

    fn param_value(&self, run: RunId, key: &str) -> f64 {
        self.param(run, key)
            .map_or(0.0, |p| self.param_at(&p, self.now))
    }

    fn start_sound(&mut self, run: RunId, cue: &Cue, p: &Playback) {
        let info = self.media[&cue.id];
        let channels = p.file_channels.unwrap_or(info.channels);
        let end = p.end.map_or(info.length, |e| e.min(info.length));
        let pass_length = (end - p.start).max(1e-9);
        let needed = if p.looped {
            INF
        } else {
            pass_length * f64::from(p.play_count)
        };
        self.runs[run].sound = Some(Sound {
            pass_length,
            needed,
            position: 0.0,
            since: self.now,
        });
        let fixed = |value| Param { value, ramp: None };
        let mut params = vec![
            (
                "level".to_string(),
                fixed(if cue.armed {
                    p.level
                } else {
                    f64::NEG_INFINITY
                }),
            ),
            ("rate".to_string(), fixed(p.rate)),
        ];
        let outputs = &self.show.audio.outputs;
        let sends: Vec<(String, Send)> = if !p.outputs.is_empty() {
            p.outputs.clone()
        } else {
            outputs
                .first()
                .map(|o| (o.id.clone(), Send::default()))
                .into_iter()
                .collect()
        };
        for (out_id, send) in sends {
            let Some(output) = outputs.iter().find(|o| o.id == out_id) else {
                continue;
            };
            params.push((
                format!("outputs.{out_id}.level"),
                fixed(send.level.unwrap_or(0.0)),
            ));
            let matrix = send
                .matrix
                .clone()
                .unwrap_or_else(|| default_matrix(channels, &output.channels));
            for (channel, sources) in matrix {
                for (file_channel, db) in sources {
                    params.push((
                        format!("outputs.{out_id}.matrix.{channel}.{file_channel}"),
                        fixed(db),
                    ));
                }
            }
        }
        if outputs.is_empty() {
            params.push(("outputs.default.level".to_string(), fixed(0.0)));
            for i in 1..=channels {
                params.push((format!("outputs.default.matrix.{i}.{i}"), fixed(0.0)));
            }
        }
        self.runs[run].params = params;
        self.rebase(run);
    }

    /// The rate ramp moved by a fade cue, and how fast its progress moves now.
    fn rate_slope(&self, run: RunId) -> (Option<Ramp>, f64) {
        let Some(ramp) = self.param(run, "rate").and_then(|p| p.ramp) else {
            return (None, 0.0);
        };
        let Some(fade) = ramp.fade else {
            return (None, 0.0);
        };
        let duration = match &self.runs[fade].def.kind {
            CueKind::Fade(f) => f.duration,
            _ => 0.0,
        };
        if self.paused(self.runs[fade].clock) || duration == 0.0 {
            return (Some(ramp), 0.0);
        }
        (Some(ramp), 1.0 / duration)
    }

    /// File seconds played (across passes) at `now`.
    fn position(&self, run: RunId, now: f64) -> f64 {
        let r = &self.runs[run];
        let sound = r.sound.as_ref().expect("a sound");
        if self.paused(r.clock) || now <= sound.since {
            return sound.position;
        }
        let dt = now - sound.since;
        let (ramp, slope) = self.rate_slope(run);
        let rate = self.param(run, "rate").expect("rate");
        let Some(ramp) = ramp.filter(|_| slope != 0.0) else {
            return sound.position + self.param_at(&rate, sound.since) * dt;
        };
        let p0 = self.progress(ramp.progress, sound.since);
        if p0 >= 1.0 {
            return sound.position + ramp.end * dt;
        }
        let p1 = (p0 + slope * dt).min(1.0);
        let inside = (p1 - p0) / slope;
        let span = ramp.end - ramp.start;
        let moving = ramp.start * inside
            + span * (shape_integral(ramp.curve, p1) - shape_integral(ramp.curve, p0)) / slope;
        sound.position + moving + ramp.end * (dt - inside)
    }

    /// Note where a sound is, and (re)schedule its end.
    fn rebase(&mut self, run: RunId) {
        if self.runs[run].sound.is_none() {
            return;
        }
        let position = self.position(run, self.now);
        let now = self.now;
        {
            let sound = self.runs[run].sound.as_mut().expect("checked");
            sound.position = position;
            sound.since = now;
        }
        let t = self.runs[run].end_timer.take();
        self.cancel(t);
        let hold = matches!(
            self.runs[run].def.kind,
            CueKind::Video {
                hold_last_frame: true,
                ..
            }
        );
        let needed = self.runs[run].sound.as_ref().expect("checked").needed;
        if self.paused(self.runs[run].clock) || needed == INF || hold {
            return;
        }
        let left = needed - position;
        if left <= 1e-12 {
            self.runs[run].end_timer = Some(self.at(None, now, Act::End(run)));
            return;
        }
        let (ramp, slope) = self.rate_slope(run);
        let cap = match ramp {
            Some(r) if slope != 0.0 => (1.0 - self.progress(r.progress, now)) / slope,
            _ => 0.0,
        };
        let dt = if cap <= 0.0 {
            left / self.param_value(run, "rate")
        } else {
            let ramp = ramp.expect("cap > 0 means a ramp");
            let at_cap = self.position(run, now + cap) - position;
            if at_cap >= left {
                let (mut lo, mut hi) = (0.0, cap);
                for _ in 0..200 {
                    let mid = (lo + hi) / 2.0;
                    if self.position(run, now + mid) - position >= left {
                        hi = mid
                    } else {
                        lo = mid
                    }
                }
                hi
            } else {
                cap + (left - at_cap) / ramp.end
            }
        };
        self.runs[run].end_timer = Some(self.at(None, now + dt, Act::End(run)));
    }

    fn rebase_all(&mut self) {
        for run in self.active.clone() {
            if self.runs[run].sound.is_some() && self.runs[run].acting {
                self.rebase(run);
            }
        }
    }

    /// Action time left if it played on without pauses (INF if it never ends).
    fn remaining(&self, run: RunId) -> f64 {
        let r = &self.runs[run];
        match r.end_timer.filter(|&t| !self.timers[t].cancelled) {
            Some(t) => self.timers[t].due - self.now,
            None => {
                let sound = r.sound.as_ref().expect("a sound");
                if sound.needed == INF {
                    INF
                } else {
                    (sound.needed - sound.position) / self.param_value(run, "rate")
                }
            }
        }
    }

    /// fade_in / fade_out, in dB (§4.1).
    fn envelope(&self, run: RunId) -> f64 {
        let cue = &self.runs[run].def;
        let Some(p) = cue.playback() else { return 0.0 };
        let played = self.local(self.runs[run].clock, self.now) - cue.pre_wait;
        let mut db = 0.0;
        if p.media.fade_in > 0.0 && played < p.media.fade_in {
            db += FLOOR_DB * (1.0 - shape(FadeCurve::SCurve, played / p.media.fade_in));
        }
        if p.media.fade_out > 0.0 && !p.looped {
            let left = self.remaining(run);
            if left < p.media.fade_out {
                db += FLOOR_DB * (1.0 - shape(FadeCurve::SCurve, left / p.media.fade_out));
            }
        }
        if db <= FLOOR_DB {
            f64::NEG_INFINITY
        } else {
            db
        }
    }

    /// A picture's values, from its visual fields (a disarmed one isn't seen).
    fn add_picture(&mut self, run: RunId, cue: &Cue, visual: &Visual) {
        let opacity = if cue.armed { visual.opacity } else { 0.0 };
        let values = [
            opacity,
            visual.position.0,
            visual.position.1,
            visual.scale.0,
            visual.scale.1,
            visual.rotation,
        ];
        for (key, value) in PICTURE_KEYS.iter().zip(values) {
            self.set_param(run, key, Param { value, ramp: None });
        }
    }

    /// fade_in / fade_out for a picture: a factor on its opacity, 0-1. It
    /// comes up from nothing over the first `fade_in` seconds of the action
    /// and goes down to nothing over the last `fade_out` (as the sound does, §4.1).
    fn picture_envelope(&self, run: RunId) -> f64 {
        let cue = &self.runs[run].def;
        let (media, looped, duration) = match &cue.kind {
            CueKind::Video { playback, .. } => (&playback.media, playback.looped, None),
            CueKind::Image {
                media, duration, ..
            } => (media, false, *duration),
            _ => return 1.0,
        };
        let played = self.local(self.runs[run].clock, self.now) - cue.pre_wait;
        let mut k = 1.0;
        if media.fade_in > 0.0 && played < media.fade_in {
            k *= shape(FadeCurve::SCurve, played / media.fade_in);
        }
        if media.fade_out > 0.0 && !looped {
            let left = if self.runs[run].sound.is_some() {
                self.remaining(run)
            } else {
                duration.map_or(INF, |d| d - played)
            };
            if left < media.fade_out {
                k *= shape(FadeCurve::SCurve, left / media.fade_out);
            }
        }
        k
    }

    #[allow(clippy::too_many_arguments)]
    fn ramp(
        &mut self,
        run: RunId,
        key: &str,
        end: f64,
        curve: FadeCurve,
        progress: Progress,
        fade: Option<RunId>,
        relative: bool,
    ) {
        if self.param(run, key).is_none() {
            let out = key.split('.').nth(1).unwrap_or("");
            if key == "panic" || key == "retrigger" {
                self.set_param(
                    run,
                    key,
                    Param {
                        value: 0.0,
                        ramp: None,
                    },
                );
            } else if key.contains(".matrix.")
                && self.param(run, &format!("outputs.{out}.level")).is_some()
            {
                self.set_param(
                    run,
                    key,
                    Param {
                        value: f64::NEG_INFINITY,
                        ramp: None,
                    },
                ); // a new crosspoint
            } else {
                return; // an output the cue doesn't send to
            }
        }
        if key == "rate" {
            self.rebase(run);
        }
        let start = self.param_value(run, key);
        // Rates and scales multiply; levels (dB), opacity, position and rotation add.
        let multiplies = key == "rate" || key.starts_with("scale.");
        let end = match (relative, multiplies) {
            (false, _) => end,
            (true, true) => start * end,
            (true, false) => start + end,
        };
        let end = if key == "opacity" {
            end.clamp(0.0, 100.0)
        } else {
            end
        };
        self.set_param(
            run,
            key,
            Param {
                value: start,
                ramp: Some(Ramp {
                    start,
                    end,
                    curve,
                    progress,
                    db: is_level(key),
                    fade,
                }),
            },
        );
        if let Some(fade) = fade {
            self.runs[fade].faded.push((run, key.to_string()));
        }
        self.runs[run].ridden.retain(|k| k != key); // the fade takes it over
        if key == "rate" {
            self.rebase(run);
        }
    }

    fn start_fade(&mut self, fade: RunId, cue: &Fade) {
        let targets = self.fade_targets(&cue.target);
        let clock = self.runs[fade].clock;
        let local0 = self.local(clock, self.now);
        let progress = Progress::Fade {
            clock,
            local0,
            duration: cue.duration,
        };
        let mut changes: Vec<(String, f64)> = Vec::new();
        if let Some(level) = cue.level {
            changes.push(("level".into(), level));
        }
        if let Some(rate) = cue.rate {
            changes.push(("rate".into(), rate));
        }
        if let Some(opacity) = cue.opacity {
            changes.push(("opacity".into(), opacity));
        }
        if let Some((x, y)) = cue.position {
            changes.push(("position.x".into(), x));
            changes.push(("position.y".into(), y));
        }
        if let Some((x, y)) = cue.scale {
            changes.push(("scale.x".into(), x));
            changes.push(("scale.y".into(), y));
        }
        if let Some(rotation) = cue.rotation {
            changes.push(("rotation".into(), rotation));
        }
        for (out, send) in &cue.outputs {
            if let Some(level) = send.level {
                changes.push((format!("outputs.{out}.level"), level));
            }
            for (channel, sources) in send.matrix.iter().flatten() {
                for (file_channel, db) in sources {
                    changes.push((
                        format!("outputs.{out}.matrix.{channel}.{file_channel}"),
                        *db,
                    ));
                }
            }
        }
        for &target in &targets {
            for (key, value) in &changes {
                self.ramp(
                    target,
                    key,
                    *value,
                    cue.curve,
                    progress,
                    Some(fade),
                    cue.relative,
                );
            }
        }
        self.runs[fade].fade_targets = targets;
        if cue.duration == 0.0 {
            self.settle_fade(fade);
            if cue.stop_target_when_done {
                self.stop_targets(fade);
            }
            return;
        }
        if cue.stop_target_when_done {
            let t = self.at(Some(clock), local0 + cue.duration, Act::StopTargets(fade));
            self.runs[fade].timers.push(t);
        }
        let t = self.at(Some(clock), local0 + cue.duration, Act::SettleFade(fade));
        self.runs[fade].timers.push(t);
    }

    fn stop_targets(&mut self, fade: RunId) {
        for target in self.runs[fade].fade_targets.clone() {
            self.stop_run(target);
        }
    }

    fn settle_fade(&mut self, fade: RunId) {
        for (target, key) in self.runs[fade].faded.clone() {
            let Some(param) = self.param(target, &key) else {
                continue;
            };
            let Some(ramp) = param.ramp.filter(|r| r.fade == Some(fade)) else {
                continue;
            };
            if key == "rate" {
                self.rebase(target);
            }
            self.set_param(
                target,
                &key,
                Param {
                    value: ramp.end,
                    ramp: None,
                },
            );
            if key == "rate" {
                self.rebase(target);
            }
        }
    }

    fn fade_targets(&self, target: &str) -> Vec<RunId> {
        let runs: Vec<RunId> = if self.is_list(target) {
            self.active
                .iter()
                .copied()
                .filter(|&r| self.runs[r].list == target)
                .collect()
        } else {
            let mut runs: Vec<RunId> = self.active_run(target).into_iter().collect();
            if matches!(
                self.cues.get(target).map(|c| &c.kind),
                Some(CueKind::Group { .. })
            ) {
                runs.extend(self.runs_in(target));
            }
            runs
        };
        // Cues with something to fade: a sound, a picture or both.
        runs.into_iter()
            .filter(|&r| !self.runs[r].params.is_empty())
            .collect()
    }
}

// --- Script cues (§4.4) -------------------------------------------------------------

#[cfg(feature = "scripts")]
fn check_script(code: &str, label: &str) -> Result<()> {
    crate::script::check(code, label)
        .map_err(|e| EngineError(format!("{label}: the script doesn't compile: {e}")))
}

#[cfg(not(feature = "scripts"))]
fn check_script(_code: &str, label: &str) -> Result<()> {
    Err(EngineError(format!(
        "{label}: this build can't run scripts"
    )))
}

/// The `show` table of a script cue's run: the engine, acting at the
/// current time, as start, stop and pause cues do.
#[cfg(feature = "scripts")]
struct ScriptHost<'a> {
    engine: &'a mut Engine,
    cue: String,
}

#[cfg(feature = "scripts")]
impl ScriptHost<'_> {
    fn list(&self, id: &str) -> std::result::Result<(), String> {
        if self.engine.is_list(id) {
            Ok(())
        } else {
            Err(format!("no cue list {id:?}"))
        }
    }

    fn target(&self, id: &str) -> std::result::Result<(), String> {
        if self.engine.is_list(id) || self.engine.cues.contains_key(id) {
            Ok(())
        } else {
            Err(format!("no cue or cue list {id:?}"))
        }
    }
}

#[cfg(feature = "scripts")]
impl crate::script::Host for ScriptHost<'_> {
    fn go(&mut self, list: &str) -> std::result::Result<(), String> {
        self.list(list)?;
        self.engine.go(list).map_err(|e| e.0)
    }

    fn start(&mut self, id: &str) -> std::result::Result<(), String> {
        self.target(id)?;
        self.engine.start(id).map_err(|e| e.0)
    }

    fn stop(&mut self, id: &str) -> std::result::Result<(), String> {
        self.target(id)?;
        self.engine.stop(id).map_err(|e| e.0)
    }

    fn pause(&mut self, id: &str) -> std::result::Result<(), String> {
        self.target(id)?;
        self.engine.pause(id).map_err(|e| e.0)
    }

    fn resume(&mut self, id: &str) -> std::result::Result<(), String> {
        self.target(id)?;
        self.engine.resume(id).map_err(|e| e.0)
    }

    fn standby(&mut self, list: &str, cue: Option<&str>) -> std::result::Result<(), String> {
        self.list(list)?;
        if let Some(cue) = cue
            && self.engine.places.get(cue).map(|p| p.list.as_str()) != Some(list)
        {
            return Err(format!("no cue {cue:?} in cue list {list:?}"));
        }
        self.engine.set_playhead(list, cue).map_err(|e| e.0)
    }

    fn state(&mut self, id: &str) -> std::result::Result<&'static str, String> {
        if !self.engine.cues.contains_key(id) {
            return Err(format!("no cue {id:?}"));
        }
        Ok(match self.engine.active_run(id) {
            None => "idle",
            Some(run) if self.engine.paused(self.engine.runs[run].clock) => "paused",
            Some(run) if self.engine.runs[run].acting => "running",
            Some(_) => "waiting",
        })
    }

    fn cues(&mut self, id: &str) -> std::result::Result<Vec<String>, String> {
        let cues = if let Some(list) = self.engine.show.cue_lists.iter().find(|l| l.id == id) {
            &list.cues
        } else {
            match self.engine.cues.get(id).map(|c| &c.kind) {
                Some(CueKind::Group { cues, .. }) => cues,
                _ => return Err(format!("no group or cue list {id:?}")),
            }
        };
        Ok(cues.iter().map(|c| c.id.clone()).collect())
    }

    fn log(&mut self, text: &str) {
        let cue = self.cue.clone();
        self.engine
            .emit(EventKind::Log(text.to_string()), Some(&cue), None);
    }

    fn random(&mut self) -> f64 {
        // 53 random bits, as a fraction.
        let n = 1usize << 31;
        let hi = self.engine.random(n) as f64;
        let lo = self.engine.random(n) as f64;
        (hi * n as f64 + lo) / (n as f64 * n as f64)
    }
}
