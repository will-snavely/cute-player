//! The video output: what a renderer is told, and when.

use cute_engine::{Engine, MediaInfo, Runner, load_str};
use cute_video::{Batch, Message, Replay, VideoOutput};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

const LOOKAHEAD: f64 = 0.05;

const SHOW: &str = "cute: 1
video:
  stages: [{id: main, width: 1280, height: 720}, {id: cyc, width: 800, height: 200}]
  displays: [{id: left, name: 'DISPLAY2', stage: main, region: {x: 0, y: 0, width: 640, height: 720}}]
cue_lists: [{id: main, cues: [
  {type: video, id: v, file: clip.mp4, start: 1, continue: auto_continue, layer: 10, opacity: '50%', fit: fill,
   position: {x: 10, y: -20}, scale: 2, rotation: 90},
  {type: image, id: i, file: still.png, duration: 2, stage: cyc}]}]";

struct Rig {
    runner: Runner,
    batches: Rc<RefCell<Vec<Batch>>>,
}

fn rig(yaml: &str, length: f64) -> Rig {
    let show = load_str(yaml).unwrap();
    let sources: HashMap<String, String> = show
        .walk()
        .iter()
        .filter(|c| c.visual().is_some())
        .map(|c| (c.id.clone(), format!("file:{}", c.id)))
        .collect();
    let lengths: HashMap<String, f64> = sources.keys().map(|k| (k.clone(), length)).collect();
    let batches = Rc::new(RefCell::new(Vec::new()));
    let sink = batches.clone();
    let output = VideoOutput::new(
        &show,
        &sources,
        &lengths,
        LOOKAHEAD,
        Box::new(move |b| sink.borrow_mut().push(b)),
    );
    let engine = Engine::new(show, |_| {
        Some(MediaInfo {
            length,
            channels: 0,
        })
    })
    .unwrap();
    Rig {
        runner: Runner::new(engine).with(Box::new(output)),
        batches,
    }
}

impl Rig {
    /// Advance in small steps, as the audio clock does.
    fn to(&mut self, t: f64) {
        let mut now = self.runner.engine.now;
        while now < t - 1e-9 {
            now = (now + 0.01).min(t);
            self.runner.advance(now).unwrap();
        }
    }

    fn messages(&self) -> Vec<Message> {
        self.batches
            .borrow()
            .iter()
            .flat_map(|b| b.messages.clone())
            .collect()
    }

    fn of(&self, kind: &str) -> Vec<Message> {
        self.messages()
            .into_iter()
            .filter(|m| serde_json::to_value(m).unwrap()["type"] == kind)
            .collect()
    }
}

#[test]
fn setup_places_pictures_on_stages_and_displays() {
    let rig = rig(SHOW, 4.0);
    let json = serde_json::to_value(&rig.messages()[0]).unwrap();
    assert_eq!(json["type"], "setup");
    assert_eq!(json["stages"][1]["id"], "cyc");
    assert_eq!(json["displays"][0]["name"], "DISPLAY2");
    assert_eq!(
        json["displays"][0]["region"],
        serde_json::json!([0, 0, 640, 720])
    );
    let v = &json["pictures"][0];
    assert_eq!(v["stage"], "main", "the first stage when none is named");
    assert_eq!(
        (v["layer"].clone(), v["opacity"].clone(), v["fit"].clone()),
        (10.into(), 0.5.into(), "fill".into())
    );
    assert_eq!(
        (v["x"].clone(), v["y"].clone()),
        (10.0.into(), (-20.0).into())
    );
    assert_eq!(
        (v["scale_x"].clone(), v["rotation"].clone()),
        (2.0.into(), 90.0.into())
    );
    assert_eq!(
        (v["start"].clone(), v["src"].clone()),
        (1.0.into(), "file:v".into())
    );
    let i = &json["pictures"][1];
    assert_eq!(
        (i["video"].clone(), i["stage"].clone()),
        (false.into(), "cyc".into())
    );
    assert_eq!(i["layer"], 500);
}

