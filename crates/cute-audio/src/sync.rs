//! Keeping a second interface in time with the main one.
//!
//! Every sound device runs on its own crystal, so two of them drift apart
//! (tens of parts per million: a few milliseconds a minute), and they start
//! at different moments. The main interface's clock is the show's; another
//! interface's mixer follows it. [`ClockSync`] watches how far the follower
//! is ahead (as heard, so the devices' different latencies count) and
//! steers it: a big gap (as when it starts) is jumped, small ones are
//! trimmed by running the follower a touch faster or slower, and once in
//! time it learns the drift.
//!
//! Measurements come from the audio callbacks' timing, which wobbles: a late
//! callback looks like a jump of a millisecond or two for one buffer. A
//! change that big is believed only once it has lasted (a stream that
//! really skipped, as on an underrun).

/// What to do to the follower's clock.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Steer {
    Nothing,
    /// Jump this many of the follower's frames (negative: back).
    Jump(f64),
    /// Run at this speed (clock frames per output frame).
    Speed(f64),
}

/// Gaps bigger than this are jumped (the sound skips) rather than trimmed.
pub const JUMP_OVER: f64 = 0.02;
/// The most the speed is trimmed: 0.2% is about 3.5 cents, below hearing.
pub const MAX_TRIM: f64 = 0.002;
/// How long after the first measurement to wait: streams wobble as they start.
const START: f64 = 0.3;
/// How long after a jump measurements are ignored (the jump takes a buffer or two).
const SETTLE: f64 = 0.25;
/// How long measurements are smoothed over, seconds.
const SMOOTHING: f64 = 0.3;
/// A measurement this far from the smoothed gap is a wobble...
const OUTLIER: f64 = 0.0025;
/// ...unless it lasts this long: then the gap has really changed.
const PERSIST: f64 = 0.1;
/// The drift is learned only while the gap is smaller than this.
const LOCKED: f64 = 0.001;
/// How often the speed is set, seconds.
const EVERY: f64 = 0.1;
/// Speed trim per second of gap: a 1 ms gap is closed at 0.03%.
const KP: f64 = 0.3;
/// Learning the drift: with KP, critically damped.
const KI: f64 = 0.0225;

#[derive(Debug, Clone)]
pub struct ClockSync {
    rate: f64,
    started: Option<f64>,
    smoothed: Option<f64>,
    last: Option<f64>,
    outlier_since: Option<f64>,
    integral: f64,
    last_speed: Option<f64>,
    settle_until: f64,
    speed: f64,
    jumps: u32,
}

impl ClockSync {
    /// For a follower whose clock runs at `rate` frames a second.
    pub fn new(rate: u32) -> ClockSync {
        ClockSync {
            rate: f64::from(rate),
            started: None,
            smoothed: None,
            last: None,
            outlier_since: None,
            integral: 0.0,
            last_speed: None,
            settle_until: f64::NEG_INFINITY,
            speed: 1.0,
            jumps: 0,
        }
    }

    /// The gap, smoothed: seconds the follower is ahead (negative: behind).
    pub fn gap(&self) -> Option<f64> {
        self.smoothed
    }

    /// The speed it runs at now.
    pub fn speed(&self) -> f64 {
        self.speed
    }

    /// How many times it has jumped.
    pub fn jumps(&self) -> u32 {
        self.jumps
    }

