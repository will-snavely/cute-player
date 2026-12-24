//! The runner: events reach the outputs that claim them, and outputs can end cues.

use cute_engine::show::Cue;
use cute_engine::{CueOutput, Cx, Engine, Event, EventKind, MediaInfo, Runner, load_str};
use std::cell::RefCell;
use std::rc::Rc;

fn engine(yaml: &str) -> Engine {
    Engine::new(load_str(yaml).unwrap(), |_| {
        Some(MediaInfo {
            length: 10.0,
            channels: 2,
        })
    })
    .unwrap()
}

/// Records what it's told; ends a cue when it sees its action, if asked to.
struct Recorder {
    kind: &'static str,
    seen: Rc<RefCell<Vec<String>>>,
    end_on_action: bool,
}

impl CueOutput for Recorder {
    fn name(&self) -> &str {
        "recorder"
    }
    fn handles(&self, cue: &Cue) -> bool {
        cue.kind.type_name() == self.kind
    }
    fn event(&mut self, cx: &mut Cx, cue: &Cue, event: &Event) {
        self.seen
            .borrow_mut()
            .push(format!("{:.1} {} {:?}", event.at, cue.id, event.kind));
        if self.end_on_action && event.kind == EventKind::Action {
            cx.end(&cue.id);
        }
    }
}

fn recorder(kind: &'static str, end_on_action: bool) -> (Box<Recorder>, Rc<RefCell<Vec<String>>>) {
    let seen = Rc::new(RefCell::new(Vec::new()));
    (
        Box::new(Recorder {
            kind,
            seen: seen.clone(),
            end_on_action,
        }),
        seen,
    )
}

const SHOW: &str = "cute: 1\ncue_lists: [{id: main, cues: [
   {type: audio, id: a, file: a.wav, pre_wait: 1, continue: auto_follow},
   {type: wait, id: w, duration: 2},
   {type: video, id: v, file: v.mp4}]}]";

#[test]
fn outputs_get_only_their_cues_events() {
    let (audio, seen) = recorder("audio", false);
    let mut runner = Runner::new(engine(SHOW)).with(audio);
    runner.engine.start("a").unwrap();
    runner.engine.start("w").unwrap();
    runner.sync();
    runner.advance(12.0).unwrap();
    assert_eq!(
        *seen.borrow(),
        ["0.0 a Start", "1.0 a Action", "11.0 a End"]
    );
}

#[test]
fn an_output_can_end_its_cue_and_the_show_follows_on() {
    // The video "plays out" at once; with no video output it would run 10 s.
    let (video, seen) = recorder("video", true);
    let mut runner = Runner::new(engine(SHOW)).with(video);
    runner.engine.start("v").unwrap();
    runner.advance(0.0).unwrap();
    assert_eq!(*seen.borrow(), ["0.0 v Start", "0.0 v Action", "0.0 v End"]);
    assert!(runner.engine.active().is_empty());

    // An auto-follow still happens when an output ends the cue: at once, not
    // at the next advance.
    let (audio, _) = recorder("audio", true);
    let mut runner = Runner::new(engine(SHOW)).with(audio);
    runner.engine.start("a").unwrap();
    runner.advance(1.5).unwrap();
    assert_eq!(runner.engine.active(), ["w"]);
}

#[test]
fn cues_no_output_plays_are_listed() {
    let (audio, _) = recorder("audio", false);
    let runner = Runner::new(engine(SHOW)).with(audio);
    assert_eq!(
        runner.unplayed(),
        ["video cue 'v': runs on time, but nothing plays video cues yet"]
    );
}

#[test]
fn end_cue_waits_for_the_action_and_refuses_groups() {
    let mut e = engine(
        "cute: 1\ncue_lists: [{id: main, cues: [
           {type: wait, id: w, duration: 5, pre_wait: 1},
           {type: group, id: g, cues: [{type: wait, id: x, duration: 5}]}]}]",
    );
    e.start("w").unwrap();
    e.end_cue("w").unwrap(); // still in its pre-wait: nothing
    assert_eq!(e.active(), ["w"]);
    e.advance(2.0).unwrap();
    e.end_cue("w").unwrap();
    assert!(e.active().is_empty());
    assert!(
        e.end_cue("g")
            .unwrap_err()
            .0
            .contains("a group ends when its cues do")
    );
}
