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

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

const EDITED: &str = "cute: 1\ncue_lists: [{id: main, cues: [
   {type: audio, id: p, file: b.wav, level: LEVEL},
   {type: fade, id: r, target: p, rate: 2, duration: DURATION, curve: linear}]}]";

fn edited(level: &str, duration: &str) -> cute_engine::Show {
    load_str(&EDITED.replace("LEVEL", level).replace("DURATION", duration)).unwrap()
}

#[test]
fn an_edited_show_plays_from_each_cue_s_next_start() {
    let mut e = engine(&EDITED.replace("LEVEL", "0").replace("DURATION", "2"), 10.0);
    e.start("p").unwrap();
    e.advance(4.0).unwrap();
    e.start("r").unwrap();
    e.advance(4.5).unwrap();
    // Mid-fade: a quieter p, and a much longer fade.
    e.update_show(edited("-6", "20")).unwrap();
    e.advance(5.0).unwrap();
    assert!(
        close(e.values("p").unwrap().level, 0.0),
        "p plays on as it started"
    );
    e.run_until_idle(3600.0).unwrap();
    let end = |e: &Engine, cue: &str| {
        e.events
            .iter()
            .find(|ev| ev.kind == EventKind::End && ev.cue.as_deref() == Some(cue))
            .unwrap()
            .at
    };
    // As if never edited: rate 1 -> 2 over 4..6 plays 3 s; 3 left at 2x.
    assert!(close(end(&e, "r"), 6.0));
    assert!(close(end(&e, "p"), 7.5));
    // Started again: the edit applies.
    e.advance(8.0).unwrap();
    e.start("p").unwrap();
    e.advance(8.1).unwrap();
    assert!(close(e.values("p").unwrap().level, -6.0));
    assert_eq!(e.show.find("p").unwrap().playback().unwrap().level, -6.0);
}

#[test]
fn a_fade_edited_to_another_target_fades_it_from_its_next_start() {
    let show = "cute: 1\ncue_lists: [{id: main, cues: [
       {type: audio, id: p, file: b.wav},
       {type: audio, id: q, file: b.wav},
       {type: fade, id: f, target: TARGET, level: -20, duration: 1, curve: linear}]}]";
    let mut e = engine(&show.replace("TARGET", "p"), 10.0);
    e.start("p").unwrap();
    e.start("q").unwrap();
    e.advance(1.0).unwrap();
    e.update_show(load_str(&show.replace("TARGET", "q")).unwrap())
        .unwrap();
    e.start("f").unwrap();
    e.advance(2.5).unwrap();
    assert!(close(e.values("q").unwrap().level, -20.0), "q faded");
    assert!(close(e.values("p").unwrap().level, 0.0), "p left as it was");
}

#[test]
fn an_edit_that_moves_cues_or_changes_files_is_refused() {
    let mut e = engine(&EDITED.replace("LEVEL", "0").replace("DURATION", "2"), 10.0);
    let fewer =
        load_str("cute: 1\ncue_lists: [{id: main, cues: [{type: audio, id: p, file: b.wav}]}]")
            .unwrap();
    let err = e.update_show(fewer).unwrap_err();
    assert!(err.0.contains("added, removed or moved"), "{err}");
    let other = load_str(
        &EDITED
            .replace("LEVEL", "0")
            .replace("DURATION", "2")
            .replace("b.wav", "c.wav"),
    )
    .unwrap();
    let err = e.update_show(other).unwrap_err();
    assert!(err.0.contains("its file changed"), "{err}");
    // Neither was taken.
    assert_eq!(e.show.walk().len(), 2);
}

#[test]
fn a_fade_moves_a_picture() {
    let mut e = engine(
        "cute: 1\ncue_lists: [{id: main, cues: [
           {type: image, id: i, file: a.png, opacity: 80, position: {x: 10}, rotation: 5, pre_wait: 1},
           {type: fade, id: f, target: i, duration: 2, curve: linear,
            opacity: 20, position: {x: 110, y: -50}, scale: 3, rotation: 45}]}]",
        1.0,
    );
    e.start("i").unwrap();
    e.advance(0.5).unwrap();
    assert_eq!(e.look("i"), None, "not seen during its pre-wait");
    e.advance(1.0).unwrap();
    let look = e.look("i").unwrap();
    assert_eq!(
        (look.opacity, look.position, look.scale, look.rotation),
        (80.0, (10.0, 0.0), (1.0, 1.0), 5.0)
    );
    e.start("f").unwrap();
    e.advance(2.0).unwrap();
    let half = e.look("i").unwrap();
    assert!(close(half.opacity, 50.0) && close(half.position.0, 60.0));
    assert!(close(half.position.1, -25.0) && close(half.scale.0, 2.0));
    assert!(close(half.rotation, 25.0));
    assert_eq!(e.values("i"), None, "an image has no sound");
    e.advance(5.0).unwrap();
    let end = e.look("i").unwrap();
    assert_eq!(
        (end.opacity, end.position, end.scale, end.rotation),
        (20.0, (110.0, -50.0), (3.0, 3.0), 45.0)
    );
}

