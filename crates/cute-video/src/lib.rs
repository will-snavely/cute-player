//! cute-video: pictures for cute-player.
//!
//! [`VideoOutput`] is a cute-engine `CueOutput` for video and image cues. It
//! doesn't draw: it says what each stage shows, and when, as [`Message`]s for
//! a renderer (the desktop app's display windows draw them with HTML video
//! and image elements). The engine stays in charge of timing: a video ends
//! when the engine says so, and the renderer follows its clock.
//!
//! Times in messages are show seconds *as heard*: the engine runs a little
//! ahead of the speakers (`lookahead`), and pictures keep with the sound.
//! Each [`Batch`] says what time it is as heard (`now`), which is how the
//! renderer keeps its clock.

use cute_engine::show::{Cue, CueKind, Show, Visual};
use cute_engine::{CueOutput, Cx, Engine, Event, EventKind, Look};
use serde::Serialize;
use std::collections::HashMap;

/// The stage used when a show has video cues but no stages.
pub const DEFAULT_STAGE: (u32, u32) = (1920, 1080);
/// Layer for cues that don't give one (the format's range is 0-1000).
pub const DEFAULT_LAYER: u32 = 500;
/// How often (show seconds) playing videos' positions are sent.
pub const SYNC_EVERY: f64 = 0.25;
/// How often (show seconds) a moving picture's look is sent; the renderer
/// draws the moments between. Under the engine's lookahead, so the next
/// one is there before it's needed.
pub const LOOK_EVERY: f64 = 0.02;

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct StageView {
    pub id: String,
    pub name: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct DisplayView {
    pub id: String,
    /// The monitor to show it on, as the computer names it; empty: a window.
    pub name: String,
    pub stage: String,
    /// The part of the stage shown: x, y, width, height.
    pub region: (u32, u32, u32, u32),
}

/// A video or image cue, and how it's placed (cute's visual fields).
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct PictureView {
    pub cue: String,
    pub label: String,
    pub video: bool,
    /// Where the renderer finds the file (a URL it can load).
    pub src: String,
    pub stage: String,
    pub layer: u32,
    /// 0-1.
    pub opacity: f64,
    pub fit: &'static str,
    pub x: f64,
    pub y: f64,
    pub scale_x: f64,
    pub scale_y: f64,
    /// Degrees clockwise.
    pub rotation: f64,
    /// Video: the file position it starts at, seconds.
    pub start: f64,
}

/// How a picture looks at a moment (fades move it).
#[derive(Serialize, Clone, Copy, Debug, PartialEq)]
pub struct LookView {
    /// 0-1.
    pub opacity: f64,
    pub x: f64,
    pub y: f64,
    pub scale_x: f64,
    pub scale_y: f64,
    /// Degrees clockwise.
    pub rotation: f64,
}

impl From<Look> for LookView {
    fn from(l: Look) -> LookView {
        LookView {
            opacity: l.opacity / 100.0,
            x: l.position.0,
            y: l.position.1,
            scale_x: l.scale.0,
            scale_y: l.scale.1,
            rotation: l.rotation,
        }
    }
}

impl LookView {
    fn of(p: &PictureView) -> LookView {
        LookView {
            opacity: p.opacity,
            x: p.x,
            y: p.y,
            scale_x: p.scale_x,
            scale_y: p.scale_y,
            rotation: p.rotation,
        }
    }
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct VideoPosition {
    pub cue: String,
    /// File seconds, as of the batch's `now`.
    pub position: f64,
    pub rate: f64,
}

/// What a renderer is told. `at` is show time as heard.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Message {
    /// The stages, the displays showing them, and every picture the show can show.
    Setup {
        stages: Vec<StageView>,
        displays: Vec<DisplayView>,
        pictures: Vec<PictureView>,
    },
    /// Show a picture from `at`, looking like `look`; a video plays from
    /// `position` at `rate`. Higher `order` is on top among cues on the same layer.
    Show {
        cue: String,
        at: f64,
        position: f64,
        rate: f64,
        order: u64,
        look: LookView,
    },
    /// How a picture looks at `at`: a keyframe while fades move it. Between
    /// two keyframes it moves straight from one to the next; after the
    /// last, it stays.
    Look {
        cue: String,
        at: f64,
        look: LookView,
    },
    Pause {
        cue: String,
        at: f64,
        position: f64,
    },
    Resume {
        cue: String,
        at: f64,
        position: f64,
        rate: f64,
    },
    /// Fade a picture out over `duration` seconds from `at` (a stop all's
    /// fade), on top of its look.
    FadeOut {
        cue: String,
        at: f64,
        duration: f64,
    },
    Hide {
        cue: String,
        at: f64,
    },
    /// Where playing videos should be by now.
    Sync {
        videos: Vec<VideoPosition>,
    },
}

/// Messages handed over together, and the show time (as heard) they were sent at.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Batch {
    pub now: f64,
    pub messages: Vec<Message>,
}