    /// A measurement at `now` (seconds, a steady clock): the follower is
    /// `ahead` seconds ahead of the main interface, as heard.
    pub fn update(&mut self, now: f64, ahead: f64) -> Steer {
        if !ahead.is_finite() {
            return Steer::Nothing;
        }
        let started = *self.started.get_or_insert(now);
        if now < started + START || now < self.settle_until {
            return Steer::Nothing;
        }
        if let Some(s) = self.smoothed {
            if (ahead - s).abs() > OUTLIER {
                let since = *self.outlier_since.get_or_insert(now);
                if now - since < PERSIST {
                    return Steer::Nothing;
                }
                // It has lasted: the gap has changed. Start again from here.
                self.smoothed = None;
                self.last = None;
            }
            self.outlier_since = None;
        }
        let dt = self.last.map_or(0.0, |l| (now - l).max(0.0));
        self.last = Some(now);
        let smoothed = match self.smoothed {
            None => ahead,
            Some(s) => s + (ahead - s) * (1.0 - (-dt / SMOOTHING).exp()),
        };
        self.smoothed = Some(smoothed);
        if smoothed.abs() > JUMP_OVER {
            self.smoothed = None;
            self.last = None;
            self.settle_until = now + SETTLE;
            self.jumps += 1;
            return Steer::Jump(-smoothed * self.rate);
        }
        if self.last_speed.is_some_and(|l| now - l < EVERY) {
            return Steer::Nothing;
        }
        let since = self.last_speed.map_or(0.0, |l| now - l);
        self.last_speed = Some(now);
        if smoothed.abs() < LOCKED {
            self.integral = (self.integral + smoothed * since).clamp(-MAX_TRIM / KI, MAX_TRIM / KI);
        }
        let speed = 1.0 - (KP * smoothed + KI * self.integral).clamp(-MAX_TRIM, MAX_TRIM);
        if speed == self.speed {
            return Steer::Nothing;
        }
        self.speed = speed;
        Steer::Speed(speed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Sim {
        ppm: f64,
        start_gap: f64,
        /// Up to this much noise on every measurement.
        jitter: f64,
        /// A late callback: this much extra on one measurement in 250 (every half second).
        spikes: f64,
        /// The follower really skips: (when, by how much).
        glitch: Option<(f64, f64)>,
        seconds: f64,
    }

    impl Default for Sim {
        fn default() -> Sim {
            Sim {
                ppm: 0.0,
                start_gap: 0.0,
                jitter: 0.0003,
                spikes: 0.0,
                glitch: None,
                seconds: 60.0,
            }
        }
    }

    /// The true gaps every tenth of a second, and the sync.
    fn simulate(sim: Sim) -> (Vec<f64>, ClockSync) {
        let rate = 48_000u32;
        let mut sync = ClockSync::new(rate);
        let mut gap = sim.start_gap;
        let mut speed = 1.0;
        let mut noise = 12345u64;
        let mut gaps = Vec::new();
        let dt = 0.002;
        let steps = (sim.seconds / dt) as usize;
        for i in 0..steps {
            let now = i as f64 * dt;
            // The follower's clock gains (speed * (1 + ppm) - 1) * dt on the main one.
            gap += (speed * (1.0 + sim.ppm * 1e-6) - 1.0) * dt;
            if let Some((at, by)) = sim.glitch
                && (now - at).abs() < dt / 2.0
            {
                gap += by;
            }
            noise = noise
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let mut n = ((noise >> 33) as f64 / (1u64 << 31) as f64 * 2.0 - 1.0) * sim.jitter;
            if i % 250 == 7 {
                n += sim.spikes;
            }
            match sync.update(now, gap + n) {
                Steer::Jump(frames) => gap += frames / f64::from(rate),
                Steer::Speed(s) => speed = s,
                Steer::Nothing => {}
            }
            if i % 50 == 0 {
                gaps.push(gap);
            }
        }
        (gaps, sync)
    }

    /// The largest gap from `from` seconds on.
    fn worst(gaps: &[f64], from: f64) -> f64 {
        gaps[(from * 10.0) as usize..]
            .iter()
            .fold(0.0, |w: f64, g| w.max(g.abs()))
    }

    #[test]
    fn jumps_the_start_then_trims_the_drift() {
        let (gaps, sync) = simulate(Sim {
            ppm: 80.0,
            start_gap: -0.137,
            seconds: 120.0,
            ..Sim::default()
        });
        assert_eq!(sync.jumps(), 1, "only the start is jumped");
        assert!(gaps[2].abs() > 0.1, "it waits for the streams to settle");
        assert!(worst(&gaps, 1.0) < 0.002, "jumped straight after");
        assert!(worst(&gaps, 20.0) < 0.0003);
        // It has learned the drift: 80 ppm fast, so it runs 80 ppm slow.
        assert!(
            ((1.0 - sync.speed()) * 1e6 - 80.0).abs() < 10.0,
            "{}",
            sync.speed()
        );
    }

    #[test]
    fn small_gaps_are_trimmed_not_jumped() {
        let (gaps, sync) = simulate(Sim {
            ppm: -150.0,
            start_gap: 0.012,
            ..Sim::default()
        });
        assert_eq!(sync.jumps(), 0);
        assert!(worst(&gaps, 25.0) < 0.0005, "{gaps:?}");
        // 150 ppm slow, so it runs 150 ppm fast.
        assert!(
            ((sync.speed() - 1.0) * 1e6 - 150.0).abs() < 20.0,
            "{}",
            sync.speed()
        );
    }

    #[test]
    fn late_callbacks_are_ignored() {
        let (gaps, sync) = simulate(Sim {
            spikes: 0.004,
            ..Sim::default()
        });
        assert_eq!(sync.jumps(), 0);
        assert!(worst(&gaps, 0.0) < 0.0001, "{gaps:?}");
        assert!((sync.speed() - 1.0).abs() < 2e-5, "{}", sync.speed());
    }

    #[test]
    fn a_real_skip_is_trimmed_back_without_overshoot() {
        let (gaps, sync) = simulate(Sim {
            ppm: 40.0,
            glitch: Some((30.0, -0.006)),
            spikes: 0.002,
            seconds: 70.0,
            ..Sim::default()
        });
        assert_eq!(sync.jumps(), 0);
        assert!(worst(&gaps, 20.0) < 0.0065);
        assert!(worst(&gaps, 45.0) < 0.0003, "{:?}", &gaps[300..]);
        // Coming back from 6 ms behind, it doesn't swing far past.
        let past = gaps[300..].iter().fold(0.0f64, |m, &g| m.max(g));
        assert!(past < 0.0005, "overshot by {past}");
    }
}
