//! Long sounds streamed from disk sound exactly as if they were held whole.

use cute_audio::mixer::{Command, Mixer, Stretch, mixer};
use cute_audio::stream::{Job, Layout, Ring, feed};
use cute_audio::{
    Clip, LoadedMedia, Loading, MediaFiles, decode_sound, load_media, load_media_live,
    load_more_media, load_sound, write_wav,
};
use cute_engine::load_str;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

const RATE: u32 = 1000;

/// A folder with `long.wav` (40 s, over the streaming limit; stereo) and
/// `short.wav` (5 s, mono).
fn media(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cute-stream-test-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let wave = |i: usize, f: f64| (std::f64::consts::TAU * f * i as f64 / f64::from(RATE)).sin();
    let long: Vec<f32> = (0..40 * RATE as usize)
        .flat_map(|i| {
            let l = 0.5 * wave(i, 37.3) + 0.3 * wave(i, 211.7) + 0.0001 * (i % 97) as f64;
            let r = 0.4 * wave(i, 123.9) - 0.2 * wave(i, 7.1);
            [l as f32, r as f32]
        })
        .collect();
    write_wav(&dir.join("long.wav"), RATE, 2, &long).unwrap();
    let short: Vec<f32> = (0..5 * RATE as usize)
        .map(|i| wave(i, 50.0) as f32)
        .collect();
    write_wav(&dir.join("short.wav"), RATE, 1, &short).unwrap();
    dir
}

struct Play {
    start: f64,
    end: Option<f64>,
    looped: bool,
    rate: f64,
    keep_pitch: bool,
}

const PLAIN: Play = Play {
    start: 0.0,
    end: None,
    looped: false,
    rate: 1.0,
    keep_pitch: false,
};

fn start_command(clip: &Arc<Clip>, play: &Play, ring: Option<Arc<Ring>>) -> Command {
    let rate = f64::from(clip.rate);
    let end = play.end.map_or(clip.frames() as f64, |e| e * rate);
    Command::Start {
        id: 1,
        clip: clip.clone(),
        at: 0,
        start: play.start * rate,
        end,
        looped: play.looped,
        rate: play.rate,
        gains: vec![1.0, 0.0, 0.0, 1.0].into_boxed_slice(),
        target: vec![1.0, 0.0, 0.0, 1.0].into_boxed_slice(),
        stretch: play
            .keep_pitch
            .then(|| Box::new(Stretch::new(clip.rate, RATE))),
        ring,
    }
}