#[derive(Debug, Clone)]
struct Picture {
    video: bool,
    start: f64,
    /// One pass's length (video).
    pass: f64,
    /// Plays its pass once, so it rests on its last frame.
    once: bool,
    /// How it looks before fades move it.
    look: LookView,
}

#[derive(Debug, Clone)]
struct Shown {
    paused: bool,
    fading: bool,
    /// The last look sent, and for when.
    sent: (f64, LookView),
    /// The last look seen (each sync), and for when.
    seen: (f64, LookView),
    /// Changing since the last look sent: keyframes go out every `LOOK_EVERY`.
    moving: bool,
}

impl Shown {
    fn new(at: f64, look: LookView) -> Shown {
        Shown {
            paused: false,
            fading: false,
            sent: (at, look),
            seen: (at, look),
            moving: false,
        }
    }

    /// The keyframes to send for how it looks at `now`.
    fn track(&mut self, now: f64, look: LookView) -> Vec<(f64, LookView)> {
        // Exact comparisons: a still picture's values repeat exactly, and a
        // slow fade's tiny steps still count as moving.
        let mut keys = Vec::new();
        if look == self.sent.1 {
            self.moving = false;
        } else if !self.moving {
            // It held still until a moment ago: pin that, so the move
            // starts when it did.
            if self.seen.0 > self.sent.0 {
                keys.push(self.seen);
            }
            keys.push((now, look));
            self.moving = true;
        } else if look == self.seen.1 && self.seen.0 > self.sent.0 {
            // It stopped a moment ago: pin where, so the move ends when it did.
            keys.push(self.seen);
        } else if now - self.sent.0 >= LOOK_EVERY - 1e-9 {
            keys.push((now, look));
        }
        if let Some(&last) = keys.last() {
            self.sent = last;
        }
        self.seen = (now, look);
        keys
    }
}

/// Plays video and image cues by telling a renderer what to show.
pub struct VideoOutput {
    lookahead: f64,
    setup: Message,
    pictures: HashMap<String, Picture>,
    shown: HashMap<String, Shown>,
    order: u64,
    last_sync: f64,
    pending: Vec<Message>,
    sink: Box<dyn FnMut(Batch)>,
}

