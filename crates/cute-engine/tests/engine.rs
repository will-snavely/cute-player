//! Engine behavior the conformance cases don't pin down (mirrors cute's tests/test_runtime.py).

use cute_engine::{Engine, EventKind, MediaInfo, load_str};

fn engine(yaml: &str, length: f64) -> Engine {
    let show = load_str(yaml).expect("a valid show");
    Engine::new(show, |_| {
        Some(MediaInfo {
            length,
            channels: 2,
        })
    })
    .expect("an engine")
}

#[test]
fn random_group_plays_each_cue_before_repeating() {
    let mut e = engine(
        "cute: 1\ncue_lists: [{id: main, cues: [{type: group, id: g, mode: start_random, cues: [{type: memo, id: m0}, {type: memo, id: m1}, {type: memo, id: m2}, {type: memo, id: m3}]}]}]",
        1.0,
    );
    e.seed(3);
    let mut picks = Vec::new();
    for t in 0..8 {
        e.advance(f64::from(t)).unwrap();
        let before = e.events.len();
        e.start("g").unwrap();
        e.advance(f64::from(t)).unwrap();
        picks.extend(
            e.events[before..]
                .iter()
                .filter(|ev| ev.kind == EventKind::Start && ev.cue.as_deref() != Some("g"))
                .map(|ev| ev.cue.clone().unwrap()),
        );
    }
    for half in picks.chunks(4) {
        let mut half = half.to_vec();
        half.sort();
        assert_eq!(half, ["m0", "m1", "m2", "m3"]);
    }
}

#[test]
fn unknown_sound_length_is_an_error() {
    let show =
        load_str("cute: 1\ncue_lists: [{id: main, cues: [{type: audio, id: a, file: a.wav}]}]")
            .unwrap();
    let err = Engine::new(show, |_| None).err().unwrap();
    assert!(err.0.contains("no length known for \"a.wav\""), "{err}");
}

#[test]
fn cues_starting_each_other_with_no_delay_are_caught() {
    let mut e = engine(
        "cute: 1\ncue_lists: [{id: main, cues: [
           {type: memo, id: a, triggers: [{type: cue, cue: b, event: end}]},
           {type: memo, id: b, triggers: [{type: cue, cue: a, event: end}]}]}]",
        1.0,
    );
    e.start("a").unwrap();
    assert!(
        e.run_until_idle(3600.0)
            .unwrap_err()
            .0
            .contains("too many events")
    );
}

#[test]
fn a_long_show_is_not_a_runaway() {
    // The guard (100,000 events) counts one advance's events, not the show's:
    // 40,000 GOs on a memo, a moment apart, make 120,000+ events in all.
    let mut e = engine(
        "cute: 1\ncue_lists: [{id: main, cues: [{type: memo, id: m}]}]",
        1.0,
    );
    for t in 0..40_000 {
        e.start("m").unwrap();
        e.advance(f64::from(t) * 0.01).unwrap();
    }
    assert!(e.events.len() > 100_000);
}

#[test]
fn second_stop_all_stops_at_once() {
    let mut e = engine(
        "cute: 1\ncue_lists: [{id: main, cues: [{type: wait, id: a, duration: 10}]}]",
        1.0,
    );
    e.start("a").unwrap();
    e.advance(1.0).unwrap();
    e.stop_all();
    e.advance(1.5).unwrap();
    e.stop_all();
    let last = e.events.last().unwrap();
    assert_eq!(
        (last.at, last.cue.as_deref(), &last.kind),
        (1.5, Some("a"), &EventKind::Stopped)
    );
    assert!(e.active().is_empty());
}

#[test]
fn pausing_a_rate_fade_holds_the_rate_it_had() {
    let mut e = engine(
        "cute: 1\ncue_lists: [{id: main, cues: [
           {type: audio, id: p, file: b.wav},
           {type: fade, id: r, target: p, rate: 2, duration: 2, curve: linear}]}]",
        10.0,
    );
    e.start("p").unwrap();
    e.advance(4.0).unwrap();
    e.start("r").unwrap();
    e.advance(5.0).unwrap();
    e.pause("r").unwrap();
    e.advance(6.0).unwrap();
    assert!((e.values("p").unwrap().position - 6.75).abs() < 1e-6);
    e.resume("r").unwrap();
    e.run_until_idle(3600.0).unwrap();
    let end = |cue: &str| {
        e.events
            .iter()
            .find(|ev| ev.kind == EventKind::End && ev.cue.as_deref() == Some(cue))
            .unwrap()
            .at
    };
    assert!((end("r") - 7.0).abs() < 1e-6);
    assert!((end("p") - 7.75).abs() < 1e-6);
}

#[test]
fn status_reports_elapsed_and_length() {
    let mut e = engine(
        "cute: 1\ncue_lists: [{id: main, cues: [
           {type: audio, id: p, file: b.wav, pre_wait: 1},
           {type: wait, id: w, duration: 4},
           {type: fade, id: r, target: p, rate: 2, duration: 2, curve: linear}]}]",
        10.0,
    );
    e.start("p").unwrap();
    e.start("w").unwrap();
    e.advance(0.5).unwrap();
    let s = e.status();
    assert_eq!((s[0].cue.as_str(), s[0].acting), ("p", false));
    assert!((s[0].elapsed + 0.5).abs() < 1e-9);
    assert_eq!(s[0].duration, None);
    assert_eq!((s[1].cue.as_str(), s[1].duration), ("w", Some(4.0)));

    e.advance(3.0).unwrap();
    let p = &e.status()[0];
    assert!(p.acting && (p.elapsed - 2.0).abs() < 1e-9);
    assert!((p.duration.unwrap() - 10.0).abs() < 1e-9);

    // Rate 1 -> 2 over t=3..5 plays 3 file seconds: 5 by t=5, then 5 left at 2x is 2.5 s.
    e.start("r").unwrap();
    e.advance(5.0).unwrap();
    e.pause("p").unwrap();
    let p = e.status()[0].clone();
    assert!(p.paused);
    assert!((p.elapsed - 4.0).abs() < 1e-9);
    assert!((p.duration.unwrap() - 6.5).abs() < 1e-9, "{p:?}");
}

#[test]
fn stopping_a_cue_list_stops_its_cues_and_continues() {
    let mut e = engine(
        "cute: 1\ncue_lists: [{id: main, cues: [
           {type: wait, id: a, duration: 1, continue: auto_follow, post_wait: 5},
           {type: memo, id: b},
           {type: wait, id: c, duration: 9}]}]",
        1.0,
    );
    e.start("a").unwrap();
    e.start("c").unwrap();
    e.advance(2.0).unwrap();
    e.stop("main").unwrap();
    e.run_until_idle(3600.0).unwrap();
    assert!(!e.events.iter().any(|ev| ev.cue.as_deref() == Some("b")));
    let last = e.events.last().unwrap();
    assert_eq!(
        (last.cue.as_deref(), &last.kind),
        (Some("c"), &EventKind::Stopped)
    );
}
