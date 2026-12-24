//! Patching the show's audio devices (slots) onto one interface.

use cute_audio::{IMPLICIT_SLOT, Routing, Slot, SlotRoute, slots};
use cute_engine::load_str;
use std::collections::HashMap;

const SHOW: &str = "cute: 1
audio:
  outputs: [{id: mains, channels: [L, R]}, {id: fx, channels: 1}]
  devices:
    - {id: desk, name: Focusrite, routes: {mains: [1, 2], fx: 5}}
    - {id: booth, name: Realtek, routes: {fx: [1, 2]}}
cue_lists: [{id: m, cues: []}]";

fn dests(r: &Routing, name: &str) -> Vec<usize> {
    let mut d = r.map.get(name).cloned().unwrap_or_default();
    d.sort();
    d
}

#[test]
fn slots_say_what_each_device_needs() {
    let show = load_str(SHOW).unwrap();
    let slot = |id: &str, name: &str, lowest, needs| Slot {
        id: id.into(),
        name: name.into(),
        lowest,
        needs,
    };
    assert_eq!(
        slots(&show),
        [
            slot("desk", "Focusrite", 1, 5),
            slot("booth", "Realtek", 1, 2)
        ]
    );
    let bare = load_str(
        "cute: 1\naudio: {outputs: [{id: a, channels: 2}, {id: b, channels: 1}]}\ncue_lists: []",
    )
    .unwrap();
    assert_eq!(slots(&bare), [slot(IMPLICIT_SLOT, "", 1, 3)]);
    let high = load_str(
        "cute: 1\naudio: {outputs: [{id: m, channels: 2}], devices: [{id: d, routes: {m: [3, 4]}}]}\ncue_lists: []",
    )
    .unwrap();
    assert_eq!(
        slots(&high),
        [slot("d", "", 3, 2)],
        "channels 3-4: two channels, from 3"
    );
}

#[test]
fn by_default_the_first_device_plays() {
    let show = load_str(SHOW).unwrap();
    let (r, warnings) = Routing::for_show(&show, 8);
    assert_eq!(dests(&r, "mains.L"), [0]);
    assert_eq!(dests(&r, "fx.1"), [4], "booth doesn't play unless patched");
    assert!(warnings.is_empty(), "{warnings:?}");
}

#[test]
fn patched_slots_shift_and_merge() {
    let show = load_str(SHOW).unwrap();
    let patch = HashMap::from([
        (
            "desk".to_string(),
            SlotRoute {
                play: true,
                first_channel: Some(1),
                ..SlotRoute::default()
            },
        ),
        (
            "booth".to_string(),
            SlotRoute {
                play: true,
                first_channel: Some(7),
                ..SlotRoute::default()
            },
        ),
    ]);
    let (r, warnings) = Routing::patched(&show, 8, &patch);
    assert_eq!(
        dests(&r, "fx.1"),
        [4, 6, 7],
        "desk's 5, and booth's 1-2 moved to 7-8"
    );
    assert!(warnings.is_empty(), "{warnings:?}");

    // Left where the show put it, booth lands on the desk's channels.
    let clash = HashMap::from([(
        "booth".to_string(),
        SlotRoute {
            play: true,
            first_channel: Some(1),
            ..SlotRoute::default()
        },
    )]);
    let (_, warnings) = Routing::patched(&show, 8, &clash);
    assert_eq!(
        warnings,
        [
            "Interface channel 1 plays devices \"desk\" and \"booth\" together: give one another first channel",
            "Interface channel 2 plays devices \"desk\" and \"booth\" together: give one another first channel",
        ]
    );

    // Off, and a too-small interface.
    let off = HashMap::from([(
        "desk".to_string(),
        SlotRoute {
            play: false,
            first_channel: Some(1),
            ..SlotRoute::default()
        },
    )]);
    let (r, _) = Routing::patched(&show, 2, &off);
    assert!(dests(&r, "mains.L").is_empty());
}

#[test]
fn a_show_without_devices_can_start_further_along() {
    let show =
        load_str("cute: 1\naudio: {outputs: [{id: mains, channels: [L, R]}]}\ncue_lists: []")
            .unwrap();
    let patch = HashMap::from([(
        IMPLICIT_SLOT.to_string(),
        SlotRoute {
            play: true,
            first_channel: Some(3),
            ..SlotRoute::default()
        },
    )]);
    let (r, warnings) = Routing::patched(&show, 4, &patch);
    assert_eq!(
        (dests(&r, "mains.L"), dests(&r, "mains.R")),
        (vec![2], vec![3])
    );
    assert!(warnings.is_empty());
    let (_, warnings) = Routing::patched(&show, 3, &patch);
    assert_eq!(
        warnings.len(),
        1,
        "mains.R would be channel 4 of 3: {warnings:?}"
    );
}

#[test]
fn a_device_routed_high_can_move_down() {
    let show = load_str(
        "cute: 1
audio:
  outputs: [{id: mains, channels: [L, R]}]
  devices: [{id: desk, routes: {mains: [3, 4]}}]
cue_lists: []",
    )
    .unwrap();
    let (r, warnings) = Routing::for_show(&show, 2);
    assert_eq!(
        warnings.len(),
        2,
        "as written it needs channels 3-4: {warnings:?}"
    );
    assert!(warnings[0].contains("interface channel 3"), "{warnings:?}");
    let patch = HashMap::from([(
        "desk".to_string(),
        SlotRoute {
            play: true,
            first_channel: Some(1),
            ..SlotRoute::default()
        },
    )]);
    let (r2, warnings) = Routing::patched(&show, 2, &patch);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(
        (dests(&r2, "mains.L"), dests(&r2, "mains.R")),
        (vec![0], vec![1])
    );
    assert!(dests(&r, "mains.L").is_empty());
}

#[test]
fn each_interface_gets_its_own_slots() {
    let show = load_str(SHOW).unwrap();
    let patch = HashMap::from([
        (
            "desk".to_string(),
            SlotRoute {
                play: true,
                ..SlotRoute::default()
            },
        ),
        (
            "booth".to_string(),
            SlotRoute {
                play: true,
                first_channel: None,
                interface: 1,
            },
        ),
    ]);
    // Both start at channel 1, but on different interfaces: no clash.
    let (main, warnings) = Routing::patched_on(&show, 8, &patch, 0);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(dests(&main, "fx.1"), [4]);
    assert_eq!(dests(&main, "default.1"), [0]);
    let (second, warnings) = Routing::patched_on(&show, 2, &patch, 1);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(dests(&second, "fx.1"), [0, 1]);
    assert!(dests(&second, "mains.L").is_empty());
    assert!(
        dests(&second, "default.1").is_empty(),
        "defaults are the main interface's"
    );
    assert!(second.reaches(["fx.1".to_string()].iter()));
    assert!(!second.reaches(["mains.L".to_string()].iter()));
}
