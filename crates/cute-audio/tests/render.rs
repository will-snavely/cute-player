//! A show rendered to samples: what is heard, and exactly when.

use cute_audio::render::{Action, Interface, render, render_patched};
use cute_audio::{MediaFiles, SlotRoute, decode_file, load_media, write_wav};
use cute_engine::load_str;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const RATE: u32 = 1000;

/// A temporary folder with WAV files: constant-valued channels, 1 second at 1000 Hz.
fn media(name: &str, files: &[(&str, &[f32])]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cute-audio-test-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (file, values) in files {
        let frames = RATE as usize;
        let samples: Vec<f32> = (0..frames).flat_map(|_| values.iter().copied()).collect();
        write_wav(&dir.join(file), RATE, values.len() as u16, &samples).unwrap();
    }
    dir
}

fn run(dir: &Path, yaml: &str, script: &[(f64, Action)], length: f64) -> Vec<f32> {
    let show = load_str(yaml).unwrap();
    let clips = load_media(&show, &MediaFiles::new(&show, &dir.join("show.yaml"))).unwrap();
    render(show, clips, script, RATE, 2, Some(length))
        .unwrap()
        .samples
}

/// A video file with no sound: an MP4 that's only a movie header saying 2.5 s.
fn silent_mp4(dir: &Path) {
    let boxed = |kind: &[u8; 4], body: &[u8]| {
        let mut out = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        out.extend_from_slice(kind);
        out.extend_from_slice(body);
        out
    };
    let mut mvhd = vec![0u8; 12];
    mvhd.extend_from_slice(&600u32.to_be_bytes());
    mvhd.extend_from_slice(&1500u32.to_be_bytes());
    mvhd.extend_from_slice(&[0u8; 80]);
    let file = [
        boxed(b"ftyp", b"isom\0\0\0\0isom"),
        boxed(b"moov", &boxed(b"mvhd", &mvhd)),
    ]
    .concat();
    std::fs::write(dir.join("silent.mp4"), file).unwrap();
}

#[test]
fn a_video_is_timed_by_its_picture_and_may_have_no_sound() {
    let dir = media("video", &[("tone.wav", &[0.5])]);
    silent_mp4(&dir);
    let show = load_str(
        "cute: 1
cue_lists: [{id: main, cues: [
  {type: video, id: v, file: silent.mp4, continue: auto_follow},
  {type: video, id: w, file: tone.wav, start: 0.5}]}]",
    )
    .unwrap();
    let loaded = load_media(&show, &MediaFiles::new(&show, &dir.join("show.yaml"))).unwrap();
    assert_eq!(loaded.lengths["v"], 2.5);
    assert!(!loaded.clips.contains_key("v"));
    assert!(
        loaded.clips.contains_key("w"),
        "a file's sound plays with its picture"
    );
    assert_eq!(loaded.pictures["v"], dir.join("silent.mp4"));
    let rendered = render(
        show,
        loaded,
        &[(0.0, Action::Go("main".into()))],
        RATE,
        2,
        None,
    )
    .unwrap();
    let ends: Vec<(f64, &str)> = rendered
        .events
        .iter()
        .filter(|e| e.kind == cute_engine::EventKind::End)
        .map(|e| (e.at, e.cue.as_deref().unwrap_or("")))
        .collect();
    assert_eq!(ends, [(2.5, "v"), (3.0, "w")]);
    // w's sound: from 0.5 s into the tone, after v.
    assert!((at(&rendered.samples, 2600, 0) - 0.5).abs() < 1e-4);
}

fn at(samples: &[f32], frame: usize, channel: usize) -> f32 {
    samples[frame * 2 + channel]
}

#[test]
fn a_patched_render_plays_each_device_on_its_interface() {
    let dir = media("patched", &[("tone.wav", &[0.5])]);
    let show = load_str(
        "cute: 1
audio:
  outputs: [{id: mains, channels: 1}, {id: booth, channels: 1}]
  devices:
    - {id: desk, routes: {mains: 1}}
    - {id: lobby, routes: {booth: 1}}
cue_lists: [{id: main, cues: [
  {type: audio, id: m, file: tone.wav, outputs: {mains: 0}, continue: auto_continue},
  {type: audio, id: b, file: tone.wav, outputs: {booth: 0}, pre_wait: 0.25}]}]",
    )
    .unwrap();
    let loaded = load_media(&show, &MediaFiles::new(&show, &dir.join("show.yaml"))).unwrap();
    let route = |interface: usize, first_channel: Option<u32>| SlotRoute {
        play: true,
        first_channel,
        interface,
    };
    let routes = HashMap::from([
        ("desk".to_string(), route(0, None)),
        ("lobby".to_string(), route(1, Some(3))),
    ]);
    let interfaces = [
        Interface {
            name: "Desk".into(),
            channels: 2,
        },
        Interface {
            name: "Lobby".into(),
            channels: 4,
        },
    ];
    let r = render_patched(
        show,
        loaded,
        &[(0.0, Action::Go("main".into()))],
        RATE,
        &interfaces,
        &routes,
        Some(1.5),
    )
    .unwrap();
    assert_eq!((r.channels, r.samples.len()), (2, 2 * 1500));
    assert_eq!(r.others.len(), 1);
    let lobby = &r.others[0];
    assert_eq!((lobby.name.as_str(), lobby.channels), ("Lobby", 4));
    assert_eq!(lobby.samples.len(), 4 * 1500, "in step with the main one");
    // m on the desk's channel 1 from 0; b on the lobby's channel 3 from 0.25.
    assert!((r.samples[100 * 2] - 0.5).abs() < 1e-4);
    assert_eq!(r.samples[100 * 2 + 1], 0.0);
    assert!(
        r.samples[1300 * 2..].iter().all(|s| *s == 0.0),
        "b isn't here"
    );
    assert_eq!(lobby.samples[200 * 4 + 2], 0.0);
    assert!((lobby.samples[300 * 4 + 2] - 0.5).abs() < 1e-4);
    assert_eq!(lobby.samples[300 * 4], 0.0);
}

