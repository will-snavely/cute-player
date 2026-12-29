//! Keeping a sound's pitch while its rate changes (`preserve_pitch`): WSOLA,
//! waveform-similarity overlap-add.
//!
//! The voice's position moves through the file at its rate, as always: that
//! keeps where it is, when it ends and how it loops exactly as without. What's
//! heard is made of short overlapping grains instead, each read from the file
//! at the speed that keeps the pitch (rate 1), each faded in and out (a Hann
//! window; two at a time always add up to one). Every `hop` output frames a
//! new grain starts at the voice's position, nudged by up to a few
//! milliseconds to where the file best matches how the grain before it goes
//! on, so the two join without a beat.
//!
//! At rate 1 nothing of this runs: the voice plays the file directly, exactly
//! as without. It starts with a grain the same as the direct sound, and stops
//! by fading its last grain into the direct sound, so neither way clicks.
//!
//! The buffers are made off the audio thread ([`Stretch::new`]); the mixer
//! only uses them.

use crate::decode::Clip;
use crate::resample::{FIRST, TAPS, kernel};
use crate::stream::{Layout, Ring};

/// Each grain's hop, in seconds; a grain lasts two.
const HOP_SECONDS: f64 = 0.02;
/// How far a new grain may be nudged, either way, in seconds.
const SEEK_SECONDS: f64 = 0.008;
/// How much of the file is compared to find the nudge, in seconds.
const MATCH_SECONDS: f64 = 0.010;
/// The comparison takes every second frame.
const MATCH_STRIDE: isize = 2;

#[derive(Clone, Copy, Default)]
struct Grain {
    /// Where it reads, in file frames.
    pos: f64,
    /// Output frames since it started: its window's place.
    age: usize,
    live: bool,
}

/// A voice's time-stretching state.
pub struct Stretch {
    /// Output frames between grains.
    hop: usize,
    /// Nudge range, in file frames.
    seek: isize,
    grains: [Grain; 3],
    /// Stretching (else the voice plays directly, perhaps fading a last grain out).
    on: bool,
    /// How the grain before goes on (mono, every `MATCH_STRIDE` frames).
    target: Box<[f32]>,
    /// The file around where the new grain may start (mono, every frame).
    around: Box<[f32]>,
}

/// Where a voice reads: the part of the file it plays, and whether it loops.
pub(crate) struct Span<'a> {
    pub clip: &'a Clip,
    pub start: f64,
    pub end: f64,
    pub looped: bool,
    /// For a streamed sound: where its frames are.
    pub stream: Option<Streaming<'a>>,
}

/// A streamed voice's frames: the first in memory, the rest in its ring.
pub(crate) struct Streaming<'a> {
    pub layout: Layout,
    pub ring: Option<&'a Ring>,
    /// Where the voice is, as the ring counts (see [`crate::stream`]), so a
    /// frame near a loop's end or start is placed on the right lap.
    pub place: f64,
}

/// Where a frame's samples are.
enum Loc {
    /// In the clip's samples, at this frame.
    Held(usize),
    /// In the ring, at this place.
    Ring(u64),
}

/// The most channels read through a ring at once (more go a slower way).
const RING_CHANNELS: usize = 8;

