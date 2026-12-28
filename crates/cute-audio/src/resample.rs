//! Reading a sound between its samples: windowed-sinc interpolation.
//!
//! A voice rarely sits exactly on a file frame: the file's sample rate may
//! not be the device's, and the cue's rate moves it at another speed. Each
//! output sample is made from the 32 file frames around the position, each
//! weighted by a sinc (the ideal band-limited interpolator) shaped by a
//! Kaiser window. The weights come from a table of 512 fractional
//! positions, blended between the two nearest.
//!
//! Read faster than the output plays (a higher rate, or a file at a higher
//! sample rate than the device), the sound holds frequencies the output
//! can't, which would fold back down as harsh aliasing: there the sinc is
//! narrowed (a lower cutoff) to take them out first. At a whole frame the
//! full-band weights are 1 there and 0 elsewhere, so a sound played at its
//! own speed and sample rate comes through untouched.
//!
//! The tables are made once ([`kernel`], called off the audio thread when a
//! mixer is made); the audio thread only reads them.

use std::sync::OnceLock;

/// File frames each output sample is made from.
pub const TAPS: usize = 32;
/// Of those, how many come before the position.
const BEFORE: usize = TAPS / 2 - 1;
/// Fractional positions in a table.
const PHASES: usize = 512;
/// Kaiser window shape: about 75 dB of stopband.
const BETA: f64 = 7.5;
/// The cutoffs (of the output's Nyquist frequency, as file frames per output
/// frame grows) that tables are made for, highest first.
const CUTOFFS: [f64; 8] = [1.0, 0.9, 0.8, 0.7, 0.6, 0.5, 0.4, 0.3];
/// Reading this little faster than the output keeps the full band (the few
/// frequencies folded back are far above hearing): so a following mixer,
/// steered a touch fast, doesn't filter what it plays.
const SLACK: f64 = 1.02;

pub struct Kernel {
    /// For each cutoff, `PHASES + 1` rows of `TAPS` weights.
    tables: Vec<Box<[f32]>>,
}

/// The tables, made the first time they're asked for.
pub fn kernel() -> &'static Kernel {
    static KERNEL: OnceLock<Kernel> = OnceLock::new();
    KERNEL.get_or_init(Kernel::new)
}

/// The zeroth modified Bessel function of the first kind, by its series.
fn bessel_i0(x: f64) -> f64 {
    let (mut sum, mut term, mut k) = (1.0, 1.0, 1.0);
    while term > sum * 1e-12 {
        term *= (x / (2.0 * k)) * (x / (2.0 * k));
        sum += term;
        k += 1.0;
    }
    sum
}

impl Kernel {
    fn new() -> Kernel {
        let half = (TAPS / 2) as f64;
        let i0_beta = bessel_i0(BETA);
        let tables = CUTOFFS
            .iter()
            .map(|&cutoff| {
                let mut rows = vec![0.0f32; (PHASES + 1) * TAPS];
                for p in 0..=PHASES {
                    let frac = p as f64 / PHASES as f64;
                    let row = &mut rows[p * TAPS..(p + 1) * TAPS];
                    let mut weights = [0.0f64; TAPS];
                    for (j, w) in weights.iter_mut().enumerate() {
                        // How far this tap's frame is from the position.
                        let d = j as f64 - BEFORE as f64 - frac;
                        let t = d / half;
                        if t.abs() >= 1.0 {
                            continue;
                        }
                        let x = std::f64::consts::PI * cutoff * d;
                        // Exactly nothing where the sinc crosses zero (sin(pi k) is not quite 0).
                        let sinc = if x == 0.0 {
                            1.0
                        } else if (cutoff * d).fract() == 0.0 {
                            0.0
                        } else {
                            x.sin() / x
                        };
                        let window = bessel_i0(BETA * (1.0 - t * t).sqrt()) / i0_beta;
                        *w = cutoff * sinc * window;
                    }
                    // Each row passes a steady signal unchanged.
                    let sum: f64 = weights.iter().sum();
                    for (r, w) in row.iter_mut().zip(weights) {
                        *r = (w / sum) as f32;
                    }
                }
                rows.into_boxed_slice()
            })
            .collect();
        Kernel { tables }
    }

    /// The weights for frames `floor(pos) - 15 ..= floor(pos) + 16`, for a
    /// position `frac` past a frame, read `step` file frames per output frame.
    pub fn weights(&self, frac: f64, step: f64, out: &mut [f32; TAPS]) {
        let step = step.abs();
        let table = CUTOFFS
            .iter()
            .position(|&c| c * step <= SLACK)
            .unwrap_or(CUTOFFS.len() - 1);
        let rows = &self.tables[table];
        let at = frac.clamp(0.0, 1.0) * PHASES as f64;
        let p = (at.floor() as usize).min(PHASES - 1);
        let t = (at - p as f64) as f32;
        let (a, b) = (&rows[p * TAPS..], &rows[(p + 1) * TAPS..]);
        for (j, w) in out.iter_mut().enumerate() {
            *w = if t == 0.0 {
                a[j]
            } else {
                a[j] + (b[j] - a[j]) * t
            };
        }
    }
}

/// The frames the weights apply to start this many before `floor(pos)`.
pub const FIRST: isize = BEFORE as isize;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_frames_come_through_untouched() {
        let mut w = [0.0; TAPS];
        kernel().weights(0.0, 1.0, &mut w);
        let mut expect = [0.0; TAPS];
        expect[BEFORE] = 1.0;
        assert_eq!(w, expect);
    }

    #[test]
    fn every_position_keeps_the_level() {
        let mut w = [0.0; TAPS];
        for step in [0.5, 1.0, 1.5, 3.0, 10.0] {
            for i in 0..=100 {
                kernel().weights(f64::from(i) / 100.0, step, &mut w);
                let sum: f32 = w.iter().sum();
                assert!((sum - 1.0).abs() < 1e-5, "{step} {i}: {sum}");
            }
        }
    }

    #[test]
    fn halfway_is_symmetric() {
        let mut w = [0.0; TAPS];
        kernel().weights(0.5, 1.0, &mut w);
        // Frames -15..=16 around the position: tap j mirrors tap 31 - j.
        for j in 0..TAPS / 2 {
            assert!((w[j] - w[TAPS - 1 - j]).abs() < 1e-6, "{w:?}");
        }
    }
}