impl VideoOutput {
    /// `sources`: each picture's file, as a URL the renderer loads (cues
    /// without one aren't played). `lengths`: videos' lengths in seconds.
    /// `sink` gets each batch of messages, the first being the setup.
    pub fn new(
        show: &Show,
        sources: &HashMap<String, String>,
        lengths: &HashMap<String, f64>,
        lookahead: f64,
        sink: Box<dyn FnMut(Batch)>,
    ) -> VideoOutput {
        let setup = setup(show, sources);
        let Message::Setup {
            pictures: views, ..
        } = &setup
        else {
            unreachable!("setup() makes a setup message")
        };
        let mut pictures = HashMap::new();
        for view in views {
            let Some(cue) = show.find(&view.cue) else {
                continue;
            };
            let look = LookView::of(view);
            let picture = match &cue.kind {
                CueKind::Video { playback: p, .. } => {
                    let length = lengths.get(&cue.id).copied().unwrap_or(0.0);
                    let end = p.end.map_or(length, |e| e.min(length));
                    Picture {
                        video: true,
                        start: p.start,
                        pass: (end - p.start).max(0.0),
                        once: !p.looped && p.play_count <= 1,
                        look,
                    }
                }
                _ => Picture {
                    video: false,
                    start: 0.0,
                    pass: 0.0,
                    once: true,
                    look,
                },
            };
            pictures.insert(cue.id.clone(), picture);
        }
        let mut output = VideoOutput {
            lookahead,
            setup: setup.clone(),
            pictures,
            shown: HashMap::new(),
            order: 0,
            last_sync: f64::NEG_INFINITY,
            pending: Vec::new(),
            sink,
        };
        (output.sink)(Batch {
            now: 0.0,
            messages: vec![setup],
        });
        output.last_sync = 0.0;
        output
    }

    /// The setup message (stages, displays, pictures).
    pub fn setup(&self) -> &Message {
        &self.setup
    }

    /// Where a video is in its file at show time `t` (a moment ago: the engine
    /// is at `now`), and its rate.
    fn position(&self, engine: &Engine, cue: &str, t: f64) -> Option<(f64, f64)> {
        let picture = self.pictures.get(cue)?;
        if !picture.video {
            return Some((0.0, 1.0));
        }
        let values = engine.values(cue)?;
        let behind = if engine.is_paused(cue) {
            0.0
        } else {
            values.rate * (engine.now - t).max(0.0)
        };
        let played = (values.position - behind).max(0.0);
        let into = if picture.pass <= 0.0 {
            0.0
        } else if picture.once {
            played.min(picture.pass)
        } else {
            played % picture.pass
        };
        Some((picture.start + into, values.rate))
    }

    fn flush(&mut self, now: f64) {
        if !self.pending.is_empty() {
            let messages = std::mem::take(&mut self.pending);
            (self.sink)(Batch { now, messages });
        }
    }
}

impl CueOutput for VideoOutput {
    fn name(&self) -> &str {
        "video"
    }

    fn handles(&self, cue: &Cue) -> bool {
        self.pictures.contains_key(&cue.id)
    }

    fn event(&mut self, cx: &mut Cx, cue: &Cue, event: &Event) {
        let id = cue.id.clone();
        let Some(picture) = self.pictures.get(&id).cloned() else {
            return;
        };
        let message = match event.kind {
            EventKind::Action => {
                self.order += 1;
                // Gone already (an image with no duration) or disarmed: unseen.
                let look = cx.engine.look(&id).map_or(
                    LookView {
                        opacity: 0.0,
                        ..picture.look
                    },
                    LookView::from,
                );
                self.shown.insert(id.clone(), Shown::new(event.at, look));
                let rate = cx.engine.values(&id).map_or(1.0, |v| v.rate);
                Message::Show {
                    cue: id,
                    at: event.at,
                    position: picture.start,
                    rate,
                    order: self.order,
                    look,
                }
            }
            EventKind::Paused if self.shown.contains_key(&id) => {
                if let Some(s) = self.shown.get_mut(&id) {
                    s.paused = true;
                }
                let (position, _) = self
                    .position(cx.engine, &id, event.at)
                    .unwrap_or((0.0, 1.0));
                Message::Pause {
                    cue: id,
                    at: event.at,
                    position,
                }
            }
            EventKind::Resumed if self.shown.contains_key(&id) => {
                if let Some(s) = self.shown.get_mut(&id) {
                    s.paused = false;
                }
                let (position, rate) = self
                    .position(cx.engine, &id, event.at)
                    .unwrap_or((0.0, 1.0));
                Message::Resume {
                    cue: id,
                    at: event.at,
                    position,
                    rate,
                }
            }
            EventKind::End | EventKind::Stopped if self.shown.remove(&id).is_some() => {
                Message::Hide {
                    cue: id,
                    at: event.at,
                }
            }
            _ => return,
        };
        self.pending.push(message);
    }