impl Span<'_> {
    /// Where file frame `f` is, as the voice plays (looping round, or
    /// nowhere past the end and before the start).
    fn locate(&self, f: isize) -> Option<Loc> {
        let Some(st) = &self.stream else {
            return self.frame(f).map(Loc::Held);
        };
        let Layout { s, e, head } = st.layout;
        if e <= s {
            return None;
        }
        let period = e - s;
        let d = f as i64 - s;
        let (u, r) = if self.looped {
            // The lap that puts it nearest the voice.
            let m = ((st.place - d as f64) / period as f64).round() as i64;
            let u = d + m * period;
            if u < 0 {
                return None;
            }
            (u, u % period)
        } else if d < 0 || d >= period {
            return None;
        } else {
            (d, d)
        };
        if r < head {
            Some(Loc::Held((s - self.clip.offset() as i64 + r) as usize))
        } else {
            Some(Loc::Ring(u as u64))
        }
    }

    /// Whether the frame at `pos` is missing because the disk hasn't caught up.
    pub fn lacks(&self, pos: f64) -> bool {
        match (self.locate(pos.floor() as isize), &self.stream) {
            (Some(Loc::Ring(u)), Some(Streaming { ring: Some(r), .. })) => r.lacks(u),
            _ => false,
        }
    }

    /// The clip frame that file frame `f` is, for a sound held whole.
    fn frame(&self, f: isize) -> Option<usize> {
        let s = self.start.floor() as isize;
        let e = (self.end.ceil() as isize).min(self.clip.frames() as isize);
        if e <= s {
            return None;
        }
        let f = if self.looped {
            s + (f - s).rem_euclid(e - s)
        } else if f < s || f >= e {
            return None;
        } else {
            f
        };
        Some(f as usize)
    }

    /// The channels' average at file frame `f`.
    fn mono(&self, f: isize) -> f32 {
        let channels = self.clip.channels as usize;
        match self.locate(f) {
            Some(Loc::Held(i)) => {
                let frame = &self.clip.samples[i * channels..(i + 1) * channels];
                frame.iter().sum::<f32>() / channels as f32
            }
            Some(Loc::Ring(u)) => self.ring().map_or(0.0, |r| r.mono(u)),
            None => 0.0,
        }
    }

    fn ring(&self) -> Option<&Ring> {
        self.stream.as_ref().and_then(|s| s.ring)
    }

    /// Add `gain` times the sound at file position `pos` (one value per
    /// channel) into `out`, read `step` file frames per output frame
    /// (see [`resample`](crate::resample)).
    pub fn read(&self, pos: f64, step: f64, gain: f32, out: &mut [f32]) {
        let floor = pos.floor();
        let mut weights = [0.0f32; TAPS];
        kernel().weights(pos - floor, step, &mut weights);
        let channels = self.clip.channels as usize;
        let first = floor as isize - FIRST;
        if self.stream.is_none() {
            let s = (self.start.floor() as isize).max(0);
            let e = (self.end.ceil() as isize).min(self.clip.frames() as isize);
            if first >= s && first + TAPS as isize <= e {
                // All inside the sound (nearly always): straight from the samples.
                let at = first as usize * channels;
                let samples = &self.clip.samples[at..at + TAPS * channels];
                accumulate(&weights, samples, channels, gain, out);
                return;
            }
        } else if channels <= RING_CHANNELS {
            // Gathered from memory and the ring, then the same sums.
            let mut samples = [0.0f32; TAPS * RING_CHANNELS];
            let samples = &mut samples[..TAPS * channels];
            for (j, frame) in samples.chunks_exact_mut(channels).enumerate() {
                match self.locate(first + j as isize) {
                    Some(Loc::Held(i)) => {
                        frame.copy_from_slice(&self.clip.samples[i * channels..(i + 1) * channels]);
                    }
                    Some(Loc::Ring(u)) => {
                        if let Some(ring) = self.ring() {
                            ring.copy(u, frame);
                        }
                    }
                    None => {}
                }
            }
            accumulate(&weights, samples, channels, gain, out);
            return;
        }
        for (j, &w) in weights.iter().enumerate() {
            if w == 0.0 {
                continue;
            }
            match self.locate(first + j as isize) {
                Some(Loc::Held(i)) => {
                    let frame = &self.clip.samples[i * channels..(i + 1) * channels];
                    for (o, &s) in out.iter_mut().zip(frame) {
                        *o += gain * w * s;
                    }
                }
                Some(Loc::Ring(u)) => {
                    if let Some(ring) = self.ring() {
                        ring.add(u, gain * w, out);
                    }
                }
                None => {}
            }
        }
    }
}

/// Add `gain` times the weighted sum of `samples` (`TAPS` frames of
/// `channels`) into `out`.
fn accumulate(weights: &[f32; TAPS], samples: &[f32], channels: usize, gain: f32, out: &mut [f32]) {
    match channels {
        1 => {
            let v: f32 = weights.iter().zip(samples).map(|(w, s)| w * s).sum();
            if let Some(o) = out.first_mut() {
                *o += gain * v;
            }
        }
        2 => {
            let (mut l, mut r) = (0.0f32, 0.0f32);
            for (w, [a, b]) in weights.iter().zip(samples.as_chunks::<2>().0) {
                l += w * a;
                r += w * b;
            }
            if let [ol, or, ..] = out {
                *ol += gain * l;
                *or += gain * r;
            }
        }
        _ => {
            for (w, frame) in weights.iter().zip(samples.chunks_exact(channels)) {
                for (o, &s) in out.iter_mut().zip(frame) {
                    *o += gain * w * s;
                }
            }
        }
    }
}

impl Stretch {
    /// The state for a clip at `clip_rate` played out at `out_rate`.
    pub fn new(clip_rate: u32, out_rate: u32) -> Stretch {
        let hop = ((f64::from(out_rate) * HOP_SECONDS).round() as usize).max(8);
        let seek = ((f64::from(clip_rate) * SEEK_SECONDS).round() as isize).max(1);
        let span = ((f64::from(clip_rate) * MATCH_SECONDS).round() as usize).max(8);
        let points = span.div_ceil(MATCH_STRIDE as usize);
        Stretch {
            hop,
            seek,
            grains: [Grain::default(); 3],
            on: false,
            target: vec![0.0; points].into_boxed_slice(),
            around: vec![0.0; 2 * seek as usize + span + 2].into_boxed_slice(),
        }
    }

