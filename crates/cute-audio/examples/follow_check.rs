//! Does the follower really stay in time? A check against what's actually
//! played, on Windows: two streams on the default device (the second
//! following the first) each tick quietly every half second, the first on
//! the left channel and the second on the right, while a loopback capture
//! records the device's mix. Prints, each second, the gap the sync measures
//! and the gap between the ticks as played.
//!
//! cargo run -p cute-audio --example follow_check -- [seconds]

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cute_audio::Clip;
use cute_audio::mixer::{Command, mixer};
use cute_audio::output::{self, steady_now};
use cute_audio::sync::{ClockSync, Steer};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const LEVEL: f32 = 0.003; // about -50 dB
const EVERY: f64 = 0.5;

fn main() -> Result<(), String> {
    let seconds: f64 = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(40.0);
    let host = cpal::default_host();
    let device = host.default_output_device().ok_or("no output device")?;
    let config = device.default_output_config().map_err(|e| e.to_string())?;
    let (rate, channels) = (config.sample_rate(), config.channels() as usize);
    if channels < 2 {
        return Err("needs a stereo device".into());
    }

    // The loopback recording: (steady time of the callback, samples).
    let recorded: Arc<Mutex<Vec<f32>>> = Arc::new(Mutex::new(Vec::new()));
    let sink = recorded.clone();
    let capture = device
        .build_input_stream(
            config.into(),
            move |data: &[f32], _: &cpal::InputCallbackInfo| {
                sink.lock().unwrap().extend_from_slice(data);
            },
            |e| eprintln!("capture error: {e}"),
            None,
        )
        .map_err(|e| format!("loopback: {e}"))?;
    capture.play().map_err(|e| e.to_string())?;

    let click = Arc::new(Clip {
        rate,
        channels: 1,
        samples: vec![1.0; 48],
    });
    let (main_mix, mut main_tx, main_rx) = mixer(rate, channels);
    let main = output::start(device.clone(), main_mix)?;
    std::thread::sleep(Duration::from_millis(137));
    let (second_mix, mut second_tx, second_rx) = mixer(rate, channels);
    let second = output::start(device, second_mix)?;
    let _keep = (main_rx, second_rx);

    let gains = |channel: usize| -> Box<[f32]> {
        let mut g = vec![0.0; channels];
        g[channel] = LEVEL;
        g.into_boxed_slice()
    };
    let mut sync = ClockSync::new(second.rate);
    let start = Instant::now();
    let mut next_tick = 1.0; // show seconds
    let mut id = 1;
    let (tx, rx) = mpsc::channel::<(f64, Option<f64>, f64)>();
    while start.elapsed().as_secs_f64() < seconds {
        std::thread::sleep(Duration::from_millis(2));
        let heard = main.frame() as f64 / f64::from(rate);
        // Schedule ticks a little ahead on both clocks.
        while next_tick < heard + 0.2 {
            let at = (next_tick * f64::from(rate)) as u64;
            for (tx, ch) in [(&mut main_tx, 0), (&mut second_tx, 1)] {
                let _ = tx.push(Command::Start {
                    id,
                    clip: click.clone(),
                    at,
                    start: 0.0,
                    end: 48.0,
                    looped: false,
                    rate: 1.0,
                    gains: gains(ch),
                    target: gains(ch),
                    stretch: None,
                });
            }
            id += 1;
            next_tick += EVERY;
        }
        let (Some(m), Some(s)) = (main.heard_offset(), second.heard_offset()) else {
            continue;
        };
        match sync.update(steady_now(), m - s) {
            Steer::Jump(frames) => {
                println!(
                    "  {:5.1} s  jump {:+.1} ms",
                    start.elapsed().as_secs_f64(),
                    frames / f64::from(rate) * 1000.0
                );
                second.control.jump(frames);
            }
            Steer::Speed(speed) => second.control.set_speed(speed),
            Steer::Nothing => {}
        }
        let _ = tx.send((heard, sync.gap(), sync.speed()));
    }
    drop(capture);

    // Measured gaps by show second.
    let all: Vec<(f64, Option<f64>, f64)> = rx.try_iter().collect();
    let mut measured: Vec<(f64, Option<f64>)> = Vec::new();
    for &(heard, gap, _) in &all {
        if measured.last().is_none_or(|(h, _)| heard - h >= 0.5) {
            measured.push((heard, gap));
        }
    }
    // Ticks as played: onsets on each channel, paired in order.
    let samples = recorded.lock().unwrap();
    let onsets = |ch: usize| -> Vec<usize> {
        let mut out = Vec::new();
        let mut quiet = 0usize;
        for (i, frame) in samples.chunks(channels).enumerate() {
            if frame[ch].abs() > LEVEL / 2.0 {
                if quiet > (rate as usize) / 10 {
                    out.push(i);
                }
                quiet = 0;
            } else {
                quiet += 1;
            }
        }
        out
    };
    let (left, right) = (onsets(0), onsets(1));
    println!(
        "recorded {:.1} s; {} ticks left, {} right",
        samples.len() as f64 / channels as f64 / f64::from(rate),
        left.len(),
        right.len()
    );
    let mut r = 0;
    let (mut last_played, mut worst_played) = (0.0f64, 0.0f64);
    for (n, &l) in left.iter().enumerate() {
        // The right tick nearest this left one.
        while r + 1 < right.len() && right[r + 1] <= l + (rate as usize) / 4 {
            r += 1;
        }
        let Some(&rt) = right.get(r) else { break };
        let played_gap = (l as f64 - rt as f64) / f64::from(rate) * 1000.0;
        if n == 0 || (played_gap - last_played).abs() > 0.05 {
            let t = l as f64 / f64::from(rate);
            println!(
                "tick {n:3} ({t:5.1} s into the recording): second ahead by {played_gap:+.2} ms as played"
            );
        }
        worst_played = worst_played.max(played_gap.abs());
        last_played = played_gap;
    }
    println!("as played: at most {worst_played:.2} ms apart");
    if let Some(path) = std::env::var_os("FOLLOW_CSV") {
        let mut csv = String::from("kind,time,value_ms,extra\n");
        for &l in &left {
            csv += &format!("left,{:.4},,\n", l as f64 / f64::from(rate));
        }
        for &r in &right {
            csv += &format!("right,{:.4},,\n", r as f64 / f64::from(rate));
        }
        for (heard, gap, speed) in &all {
            csv += &format!(
                "measured,{heard:.4},{},{:.1}\n",
                gap.map_or(String::new(), |g| format!("{:.4}", g * 1000.0)),
                (speed - 1.0) * 1e6
            );
        }
        std::fs::write(path, csv).map_err(|e| e.to_string())?;
    }
    println!("measured by the sync (changes of 0.5 ms or more):");
    let mut last = f64::NAN;
    for (heard, gap) in &measured {
        let Some(g) = gap.map(|g| g * 1000.0) else {
            continue;
        };
        if last.is_nan() || (g - last).abs() >= 0.5 {
            println!("  show {heard:5.1} s  {g:+.2} ms");
            last = g;
        }
    }
    Ok(())
}
