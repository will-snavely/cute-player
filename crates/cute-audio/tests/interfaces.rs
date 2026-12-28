//! Playing on two interfaces at once: each mixer gets the cues its outputs
//! reach, timed on its own clock.

use cute_audio::mixer::mixer;
use cute_audio::{AudioOutput, Clip, LoadedMedia, Routing, SlotRoute, engine_for, show_time};
use cute_engine::{Runner, load_str};
use std::collections::HashMap;
use std::sync::Arc;

const SHOW: &str = "cute: 1
audio:
  outputs: [{id: mains, channels: 1}, {id: booth, channels: 1}]
  devices:
    - {id: desk, routes: {mains: 1}}
    - {id: lobby, routes: {booth: 1}}
cue_lists: [{id: main, cues: [
  {type: audio, id: m, file: one.wav, outputs: {mains: 0}, continue: auto_continue},
  {type: audio, id: b, file: one.wav, outputs: {booth: 0}, pre_wait: 0.01}]}]";

#[test]
fn each_interface_plays_what_reaches_it_on_its_own_clock() {
    let show = load_str(SHOW).unwrap();
    let clip = Arc::new(Clip {
        rate: 1000,
        channels: 1,
        samples: vec![1.0; 1000],
    });
    let media = LoadedMedia::sounds(HashMap::from([
        ("m".to_string(), clip.clone()),
        ("b".to_string(), clip),
    ]));
    let patch = HashMap::from([
        (
            "desk".to_string(),
            SlotRoute {
                play: true,
                ..SlotRoute::default()
            },
        ),
        (
            "lobby".to_string(),
            SlotRoute {
                play: true,
                first_channel: None,
                interface: 1,
            },
        ),
    ]);
    // The main interface at 1000 Hz, the second at 2000 Hz.
    let (main_routing, w) = Routing::patched_on(&show, 1, &patch, 0);
    assert!(w.is_empty(), "{w:?}");
    let (second_routing, w) = Routing::patched_on(&show, 1, &patch, 1);
    assert!(w.is_empty(), "{w:?}");
    let (mut main, main_tx, main_rx) = mixer(1000, 1);
    let (mut second, second_tx, second_rx) = mixer(2000, 1);
    let engine = engine_for(show, &media).unwrap();
    let mut runner = Runner::new(engine).with(Box::new(
        AudioOutput::new(media.clips, main_routing, 1000, main_tx, main_rx).with_mixer(
            second_routing,
            2000,
            second_tx,
            second_rx,
        ),
    ));
    runner.engine.go("main").unwrap();
    runner.sync();
    let mut heard_main = Vec::new();
    let mut heard_second = Vec::new();
    for _ in 0..50 {
        runner.advance(show_time(main.frame, 1000, 0.005)).unwrap();
        let mut a = vec![0.0; 5];
        main.render(&mut a);
        heard_main.extend(a);
        let mut b = vec![0.0; 10];
        second.render(&mut b);
        heard_second.extend(b);
    }
    // The desk's cue plays from the start on the main interface only; the
    // lobby's starts 10 ms in (20 frames at 2000 Hz) on the second only.
    assert_eq!(heard_main[0], 1.0);
    assert!(
        heard_main[11..].iter().all(|&s| s == 1.0),
        "nothing else is mixed in"
    );
    let first = heard_second.iter().position(|&s| s != 0.0);
    assert_eq!(first, Some(20), "{:?}", &heard_second[..30]);
    // Whole file frames exactly; those between interpolated (they ring a
    // little just after the sound's sudden start).
    assert!(heard_second[20..].iter().step_by(2).all(|&s| s == 1.0));
    assert!(
        heard_second[60..].iter().all(|&s| (s - 1.0).abs() < 1e-3),
        "{:?}",
        &heard_second[20..60]
    );
}