    /// A grain's weight at `age`: rises over one hop, falls over the next.
    fn window(&self, age: usize) -> f32 {
        let x = age as f64 / self.hop as f64;
        (0.5 - 0.5 * (std::f64::consts::PI * x).cos()) as f32
    }

    /// Whether anything of the stretch is sounding (stretching, or a last grain fading).
    pub fn active(&self) -> bool {
        self.on || self.grains.iter().any(|g| g.live)
    }

    /// Forget the grains (the voice jumped): the next frame starts afresh.
    pub fn reset(&mut self) {
        self.on = false;
        for g in &mut self.grains {
            g.live = false;
        }
    }

    /// One output frame into `frame` (one value per file channel), for a
    /// voice at `pos` playing at `rate` (gliding to `target`). `natural`:
    /// file frames per output frame at rate 1.
    /// Returns false if the voice should play directly (and `frame` is unset).
    pub(crate) fn frame(
        &mut self,
        span: &Span,
        pos: f64,
        (rate, target): (f64, f64),
        natural: f64,
        frame: &mut [f32],
    ) -> bool {
        let steady = rate == 1.0 && target == 1.0;
        if !self.on && !steady && !self.grains.iter().any(|g| g.live) {
            // Starting: one grain at its fullest, the same as the direct sound.
            self.on = true;
            self.grains[0] = Grain {
                pos,
                age: self.hop,
                live: true,
            };
        }
        if self.on {
            let newest = self
                .grains
                .iter()
                .filter(|g| g.live)
                .min_by_key(|g| g.age)
                .copied();
            if let Some(newest) = newest
                && newest.age >= self.hop
            {
                if steady {
                    // Back at rate 1: the last grain fades into the direct sound.
                    self.on = false;
                } else if let Some(free) = self.grains.iter().position(|g| !g.live) {
                    let nudge = self.nudge(span, newest.pos, pos);
                    self.grains[free] = Grain {
                        pos: pos + nudge as f64,
                        age: 0,
                        live: true,
                    };
                }
            }
        }
        if !self.active() {
            return false;
        }

        frame.fill(0.0);
        let mut weight = 0.0;
        for g in self.grains.iter().filter(|g| g.live) {
            let w = self.window(g.age);
            weight += w;
            span.read(g.pos, natural, w, frame);
        }
        if !self.on {
            // Fading out: the direct sound takes what the last grain gives up.
            span.read(pos, natural * rate, (1.0 - weight).max(0.0), frame);
        }
        for g in self.grains.iter_mut().filter(|g| g.live) {
            g.pos += natural;
            g.age += 1;
            if g.age >= 2 * self.hop {
                g.live = false;
            }
        }
        true
    }

    /// How far from `pos` (in file frames) a new grain should start to go on
    /// best from a grain now at `going`: the offset whose stretch of file
    /// looks most like the one after `going` (normalised cross-correlation),
    /// searched every second frame, then the frames either side.
    fn nudge(&mut self, span: &Span, going: f64, pos: f64) -> isize {
        let going = going.round() as isize;
        let base = pos.round() as isize - self.seek;
        for (j, t) in self.target.iter_mut().enumerate() {
            *t = span.mono(going + j as isize * MATCH_STRIDE);
        }
        for (k, a) in self.around.iter_mut().enumerate() {
            *a = span.mono(base + k as isize);
        }
        let score = |d: isize| -> f32 {
            let first = (d + self.seek) as usize;
            let (mut dot, mut energy) = (0.0f32, 1e-9f32);
            for (j, t) in self.target.iter().enumerate() {
                let c = self.around[first + j * MATCH_STRIDE as usize];
                dot += t * c;
                energy += c * c;
            }
            dot / energy.sqrt()
        };
        // Nearer offsets first, so a tie keeps the grain where it is.
        let mut best = (0isize, score(0));
        let consider = |d: isize, best: &mut (isize, f32)| {
            if d.abs() <= self.seek {
                let s = score(d);
                if s > best.1 {
                    *best = (d, s);
                }
            }
        };
        let mut d = 2;
        while d <= self.seek {
            consider(-d, &mut best);
            consider(d, &mut best);
            d += 2;
        }
        let coarse = best.0;
        consider(coarse - 1, &mut best);
        consider(coarse + 1, &mut best);
        best.0
    }
}