#[test]
fn decodes_what_it_wrote() {
    let dir = media("decode", &[("st.wav", &[0.25, -0.5])]);
    let clip = decode_file(&dir.join("st.wav")).unwrap();
    assert_eq!((clip.rate, clip.channels, clip.frames()), (RATE, 2, 1000));
    assert_eq!(&clip.samples[..4], &[0.25, -0.5, 0.25, -0.5]);
    assert!((clip.length() - 1.0).abs() < 1e-9);
}

#[test]
fn plays_on_the_frame_at_its_level() {
    let dir = media("level", &[("tone.wav", &[0.5])]);
    let show = "cute: 1
audio: {outputs: [{id: mains, channels: [L, R]}]}
cue_lists: [{id: main, cues: [{type: audio, id: a, file: tone.wav, outputs: {mains: -6.0206}}]}]";
    let s = run(&dir, show, &[(0.25, Action::Go("main".into()))], 2.0);
    assert_eq!(s.len(), 2 * 2000);
    assert_eq!(at(&s, 249, 0), 0.0);
    for frame in [250, 700, 1249] {
        for ch in 0..2 {
            assert!(
                (at(&s, frame, ch) - 0.25).abs() < 1e-4,
                "frame {frame}: {}",
                at(&s, frame, ch)
            );
        }
    }
    assert_eq!(
        at(&s, 1250, 0),
        0.0,
        "a one-second file ends one second later"
    );
}

#[test]
fn stops_on_the_frame() {
    let dir = media("stop", &[("tone.wav", &[0.5])]);
    let show = "cute: 1
cue_lists: [{id: main, cues: [{type: audio, id: a, file: tone.wav, loop: true}]}]";
    let s = run(
        &dir,
        show,
        &[
            (0.0, Action::Go("main".into())),
            (1.6, Action::Stop("a".into())),
        ],
        2.0,
    );
    assert!(
        (at(&s, 1599, 0) - 0.5).abs() < 1e-4,
        "loops past the file's end"
    );
    assert_eq!(at(&s, 1600, 0), 0.0);
}

#[test]
fn fades_down() {
    let dir = media("fade", &[("tone.wav", &[0.5])]);
    let show = "cute: 1
cue_lists: [{id: main, cues: [
  {type: audio, id: a, file: tone.wav, loop: true},
  {type: fade, id: f, target: a, level: -inf, duration: 0.5, curve: linear, stop_target_when_done: true}]}]";
    let s = run(
        &dir,
        show,
        &[
            (0.0, Action::Start("a".into())),
            (0.5, Action::Start("f".into())),
        ],
        1.5,
    );
    assert!((at(&s, 450, 0) - 0.5).abs() < 1e-3);
    // Halfway through the fade the level is -60 dB.
    let mid = at(&s, 750, 0);
    assert!(mid > 0.0 && mid < 0.01, "{mid}");
    assert_eq!(at(&s, 1001, 0), 0.0);
}

#[test]
fn device_routes_place_output_channels() {
    let dir = media("route", &[("st.wav", &[0.1, 0.2])]);
    let show = "cute: 1
audio:
  outputs: [{id: mains, channels: [L, R]}]
  devices: [{id: desk, routes: {mains: [2, 1]}}]
cue_lists: [{id: main, cues: [{type: audio, id: a, file: st.wav, outputs: {mains: 0}}]}]";
    let s = run(&dir, show, &[(0.0, Action::Go("main".into()))], 0.5);
    assert!(
        (at(&s, 100, 0) - 0.2).abs() < 1e-4,
        "L goes to device channel 2"
    );
    assert!((at(&s, 100, 1) - 0.1).abs() < 1e-4);
}

#[test]
fn missing_media_names_the_cue() {
    let show = load_str(
        "cute: 1\ncue_lists: [{id: main, cues: [{type: audio, id: a, number: 4, file: nope.wav}]}]",
    )
    .unwrap();
    let files = MediaFiles::new(&show, Path::new("/nonexistent/show.yaml"));
    let errors = load_media(&show, &files).unwrap_err();
    // Joined the system's way: /nonexistent\nope.wav on Windows.
    let looked = Path::new("/nonexistent").join("nope.wav");
    assert!(
        errors[0].starts_with(&format!(
            "cue 4: nope.wav not found (looked in {}",
            looked.display()
        )),
        "{errors:?}"
    );
}

#[test]
fn a_chosen_media_folder_stands_for_media_dir() {
    // The show says media/beep.wav; the sound sits in a folder somewhere else.
    let elsewhere = media("folder", &[("beep.wav", &[0.5, 0.5])]);
    let show = load_str(
        "cute: 1\ncue_lists: [{id: main, cues: [{type: audio, id: a, file: media/beep.wav}]}]",
    )
    .unwrap();
    let beside = MediaFiles::new(&show, Path::new("/nonexistent/show.yaml"));
    assert!(load_media(&show, &beside).is_err());
    let files = beside.with_folder(Some(elsewhere.clone()));
    let loaded = load_media(&show, &files).unwrap();
    assert_eq!(loaded.clips["a"].length(), 1.0);
    assert_eq!(
        files.resolve("media/beep.wav").unwrap(),
        elsewhere.join("beep.wav")
    );
}