#[test]
fn shows_plays_and_hides_on_the_engines_time() {
    let mut rig = rig(SHOW, 4.0);
    rig.runner.engine.go("main").unwrap();
    rig.runner.sync();
    rig.to(1.0);
    let shows = rig.of("show");
    assert_eq!(shows.len(), 2, "the video and, auto-continued, the image");
    match &shows[0] {
        Message::Show {
            cue, at, position, ..
        } => {
            assert_eq!((cue.as_str(), *at, *position), ("v", 0.0, 1.0));
        }
        other => panic!("{other:?}"),
    }
    // Positions follow the sound, as heard (the engine runs LOOKAHEAD ahead).
    let last_sync = rig.batches.borrow().iter().rev().find_map(|b| {
        b.messages.iter().find_map(|m| match m {
            Message::Sync { videos } => Some((b.now, videos[0].position)),
            _ => None,
        })
    });
    let (now, position) = last_sync.expect("a sync");
    assert!((position - (1.0 + now)).abs() < 1e-6, "{now} {position}");

    rig.to(2.5);
    let hides = rig.of("hide");
    assert_eq!(hides.len(), 1);
    assert_eq!(
        hides[0],
        Message::Hide {
            cue: "i".into(),
            at: 2.0
        }
    );
    // The video's pass is 3 s (from 1 s into a 4 s file).
    rig.to(3.5);
    assert_eq!(rig.of("hide").len(), 2);
    assert!(
        matches!(&rig.of("hide")[1], Message::Hide { cue, at } if cue == "v" && (*at - 3.0).abs() < 1e-9)
    );
}

#[test]
fn pause_resume_and_stop_all_fade() {
    let mut rig = rig(SHOW, 10.0);
    rig.runner.engine.start("v").unwrap();
    rig.runner.sync();
    rig.to(1.0);
    rig.runner.engine.pause("v").unwrap();
    rig.runner.sync();
    rig.to(2.0);
    rig.runner.engine.resume("v").unwrap();
    rig.runner.sync();
    let pause = rig.of("pause");
    let resume = rig.of("resume");
    match (&pause[0], &resume[0]) {
        (
            Message::Pause { position: p, .. },
            Message::Resume {
                position: r, at, ..
            },
        ) => {
            assert!(
                (p - 2.0).abs() < 1e-6,
                "1 s in, from 1 s into the file: {p}"
            );
            assert!((r - p).abs() < 1e-6, "paused, it stayed put");
            assert!((at - 2.0).abs() < 1e-9);
        }
        other => panic!("{other:?}"),
    }
    rig.runner.engine.stop_all();
    rig.runner.sync();
    let fades = rig.of("fade_out");
    assert_eq!(fades.len(), 1);
    assert_eq!(fades.len(), 1, "only the video: the image ended at 2 s");
    rig.to(2.0 + rig.runner.engine.panic_time + 0.1);
    assert_eq!(rig.of("hide").len(), 2);
}

#[test]
fn a_late_renderer_catches_up() {
    let mut rig = rig(SHOW, 10.0);
    rig.runner.engine.go("main").unwrap();
    rig.runner.sync();
    rig.to(1.0);
    let mut replay = Replay::default();
    for b in rig.batches.borrow().iter() {
        replay.apply(b);
    }
    let caught = replay.catch_up();
    let kinds: Vec<String> = caught
        .messages
        .iter()
        .map(|m| {
            serde_json::to_value(m).unwrap()["type"]
                .as_str()
                .unwrap()
                .to_string()
        })
        .collect();
    assert_eq!(kinds, ["setup", "show", "show"]);
    rig.to(2.5);
    for b in rig.batches.borrow().iter() {
        replay.apply(b);
    }
    assert_eq!(replay.catch_up().messages.len(), 2, "the image is gone");
}

#[test]
fn shows_without_a_setup_get_a_stage_and_a_preview() {
    let rig = rig(
        "cute: 1\ncue_lists: [{id: main, cues: [{type: image, id: i, file: a.png}]}]",
        1.0,
    );
    let json = serde_json::to_value(&rig.messages()[0]).unwrap();
    assert_eq!(json["stages"][0]["width"], 1920);
    assert_eq!(json["displays"][0]["id"], "preview");
    assert_eq!(json["pictures"][0]["stage"], "stage");
    let show = load_str(SHOW).unwrap();
    let warnings = cute_video::warnings(&show);
    assert_eq!(
        warnings,
        ["No display shows stage \"cyc\": its cues run but aren't seen."]
    );
}