/// Render `seconds` in blocks; before each, wait for the ring (if any) to
/// have what the block reads, as playing in real time would.
fn render(mixer: &mut Mixer, ring: Option<&Ring>, seconds: f64, speed: f64) -> Vec<f32> {
    let frames = (seconds * f64::from(RATE)) as usize;
    let mut out = vec![0.0f32; frames * 2];
    for (b, block) in out.chunks_mut(2 * 100).enumerate() {
        if let Some(ring) = ring {
            let needed = (((b + 1) * 100) as f64 * speed) as u64 + 64;
            let waited = Instant::now();
            while !ring.ready(needed) {
                assert!(
                    waited.elapsed() < Duration::from_secs(10),
                    "the feeder stalled"
                );
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        mixer.render(block);
    }
    out
}

/// Play `play` from the sound held whole and streamed; both outputs.
fn both(dir: &Path, play: &Play, seconds: f64) -> (Vec<f32>, Vec<f32>, Arc<Ring>) {
    let path = dir.join("long.wav");
    let whole = Arc::new(decode_sound(&path).unwrap().unwrap());
    let (mut m, mut tx, _rx) = mixer(RATE, 2);
    tx.push(start_command(&whole, play, None)).ok().unwrap();
    let heard_whole = render(&mut m, None, seconds, play.rate);

    let streamed = Arc::new(load_sound(&path, play.start, Some(30.0)).unwrap().unwrap());
    assert!(streamed.stream.is_some(), "a 40 s sound streams");
    assert_eq!(streamed.frames(), whole.frames());
    let rate = f64::from(RATE);
    let layout = Layout::of(
        &streamed,
        play.start * rate,
        play.end.map_or(streamed.frames() as f64, |e| e * rate),
    );
    assert!(layout.streams());
    let ring = Arc::new(Ring::new(2, RATE));
    feed(Job {
        ring: ring.clone(),
        path,
        layout,
        looped: play.looped,
    });
    let (mut m, mut tx, _rx) = mixer(RATE, 2);
    tx.push(start_command(&streamed, play, Some(ring.clone())))
        .ok()
        .unwrap();
    let heard_streamed = render(&mut m, Some(&ring), seconds, play.rate);
    (heard_whole, heard_streamed, ring)
}

fn assert_same(a: &[f32], b: &[f32]) {
    assert_eq!(a.len(), b.len());
    let worst = a
        .iter()
        .zip(b)
        .map(|(x, y)| (x - y).abs())
        .fold(0.0f32, f32::max);
    let first = a.iter().zip(b).position(|(x, y)| (x - y).abs() >= 1e-6);
    assert!(
        worst < 1e-6,
        "streamed differs by {worst}, first at frame {:?}",
        first.map(|i| i / 2)
    );
    assert!(a.iter().any(|s| s.abs() > 0.1), "something plays");
}

#[test]
fn a_streamed_sound_plays_as_if_held_whole() {
    let dir = media("plain");
    let (whole, streamed, ring) = both(&dir, &PLAIN, 41.0);
    assert_same(&whole, &streamed);
    assert_eq!(ring.missed(), 0);
    assert!(ring.ended());
    // It ends where the sound does.
    assert!(streamed[2 * 40_100..].iter().all(|s| *s == 0.0));
}

#[test]
fn a_streamed_sound_from_a_later_start_faster_and_keeping_pitch() {
    let dir = media("start");
    for keep_pitch in [false, true] {
        let play = Play {
            start: 7.25,
            rate: 1.5,
            keep_pitch,
            ..PLAIN
        };
        let (whole, streamed, ring) = both(&dir, &play, 20.0);
        assert_same(&whole, &streamed);
        assert_eq!(ring.missed(), 0, "keep pitch {keep_pitch}");
    }
}

#[test]
fn a_streamed_loop_goes_round_and_round() {
    let dir = media("loop");
    let play = Play {
        start: 2.0,
        end: Some(13.5),
        looped: true,
        ..PLAIN
    };
    // Three laps and a bit.
    let (whole, streamed, ring) = both(&dir, &play, 37.0);
    assert_same(&whole, &streamed);
    assert_eq!(ring.missed(), 0);
    assert!(!ring.ended(), "a loop goes on");
    // Faster and keeping pitch, its grains reading across the wrap.
    let play = Play {
        rate: 1.3,
        keep_pitch: true,
        ..play
    };
    let (whole, streamed, ring) = both(&dir, &play, 30.0);
    assert_same(&whole, &streamed);
    assert_eq!(ring.missed(), 0);
}

#[test]
fn what_the_disk_hasnt_delivered_plays_as_silence_and_is_counted() {
    let dir = media("starved");
    let path = dir.join("long.wav");
    let streamed = Arc::new(load_sound(&path, 0.0, Some(30.0)).unwrap().unwrap());
    // A ring nobody fills.
    let ring = Arc::new(Ring::new(2, RATE));
    let (mut m, mut tx, _rx) = mixer(RATE, 2);
    tx.push(start_command(&streamed, &PLAIN, Some(ring.clone())))
        .ok()
        .unwrap();
    let out = render(&mut m, None, 6.0, 1.0);
    // The first 4 s are in memory and play; then silence, counted.
    assert!(out[..2 * 3900].iter().any(|s| s.abs() > 0.1));
    assert!(out[2 * 4100..].iter().all(|s| *s == 0.0));
    let missed = ring.missed();
    assert!((1900..=2100).contains(&missed), "missed {missed}");
}

#[test]
fn live_loading_streams_only_long_sounds() {
    let dir = media("load");
    let show = load_str(
        "cute: 1
cue_lists: [{id: main, cues: [
  {type: audio, id: a, file: long.wav},
  {type: audio, id: b, file: long.wav, start: 10},
  {type: audio, id: c, file: short.wav}]}]",
    )
    .unwrap();
    let files = MediaFiles::new(&show, &dir.join("show.yaml"));
    let live = load_media_live(&show, &files).unwrap();
    let (a, b, c) = (&live.clips["a"], &live.clips["b"], &live.clips["c"]);
    assert_eq!(a.stream.as_ref().map(|s| s.offset), Some(0));
    assert_eq!(b.stream.as_ref().map(|s| s.offset), Some(10_000));
    assert_eq!((a.held(), a.length()), (4000, 40.0));
    assert!(c.stream.is_none());
    assert_eq!(c.held(), 5000);
    // The limit can be set: over 3 s, the short one streams too; at
    // infinity nothing does.
    let low = load_more_media(&show, &files, &LoadedMedia::default(), Loading::Stream(3.0));
    let low = low.unwrap();
    assert_eq!(low.clips["c"].stream.as_ref().map(|s| s.frames), Some(5000));
    assert_eq!(low.clips["c"].held(), 4000);
    let never = Loading::Stream(f64::INFINITY);
    let never = load_more_media(&show, &files, &LoadedMedia::default(), never).unwrap();
    assert!(never.clips.values().all(|c| c.stream.is_none()));
    // Rendering loads everything whole.
    let whole = load_media(&show, &files).unwrap();
    assert!(whole.clips.values().all(|c| c.stream.is_none()));
    assert!(Arc::ptr_eq(&whole.clips["a"], &whole.clips["b"]));
}