#[test]
fn relative_picture_fades_add_and_scales_multiply() {
    let mut e = engine(
        "cute: 1\ncue_lists: [{id: main, cues: [
           {type: video, id: v, file: a.mp4, opacity: 70, scale: 2, rotation: 10},
           {type: fade, id: f, target: v, duration: 0, mode: relative,
            opacity: 50, scale: {x: 1.5, y: 0.5}, rotation: -30}]}]",
        10.0,
    );
    e.start("v").unwrap();
    e.advance(1.0).unwrap();
    e.start("f").unwrap();
    e.advance(1.0).unwrap();
    let look = e.look("v").unwrap();
    assert_eq!(look.opacity, 100.0, "opacity stays within 0-100");
    assert_eq!((look.scale, look.rotation), ((3.0, 1.0), -20.0));
    assert!(e.values("v").is_some(), "the sound plays on");
}

#[test]
fn a_group_fade_moves_pictures_and_sounds() {
    let mut e = engine(
        "cute: 1\ncue_lists: [{id: main, cues: [
           {type: group, id: g, mode: timeline, cues: [
             {type: image, id: i, file: a.png},
             {type: audio, id: a, file: b.wav}]},
           {type: fade, id: f, target: g, duration: 1, opacity: 0, level: -20,
            stop_target_when_done: true}]}]",
        10.0,
    );
    e.start("g").unwrap();
    e.advance(1.0).unwrap();
    e.start("f").unwrap();
    e.advance(1.5).unwrap();
    assert!(close(e.look("i").unwrap().opacity, 50.0));
    assert!(close(e.values("a").unwrap().level, -10.0));
    e.advance(2.0).unwrap();
    assert!(e.active().is_empty(), "{:?}", e.active());
}

#[test]
fn pausing_a_picture_fade_holds_the_picture() {
    let mut e = engine(
        "cute: 1\ncue_lists: [{id: main, cues: [
           {type: image, id: i, file: a.png},
           {type: fade, id: f, target: i, duration: 4, curve: linear, position: {x: 400}}]}]",
        1.0,
    );
    e.start("i").unwrap();
    e.start("f").unwrap();
    e.advance(1.0).unwrap();
    e.pause("f").unwrap();
    e.advance(3.0).unwrap();
    assert!(close(e.look("i").unwrap().position.0, 100.0));
    e.resume("f").unwrap();
    e.advance(4.0).unwrap();
    assert!(close(e.look("i").unwrap().position.0, 200.0));
}

#[test]
fn pictures_fade_in_and_out_from_black() {
    let mut e = engine(
        "cute: 1\ncue_lists: [{id: main, cues: [
           {type: image, id: i, file: a.png, opacity: 50, duration: 10, fade_in: 2, fade_out: 4},
           {type: video, id: v, file: a.mp4, fade_out: 2},
           {type: image, id: off, file: a.png, armed: false}]}]",
        8.0,
    );
    e.start("i").unwrap();
    e.start("v").unwrap();
    e.start("off").unwrap();
    e.advance(0.0).unwrap();
    let opacity = |e: &Engine, cue: &str| e.look(cue).unwrap().opacity;
    assert_eq!(opacity(&e, "i"), 0.0);
    assert_eq!(opacity(&e, "off"), 0.0, "a disarmed picture isn't seen");
    e.advance(1.0).unwrap();
    assert!(close(opacity(&e, "i"), 25.0), "s-curve halfway up");
    e.advance(5.0).unwrap();
    assert_eq!(opacity(&e, "i"), 50.0);
    assert_eq!(opacity(&e, "v"), 100.0);
    e.advance(7.0).unwrap();
    assert!(
        close(opacity(&e, "v"), 50.0),
        "1 s of the video's 2 s fade-out left"
    );
    e.advance(8.0).unwrap();
    assert!(
        close(opacity(&e, "i"), 25.0),
        "2 s of the image's 4 s fade-out left"
    );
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

