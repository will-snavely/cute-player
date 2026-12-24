//! Running a show with outputs: the engine decides what happens when; outputs
//! make it heard or seen.
//!
//! An output ([`CueOutput`]) claims the cues it can play (audio, video, a
//! script...). The [`Runner`] hands it every event for those cues as the engine
//! makes them, then lets it refresh what it's playing. An output that learns a
//! cue is over (a video's last frame, a script exiting) says so with
//! [`Cx::end`], and the engine ends the cue as if it had played out.
//!
//! The runner keeps no clock: whoever drives it says how far to advance
//! (an audio device's sample count, a test's script).

use crate::engine::{Engine, EngineError, Event};
use crate::show::{Cue, CueKind};
use std::collections::HashMap;

/// Plays some kinds of cue.
pub trait CueOutput {
    /// A short name, for messages: "audio".
    fn name(&self) -> &str;

    /// Whether this output plays `cue`, or part of it: it gets the cue's events.
    fn handles(&self, cue: &Cue) -> bool;

    /// Whether it plays all of `cue` (audio plays a video's sound, not its
    /// picture). Cues no output covers are reported by [`Runner::unplayed`].
    fn covers(&self, cue: &Cue) -> bool {
        self.handles(cue)
    }

    /// Something happened to one of its cues (start, action, end, stopped,
    /// paused, resumed). `event.at` is when, in show time: it may be a little
    /// before the engine's `now`.
    fn event(&mut self, cx: &mut Cx, cue: &Cue, event: &Event);

    /// After each batch of events: bring what's playing up to date (levels,
    /// rates). `cx.engine.now` is the time it's for.
    fn sync(&mut self, _cx: &mut Cx) {}
}

/// What an output sees and can ask for while it handles events.
pub struct Cx<'a> {
    pub engine: &'a Engine,
    ended: &'a mut Vec<String>,
    notes: &'a mut Vec<String>,
}

impl Cx<'_> {
    /// `cue` has played out. The engine ends it once this batch is handed out,
    /// at its current time: drive the runner in small steps (as the audio
    /// clock does, every few milliseconds) and that's as good as exact.
    pub fn end(&mut self, cue: &str) {
        self.ended.push(cue.to_string());
    }

    /// Something the operator should know: shown, never fatal.
    pub fn note(&mut self, message: impl Into<String>) {
        self.notes.push(message.into());
    }
}

pub struct Runner {
    pub engine: Engine,
    outputs: Vec<Box<dyn CueOutput>>,
    /// Every cue by id, and the outputs that play it.
    cues: HashMap<String, (Cue, Vec<usize>)>,
    /// Engine events already handed out.
    seen: usize,
    notes: Vec<String>,
}

/// Rounds of outputs ending cues that end others, before giving up on a batch.
const MAX_ROUNDS: usize = 64;

impl Runner {
    pub fn new(engine: Engine) -> Runner {
        let cues = engine
            .show
            .walk()
            .into_iter()
            .map(|c| (c.id.clone(), (c.clone(), Vec::new())))
            .collect();
        Runner {
            engine,
            outputs: Vec::new(),
            cues,
            seen: 0,
            notes: Vec::new(),
        }
    }

    /// Add an output. A cue can have several (e.g. a video's picture and its sound).
    pub fn add(&mut self, output: Box<dyn CueOutput>) {
        let index = self.outputs.len();
        for (cue, outputs) in self.cues.values_mut() {
            if output.handles(cue) {
                outputs.push(index);
            }
        }
        self.outputs.push(output);
    }

    pub fn with(mut self, output: Box<dyn CueOutput>) -> Runner {
        self.add(output);
        self
    }

    /// Run everything due up to show time `t` (never going back) and hand out
    /// what happened. Returns the new events.
    pub fn advance(&mut self, t: f64) -> Result<Vec<Event>, EngineError> {
        self.engine.advance(t.max(self.engine.now))?;
        Ok(self.sync())
    }

    /// Hand new events to the outputs (after the engine was told to do
    /// something), and let them refresh. Returns the new events.
    pub fn sync(&mut self) -> Vec<Event> {
        let mut all = Vec::new();
        for _ in 0..MAX_ROUNDS {
            let events: Vec<Event> = self.engine.events[self.seen..].to_vec();
            self.seen = self.engine.events.len();
            let mut ended = Vec::new();
            let Runner {
                engine,
                outputs,
                cues,
                notes,
                ..
            } = self;
            let mut cx = Cx {
                engine: &*engine,
                ended: &mut ended,
                notes,
            };
            for event in &events {
                let Some((cue, which)) = event.cue.as_ref().and_then(|id| cues.get(id)) else {
                    continue;
                };
                for &i in which {
                    outputs[i].event(&mut cx, cue, event);
                }
            }
            for output in outputs.iter_mut() {
                output.sync(&mut cx);
            }
            all.extend(events);
            if ended.is_empty() {
                return all;
            }
            for cue in ended {
                if let Err(e) = self.engine.end_cue(&cue) {
                    self.notes.push(e.0);
                }
            }
            // What those ends set off right away (an auto-follow) is due now.
            let now = self.engine.now;
            if let Err(e) = self.engine.advance(now) {
                self.notes.push(e.0);
            }
        }
        self.notes
            .push("outputs kept ending cues: some ends were left for the next moment".into());
        all
    }

    /// Take in an edited show (see [`Engine::update_show`]): outputs get the
    /// new cues from their next events.
    pub fn update_show(&mut self, show: crate::Show) -> Result<(), EngineError> {
        self.engine.update_show(show)?;
        for cue in self.engine.show.walk() {
            if let Some((kept, _)) = self.cues.get_mut(&cue.id) {
                *kept = cue.clone();
            }
        }
        Ok(())
    }

    /// Notes from outputs since the last call.
    pub fn take_notes(&mut self) -> Vec<String> {
        std::mem::take(&mut self.notes)
    }

    /// Whether any cue is active or anything is due.
    pub fn busy(&self) -> bool {
        !self.engine.active().is_empty() || self.engine.next_due().is_some()
    }

    /// Cues that need an output and have none: they run on time but aren't heard or seen.
    pub fn unplayed(&self) -> Vec<String> {
        self.engine
            .show
            .walk()
            .into_iter()
            .filter(|cue| needs_output(cue))
            .filter(|cue| !self.outputs.iter().any(|o| o.covers(cue)))
            .map(|cue| {
                let partly: Vec<&str> = self
                    .outputs
                    .iter()
                    .filter(|o| o.handles(cue))
                    .map(|o| o.name())
                    .collect();
                let kind = cue.kind.type_name();
                if partly.is_empty() {
                    format!(
                        "{}: runs on time, but nothing plays {kind} cues yet",
                        cue.label()
                    )
                } else {
                    format!(
                        "{}: only partly played ({}); nothing plays all of a {kind} cue yet",
                        cue.label(),
                        partly.join(", ")
                    )
                }
            })
            .collect()
    }
}

/// Whether a cue does anything beyond timing and controlling other cues.
pub fn needs_output(cue: &Cue) -> bool {
    matches!(
        cue.kind,
        CueKind::Audio(_) | CueKind::Video { .. } | CueKind::Image { .. } | CueKind::Light { .. }
    )
}