    fn sync(&mut self, cx: &mut Cx) {
        let engine = cx.engine;
        let heard = engine.now - self.lookahead;
        if !self.shown.is_empty() {
            // Stops that fade sound out (stop all, a retrigger's fade_and_stop)
            // take pictures with them.
            let fading: Vec<(String, f64)> = match engine.stop_all_ends() {
                Some(end) => self
                    .shown
                    .keys()
                    .map(|id| (id.clone(), (end - engine.now).max(0.0)))
                    .collect(),
                None => engine
                    .status()
                    .into_iter()
                    .filter(|s| s.stopping)
                    .map(|s| (s.cue, engine.panic_time))
                    .collect(),
            };
            let mut ids: Vec<&String> = self.shown.keys().collect();
            ids.sort();
            let mut looks = Vec::new();
            for id in ids {
                if let Some(look) = engine.look(id) {
                    looks.push((id.clone(), LookView::from(look)));
                }
            }
            for (id, look) in looks {
                let shown = self.shown.get_mut(&id).expect("listed");
                for (at, look) in shown.track(engine.now, look) {
                    self.pending.push(Message::Look {
                        cue: id.clone(),
                        at,
                        look,
                    });
                }
            }
            for (id, duration) in fading {
                if let Some(s) = self.shown.get_mut(&id)
                    && !s.fading
                {
                    s.fading = true;
                    self.pending.push(Message::FadeOut {
                        cue: id,
                        at: engine.now,
                        duration,
                    });
                }
            }
            if heard - self.last_sync >= SYNC_EVERY {
                self.last_sync = heard;
                let mut ids: Vec<&String> = self
                    .shown
                    .iter()
                    .filter(|(id, s)| !s.paused && self.pictures[*id].video)
                    .map(|(id, _)| id)
                    .collect();
                ids.sort();
                let videos: Vec<VideoPosition> = ids
                    .into_iter()
                    .filter_map(|id| {
                        let (position, rate) = self.position(engine, id, heard)?;
                        Some(VideoPosition {
                            cue: id.clone(),
                            position,
                            rate,
                        })
                    })
                    .collect();
                if !videos.is_empty() {
                    self.pending.push(Message::Sync { videos });
                }
            }
        } else {
            self.last_sync = heard;
        }
        self.flush(heard);
    }
}

/// The stages, displays and pictures a renderer needs: the show's, with a
/// default stage and a preview display when it gives none.
pub fn setup(show: &Show, sources: &HashMap<String, String>) -> Message {
    let mut stages: Vec<StageView> = show
        .video
        .stages
        .iter()
        .map(|s| StageView {
            id: s.id.clone(),
            name: s.name.clone(),
            width: s.width,
            height: s.height,
        })
        .collect();
    if stages.is_empty() {
        stages.push(StageView {
            id: "stage".into(),
            name: "Stage".into(),
            width: DEFAULT_STAGE.0,
            height: DEFAULT_STAGE.1,
        });
    }
    let mut displays: Vec<DisplayView> = show
        .video
        .displays
        .iter()
        .filter_map(|d| {
            let stage = stages.iter().find(|s| s.id == d.stage)?;
            let region = d.region.map_or((0, 0, stage.width, stage.height), |r| {
                (r.x, r.y, r.width, r.height)
            });
            Some(DisplayView {
                id: d.id.clone(),
                name: d.name.clone(),
                stage: d.stage.clone(),
                region,
            })
        })
        .collect();
    if displays.is_empty() {
        let stage = &stages[0];
        displays.push(DisplayView {
            id: "preview".into(),
            name: String::new(),
            stage: stage.id.clone(),
            region: (0, 0, stage.width, stage.height),
        });
    }
    let first = stages[0].id.clone();
    let pictures = show
        .walk()
        .into_iter()
        .filter_map(|cue| {
            let visual: &Visual = cue.visual()?;
            let src = sources.get(&cue.id)?;
            Some(PictureView {
                cue: cue.id.clone(),
                label: cue.label(),
                video: matches!(cue.kind, CueKind::Video { .. }),
                src: src.clone(),
                stage: visual.stage.clone().unwrap_or_else(|| first.clone()),
                layer: visual.layer.unwrap_or(DEFAULT_LAYER),
                opacity: visual.opacity / 100.0,
                fit: visual.fit.name(),
                x: visual.position.0,
                y: visual.position.1,
                scale_x: visual.scale.0,
                scale_y: visual.scale.1,
                rotation: visual.rotation,
                start: cue.playback().map_or(0.0, |p| p.start),
            })
        })
        .collect();
    Message::Setup {
        stages,
        displays,
        pictures,
    }
}

