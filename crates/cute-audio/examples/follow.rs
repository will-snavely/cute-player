//! Keeping a second stream in time with the first, on real hardware.
//!
//! Opens two streams (both on the default device, or on the two named) and
//! plays silence, steering the second to follow the first; prints the gap
//! and speed trim each second.
//!
//! cargo run -p cute-audio --example follow -- [seconds] [main device] [second device]

use cute_audio::mixer::mixer;
use cute_audio::output::{self, Output, steady_now};
use cute_audio::sync::{ClockSync, Steer};
use std::time::{Duration, Instant};

fn open(name: Option<&str>) -> Result<(Output, impl Sized), String> {
    let (device, rate, channels) = output::open_device(name)?;
    let (mix, commands, garbage) = mixer(rate, channels);
    Ok((output::start(device, mix)?, (commands, garbage)))
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let seconds: f64 = args.first().and_then(|s| s.parse().ok()).unwrap_or(20.0);
    let (main, _keep_main) = open(args.get(1).map(String::as_str))?;
    std::thread::sleep(Duration::from_millis(137)); // start later, as a second interface would
    let (second, _keep_second) = open(args.get(2).map(String::as_str))?;
    println!(
        "main: {} ({} Hz) · second: {} ({} Hz)",
        main.name, main.rate, second.name, second.rate
    );
    let mut sync = ClockSync::new(second.rate);
    let start = Instant::now();
    let mut next_print = 0.0;
    let mut raw = Vec::new();
    let verbose = std::env::var_os("FOLLOW_VERBOSE").is_some();
    let (mut last_m, mut last_s) = (f64::NAN, f64::NAN);
    while start.elapsed().as_secs_f64() < seconds {
        std::thread::sleep(Duration::from_millis(2));
        let (Some(m), Some(s)) = (main.heard_offset(), second.heard_offset()) else {
            continue;
        };
        if verbose && ((m - last_m).abs() > 0.001 || (s - last_s).abs() > 0.001) {
            println!(
                "  {:6.3} s  main offset step {:+.2} ms (latency {:.2} ms)  second step {:+.2} ms (latency {:.2} ms)",
                start.elapsed().as_secs_f64(),
                (m - last_m) * 1000.0,
                main.latency() * 1000.0,
                (s - last_s) * 1000.0,
                second.latency() * 1000.0
            );
        }
        (last_m, last_s) = (m, s);
        let ahead = m - s;
        raw.push(ahead);
        match sync.update(steady_now(), ahead) {
            Steer::Jump(frames) => {
                println!("  jump {:+.1} ms", frames / f64::from(second.rate) * 1000.0);
                second.control.jump(frames);
            }
            Steer::Speed(speed) => second.control.set_speed(speed),
            Steer::Nothing => {}
        }
        let t = start.elapsed().as_secs_f64();
        if t >= next_print {
            next_print += 1.0;
            let spread = if raw.is_empty() {
                0.0
            } else {
                let mean = raw.iter().sum::<f64>() / raw.len() as f64;
                (raw.iter().map(|r| (r - mean).powi(2)).sum::<f64>() / raw.len() as f64).sqrt()
            };
            println!(
                "{t:5.1} s  gap {:>8}  raw spread {:.2} ms  trim {:+.0} ppm  jumps {}",
                sync.gap()
                    .map_or("-".to_string(), |g| format!("{:+.2} ms", g * 1000.0)),
                spread * 1000.0,
                (sync.speed() - 1.0) * 1e6,
                sync.jumps()
            );
            raw.clear();
        }
    }
    Ok(())
}