const RIDE_SHOW: &str = "cute: 1
audio: {outputs: [{id: mains, channels: [L, R]}, {id: sub, channels: 1}]}
cue_lists: [{id: main, cues: [
  {type: audio, id: a, file: a.wav, level: -6, outputs: {mains: 0, sub: -10}},
  {type: fade, id: f, target: a, level: -20, outputs: {sub: -30}, duration: 4, curve: linear},
  {type: audio, id: b, file: b.wav, pre_wait: 5},
  {type: audio, id: off, file: c.wav, armed: false},
  {type: wait, id: m, duration: 10}]}]";

fn level(e: &Engine, cue: &str, key: &str) -> (f64, bool) {
    let s = e.status().into_iter().find(|s| s.cue == cue).unwrap();
    let l = s.levels.iter().find(|l| l.key == key).unwrap();
    (l.db, l.ridden)
}

#[test]
fn a_ride_sets_a_level_live() {
    let mut e = engine(RIDE_SHOW, 60.0);
    e.start("a").unwrap();
    e.advance(1.0).unwrap();
    let s = e.status().into_iter().find(|s| s.cue == "a").unwrap();
    let keys: Vec<_> = s
        .levels
        .iter()
        .map(|l| (l.key.as_str(), l.output.as_deref()))
        .collect();
    assert_eq!(
        keys,
        [
            ("level", None),
            ("outputs.mains.level", Some("mains")),
            ("outputs.sub.level", Some("sub"))
        ]
    );
    assert_eq!(level(&e, "a", "level"), (-6.0, false));
    e.ride("a", "level", -3.0).unwrap();
    e.ride("a", "outputs.sub.level", -200.0).unwrap();
    assert_eq!(level(&e, "a", "level"), (-3.0, true));
    assert_eq!(
        level(&e, "a", "outputs.sub.level"),
        (f64::NEG_INFINITY, true)
    );
    assert_eq!(level(&e, "a", "outputs.mains.level"), (0.0, false));
    let v = e.values("a").unwrap();
    assert_eq!(v.level, -3.0);
    // The show is as it was.
    let def = e.show.find("a").unwrap().playback().unwrap().level;
    assert_eq!(def, -6.0);
}

#[test]
fn a_ride_takes_over_from_a_fade_and_a_later_fade_from_the_ride() {
    let mut e = engine(RIDE_SHOW, 60.0);
    e.start("a").unwrap();
    e.advance(0.0).unwrap();
    e.start("f").unwrap();
    e.advance(2.0).unwrap();
    assert_eq!(level(&e, "a", "level").0, -13.0);
    e.ride("a", "level", -9.0).unwrap();
    e.run_until_idle(10.0).unwrap();
    // The fade still moved the send it wasn't ridden on, and left the ridden level alone.
    assert_eq!(level(&e, "a", "level"), (-9.0, true));
    assert_eq!(level(&e, "a", "outputs.sub.level"), (-30.0, false));
    e.start("f").unwrap();
    e.advance(10.0).unwrap();
    assert!(!level(&e, "a", "level").1, "the new fade takes it over");
    e.advance(14.0).unwrap();
    assert_eq!(level(&e, "a", "level").0, -20.0);
}

#[test]
fn rides_that_cant_be_are_refused() {
    let mut e = engine(RIDE_SHOW, 60.0);
    let refused = |e: &mut Engine, cue: &str, key: &str| e.ride(cue, key, 0.0).unwrap_err().0;
    assert!(refused(&mut e, "a", "level").contains("isn't running"));
    e.start("a").unwrap();
    e.start("b").unwrap();
    e.start("off").unwrap();
    e.start("m").unwrap();
    e.advance(1.0).unwrap();
    assert!(
        refused(&mut e, "b", "level").contains("isn't sounding"),
        "pre-wait"
    );
    assert!(refused(&mut e, "m", "level").contains("isn't sounding"));
    assert!(refused(&mut e, "off", "level").contains("disarmed"));
    assert!(refused(&mut e, "a", "rate").contains("can't ride"));
    assert!(refused(&mut e, "a", "outputs.mains.matrix.L.1").contains("can't ride"));
    assert!(refused(&mut e, "a", "outputs.side.level").contains("has no"));
    assert!(e.ride("a", "level", f64::NAN).is_err());
    assert!(
        e.status()
            .iter()
            .find(|s| s.cue == "b")
            .unwrap()
            .levels
            .is_empty()
    );
}