/// What an operator should know about a show's pictures before it runs.
pub fn warnings(show: &Show) -> Vec<String> {
    let mut out = Vec::new();
    let has_pictures = show.walk().iter().any(|c| c.visual().is_some());
    if !has_pictures {
        return out;
    }
    if show.video.displays.is_empty() {
        out.push("The show names no video displays: pictures show in a preview window.".into());
    }
    for stage in &show.video.stages {
        let shown = show.video.displays.is_empty() && show.video.stages[0].id == stage.id
            || show.video.displays.iter().any(|d| d.stage == stage.id);
        let used = show.walk().iter().any(|c| {
            c.visual()
                .is_some_and(|v| show.video.stage_for(v).is_some_and(|s| s.id == stage.id))
        });
        if used && !shown {
            out.push(format!(
                "No display shows stage {:?}: its cues run but aren't seen.",
                stage.id
            ));
        }
    }
    out
}

/// What a renderer that starts late (a window opened mid-show) needs: the
/// setup, then what's showing now. Feed it every batch.
#[derive(Debug, Clone, Default)]
pub struct Replay {
    setup: Option<Message>,
    /// Per cue showing, its messages since it was shown, in order.
    live: Vec<(String, Vec<Message>)>,
    now: f64,
}

impl Replay {
    pub fn apply(&mut self, batch: &Batch) {
        self.now = batch.now;
        for message in &batch.messages {
            match message {
                Message::Setup { .. } => {
                    self.setup = Some(message.clone());
                    self.live.clear();
                }
                Message::Show { cue, .. } => {
                    self.live.retain(|(c, _)| c != cue);
                    self.live.push((cue.clone(), vec![message.clone()]));
                }
                Message::Pause { cue, .. }
                | Message::Resume { cue, .. }
                | Message::FadeOut { cue, .. } => {
                    if let Some((_, list)) = self.live.iter_mut().find(|(c, _)| c == cue) {
                        list.push(message.clone());
                    }
                }
                // Only the latest look counts: it's where the picture is now.
                Message::Look { cue, .. } => {
                    if let Some((_, list)) = self.live.iter_mut().find(|(c, _)| c == cue) {
                        list.retain(|m| !matches!(m, Message::Look { .. }));
                        list.push(message.clone());
                    }
                }
                Message::Hide { cue, .. } => self.live.retain(|(c, _)| c != cue),
                Message::Sync { .. } => {}
            }
        }
    }

    /// Everything to catch up on, as one batch (empty before the setup).
    pub fn catch_up(&self) -> Batch {
        let mut messages: Vec<Message> = self.setup.iter().cloned().collect();
        for (_, list) in &self.live {
            messages.extend(list.iter().cloned());
        }
        Batch {
            now: self.now,
            messages,
        }
    }
}
