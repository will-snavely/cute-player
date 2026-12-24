//! A show rendered to samples: what is heard, and exactly when.

use cute_audio::render::{Action, render};
use cute_audio::{MediaFiles, decode_file, load_media, write_wav};
use cute_engine::load_str;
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
    assert!(
        errors[0].starts_with("cue 4: nope.wav not found (looked in /nonexistent/nope.wav"),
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
