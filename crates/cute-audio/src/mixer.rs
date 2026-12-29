//! The mixer: runs on the audio thread, so it never blocks or allocates.
//!
//! Commands come in over a lock-free queue. Start, stop, pause and resume
//! happen on the exact output frame they name. Gain and rate changes glide
//! from the current value to the target, arriving at the frame they name, so
//! level changes never click. What the mixer is done with (clips, gain
//! tables) goes back over a second queue, to be freed off the audio thread.
//!
//! Frames are counted on the mixer's clock, which normally advances one per
//! output frame. A mixer following another device's clock is steered through
//! its [`ClockControl`]: run a touch faster or slower (and its sounds with
//! it), or jump.

use crate::decode::Clip;
use crate::stream::{BEHIND, Layout, Ring};
pub use crate::stretch::Stretch;
use crate::stretch::{Span, Streaming};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

pub type VoiceId = u64;

/// Gains are a table of linear gains: `[output channel * clip channels + file channel]`.
pub type Gains = Box<[f32]>;

pub enum Command {
    Start {
        id: VoiceId,
        clip: Arc<Clip>,
        /// Output frame to start on.
        at: u64,
        /// Where to play, in file frames.
        start: f64,
        end: f64,
        looped: bool,
        rate: f64,
        gains: Gains,
        /// A second copy of `gains` (the mixer can't allocate one).
        target: Gains,
        /// Keep the pitch when the rate isn't 1 (`preserve_pitch`): the
        /// stretch's state, made for this clip and the mixer's rate.
        stretch: Option<Box<Stretch>>,
        /// A streamed sound's ring (see [`crate::stream`]).
        ring: Option<Arc<Ring>>,
    },
    /// Glide to these gains, arriving at frame `at`.
    Gains {
        id: VoiceId,
        at: u64,
        gains: Gains,
    },
    /// Glide to this rate, arriving at frame `at`.
    Rate {
        id: VoiceId,
        at: u64,
        rate: f64,
    },
    Pause {
        id: VoiceId,
        at: u64,
    },
    Resume {
        id: VoiceId,
        at: u64,
    },
    Stop {
        id: VoiceId,
        at: u64,
    },
}

impl Command {
    fn at(&self) -> u64 {
        match self {
            Command::Start { at, .. }
            | Command::Gains { at, .. }
            | Command::Rate { at, .. }
            | Command::Pause { at, .. }
            | Command::Resume { at, .. }
            | Command::Stop { at, .. } => *at,
        }
    }

    /// Glides apply as soon as they arrive; the rest wait for their frame.
    fn waits(&self) -> bool {
        !matches!(self, Command::Gains { .. } | Command::Rate { .. })
    }
}

/// What the mixer hands back to be freed.
pub enum Garbage {
    Clip(Arc<Clip>),
    Gains(Gains),
    Stretch(Box<Stretch>),
    Ring(Arc<Ring>),
    Command(Command),
}

struct Voice {
    id: VoiceId,
    clip: Arc<Clip>,
    pos: f64,
    start: f64,
    end: f64,
    looped: bool,
    gains: Gains,
    target: Gains,
    /// Clock frame the gains arrive at their target; `gliding` until then.
    gains_until: f64,
    gliding: bool,
    rate: f64,
    rate_target: f64,
    rate_until: f64,
    stretch: Option<Box<Stretch>>,
    /// A streamed sound's layout and ring.
    layout: Option<Layout>,
    ring: Option<Arc<Ring>>,
    /// Loops played (to place a streamed sound's frames).
    lap: u64,
    paused: bool,
    done: bool,
}

/// The most file channels a voice mixes (any more are left out).
const MAX_CHANNELS: usize = 64;

pub const MAX_VOICES: usize = 256;
const MAX_PENDING: usize = 4096;

/// Steers a mixer's clock from another thread, without locks.
#[derive(Debug)]
pub struct ClockControl {
    /// Clock frames per output frame (f64 bits).
    speed: AtomicU64,
    /// Total clock frames jumped (f64 bits); the mixer applies what's new.
    shift: AtomicU64,
}

impl Default for ClockControl {
    fn default() -> ClockControl {
        ClockControl {
            speed: AtomicU64::new(1f64.to_bits()),
            shift: AtomicU64::new(0f64.to_bits()),
        }
    }
}

impl ClockControl {
    /// Advance the clock (and every sound) `speed` frames per output frame.
    pub fn set_speed(&self, speed: f64) {
        self.speed.store(speed.to_bits(), Ordering::Release);
    }

    pub fn speed(&self) -> f64 {
        f64::from_bits(self.speed.load(Ordering::Acquire))
    }

    /// Jump the clock, and every playing sound, `frames` ahead (or back).
    /// For one steering thread at a time.
    pub fn jump(&self, frames: f64) {
        let total = self.shift() + frames;
        self.shift.store(total.to_bits(), Ordering::Release);
    }

    fn shift(&self) -> f64 {
        f64::from_bits(self.shift.load(Ordering::Acquire))
    }
}

pub struct Mixer {
    pub rate: u32,
    pub channels: usize,
    /// Output frames rendered so far.
    pub frame: u64,
    /// The clock: where commands' frames are counted. The same as `frame`
    /// unless steered.
    clock: f64,
    pub control: Arc<ClockControl>,
    shifted: f64,
    voices: Vec<Voice>,
    pending: Vec<Command>,
    commands: rtrb::Consumer<Command>,
    garbage: rtrb::Producer<Garbage>,
}

/// A mixer and the two ends the control side keeps.
pub fn mixer(
    rate: u32,
    channels: usize,
) -> (Mixer, rtrb::Producer<Command>, rtrb::Consumer<Garbage>) {
    // Make the interpolation tables now, not on the audio thread.
    crate::resample::kernel();
    let (to_mixer, commands) = rtrb::RingBuffer::new(MAX_PENDING);
    let (garbage, from_mixer) = rtrb::RingBuffer::new(MAX_PENDING * 2);
    let mixer = Mixer {
        rate,
        channels,
        frame: 0,
        clock: 0.0,
        control: Arc::new(ClockControl::default()),
        shifted: 0.0,
        voices: Vec::with_capacity(MAX_VOICES),
        pending: Vec::with_capacity(MAX_PENDING),
        commands,
        garbage,
    };
    (mixer, to_mixer, from_mixer)
}

impl Mixer {
    /// The clock: the frame the next output frame plays at.
    pub fn clock(&self) -> f64 {
        self.clock
    }

    /// Make any jump asked for through [`ClockControl::jump`] (rendering does it first).
    pub fn take_jump(&mut self) {
        let shift = self.control.shift();
        if shift != self.shifted {
            let by = shift - self.shifted;
            self.shifted = shift;
            self.clock += by;
            for voice in &mut self.voices {
                if !voice.done && !voice.paused {
                    voice.step(by, self.rate);
                    if let Some(stretch) = &mut voice.stretch {
                        stretch.reset();
                    }
                }
            }
        }
    }

    /// Fill `out` (interleaved, `channels` wide) with the next frames.
    pub fn render(&mut self, out: &mut [f32]) {
        self.take_jump();
        let speed = self.control.speed();
        while let Ok(command) = self.commands.pop() {
            if !command.waits() || self.pending.len() == self.pending.capacity() {
                let now = self.clock;
                self.apply(command, now);
            } else {
                let at = command.at();
                let i = self.pending.partition_point(|c| c.at() <= at);
                self.pending.insert(i, command);
            }
        }
        out.fill(0.0);
        let channels = self.channels.max(1);
        let frames = out.len() / channels;
        for i in 0..frames {
            let now = self.clock;
            while self.pending.first().is_some_and(|c| c.at() as f64 <= now) {
                let command = self.pending.remove(0);
                self.apply(command, now);
            }
            let frame = &mut out[i * channels..(i + 1) * channels];
            for voice in &mut self.voices {
                voice.mix(frame, now, speed, self.rate);
            }
            self.clock += speed;
        }
        self.frame += frames as u64;
        let mut i = 0;
        while i < self.voices.len() {
            if self.voices[i].done {
                let voice = self.voices.swap_remove(i);
                self.discard(Garbage::Clip(voice.clip));
                self.discard(Garbage::Gains(voice.gains));
                self.discard(Garbage::Gains(voice.target));
                if let Some(stretch) = voice.stretch {
                    self.discard(Garbage::Stretch(stretch));
                }
                if let Some(ring) = voice.ring {
                    self.discard(Garbage::Ring(ring));
                }
            } else {
                i += 1;
            }
        }
    }

    pub fn playing(&self) -> usize {
        self.voices.iter().filter(|v| !v.done && !v.paused).count()
    }

    fn discard(&mut self, item: Garbage) {
        // If the queue is full the item is dropped here, which may free memory
        // on the audio thread: better than leaking. The queue is large.
        let _ = self.garbage.push(item);
    }

    fn voice(&mut self, id: VoiceId) -> Option<&mut Voice> {
        self.voices.iter_mut().find(|v| v.id == id && !v.done)
    }

    fn apply(&mut self, command: Command, now: f64) {
        match command {
            Command::Start {
                id,
                clip,
                start,
                end,
                looped,
                rate,
                gains,
                target,
                stretch,
                ring,
                ..
            } => {
                if self.voices.len() == self.voices.capacity() {
                    self.discard(Garbage::Clip(clip));
                    self.discard(Garbage::Gains(gains));
                    self.discard(Garbage::Gains(target));
                    if let Some(stretch) = stretch {
                        self.discard(Garbage::Stretch(stretch));
                    }
                    if let Some(ring) = ring {
                        self.discard(Garbage::Ring(ring));
                    }
                    return;
                }
                let end = end.min(clip.frames() as f64);
                let layout = clip.stream.as_ref().map(|_| Layout::of(&clip, start, end));
                self.voices.push(Voice {
                    id,
                    clip,
                    pos: start,
                    start,
                    end,
                    looped,
                    gains,
                    target,
                    gains_until: now,
                    gliding: false,
                    rate,
                    rate_target: rate,
                    rate_until: now,
                    stretch,
                    layout,
                    ring,
                    lap: 0,
                    paused: false,
                    done: start >= end,
                });
            }
            Command::Gains { id, at, gains } => match self.voice(id) {
                Some(voice) if voice.target.len() == gains.len() => {
                    let old = std::mem::replace(&mut voice.target, gains);
                    voice.gains_until = (at as f64).max(now + 1.0);
                    voice.gliding = true;
                    self.discard(Garbage::Gains(old));
                }
                _ => self.discard(Garbage::Gains(gains)),
            },
            Command::Rate { id, at, rate } => {
                if let Some(voice) = self.voice(id) {
                    voice.rate_target = rate;
                    voice.rate_until = (at as f64).max(now + 1.0);
                }
            }
            Command::Pause { id, .. } => {
                if let Some(voice) = self.voice(id) {
                    voice.paused = true;
                }
            }
            Command::Resume { id, .. } => {
                if let Some(voice) = self.voice(id) {
                    voice.paused = false;
                }
            }
            Command::Stop { id, .. } => {
                if let Some(voice) = self.voice(id) {
                    voice.done = true;
                }
            }
        }
    }
}

impl Voice {
    /// Mix one output frame at clock frame `now`; the clock moves `step` per output frame.
    fn mix(&mut self, out: &mut [f32], now: f64, step: f64, out_rate: u32) {
        if self.done || self.paused {
            return;
        }
        // Glide gains and rate toward their targets.
        if self.gliding {
            if self.gains_until > now {
                let left = ((self.gains_until - now) / step).max(1.0) as f32;
                for (g, t) in self.gains.iter_mut().zip(self.target.iter()) {
                    *g += (*t - *g) / left;
                }
            } else {
                self.gains.copy_from_slice(&self.target);
                self.gliding = false;
            }
        }
        if self.rate_until > now {
            self.rate += (self.rate_target - self.rate) / ((self.rate_until - now) / step).max(1.0);
        } else {
            self.rate = self.rate_target;
        }

        let place = self.place();
        let clip = &self.clip;
        let channels = clip.channels as usize;
        let span = Span {
            clip,
            start: self.start,
            end: self.end,
            looped: self.looped,
            stream: self.layout.map(|layout| Streaming {
                layout,
                ring: self.ring.as_deref(),
                place,
            }),
        };
        let natural = step * f64::from(clip.rate) / f64::from(out_rate.max(1));
        let mut frame = [0.0f32; MAX_CHANNELS];
        let frame = &mut frame[..channels.min(MAX_CHANNELS)];
        let stretched = self.stretch.as_mut().is_some_and(|stretch| {
            stretch.frame(
                &span,
                self.pos,
                (self.rate, self.rate_target),
                natural,
                frame,
            )
        });
        if !stretched {
            span.read(self.pos, natural * self.rate, 1.0, frame);
        }
        if let Some(ring) = &self.ring
            && span.lacks(self.pos)
        {
            ring.miss();
        }
        for (f, &s) in frame.iter().enumerate() {
            if s != 0.0 {
                for (o, out) in out.iter_mut().enumerate() {
                    *out += self.gains[o * channels + f] * s;
                }
            }
        }

        self.step(step, out_rate);
    }

    /// Move on by `frames` clock frames (back, if negative).
    fn step(&mut self, frames: f64, out_rate: u32) {
        self.pos += frames * self.rate * f64::from(self.clip.rate) / f64::from(out_rate.max(1));
        if self.pos < self.start {
            self.pos = self.start;
        }
        if self.pos >= self.end {
            if self.looped && self.end > self.start {
                let (over, length) = (self.pos - self.end, self.end - self.start);
                self.lap += 1 + (over / length) as u64;
                self.pos = self.start + over % length;
            } else {
                self.done = true;
            }
        }
        if let Some(ring) = &self.ring {
            let behind = BEHIND * f64::from(self.clip.rate);
            ring.release((self.place() - behind).max(0.0) as u64);
        }
    }

    /// Where a streamed voice is, as its ring counts.
    fn place(&self) -> f64 {
        let Some(l) = self.layout else { return 0.0 };
        self.lap as f64 * l.period() as f64 + (self.pos - l.s as f64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ramp_clip(frames: usize) -> Arc<Clip> {
        Arc::new(Clip::new(
            100,
            1,
            (0..frames).map(|i| i as f32 / 100.0).collect(),
        ))
    }

    fn start(id: VoiceId, clip: &Arc<Clip>, at: u64, gains: Vec<f32>) -> Command {
        Command::Start {
            id,
            clip: clip.clone(),
            at,
            start: 0.0,
            end: clip.frames() as f64,
            looped: false,
            rate: 1.0,
            gains: gains.clone().into_boxed_slice(),
            target: gains.into_boxed_slice(),
            stretch: None,
            ring: None,
        }
    }

    #[test]
    fn starts_on_the_frame_and_routes_by_the_table() {
        let (mut mixer, mut tx, _rx) = mixer(100, 2);
        let clip = ramp_clip(10);
        tx.push(start(1, &clip, 3, vec![1.0, 0.5])).ok().unwrap();
        let mut out = vec![0.0; 2 * 6];
        mixer.render(&mut out);
        // Frames 0-2 silent; frame 3 plays file frame 0 (0.0), frame 4 file frame 1 (0.01) ...
        assert_eq!(&out[..6], &[0.0; 6]);
        assert_eq!(out[8], 0.01);
        assert_eq!(out[9], 0.005);
        assert_eq!(out[10], 0.02);
    }

    #[test]
    fn stops_and_pauses_on_the_frame() {
        let (mut mixer, mut tx, _rx) = mixer(100, 1);
        let clip = Arc::new(Clip::new(100, 1, vec![1.0; 100]));
        tx.push(start(1, &clip, 0, vec![1.0])).ok().unwrap();
        tx.push(Command::Pause { id: 1, at: 2 }).ok().unwrap();
        tx.push(Command::Resume { id: 1, at: 4 }).ok().unwrap();
        tx.push(Command::Stop { id: 1, at: 6 }).ok().unwrap();
        let mut out = vec![0.0; 8];
        mixer.render(&mut out);
        assert_eq!(out, vec![1.0, 1.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0]);
        assert_eq!(mixer.playing(), 0);
    }

    #[test]
    fn gains_glide_to_arrive_on_time() {
        let (mut mixer, mut tx, _rx) = mixer(100, 1);
        let clip = Arc::new(Clip::new(100, 1, vec![1.0; 100]));
        tx.push(start(1, &clip, 0, vec![1.0])).ok().unwrap();
        let mut out = vec![0.0; 2];
        mixer.render(&mut out);
        tx.push(Command::Gains {
            id: 1,
            at: 6,
            gains: vec![0.0].into_boxed_slice(),
        })
        .ok()
        .unwrap();
        let mut out = vec![0.0; 6];
        mixer.render(&mut out);
        // From 1.0 at frame 2 to 0.0 at frame 6, in even steps.
        let expected = [0.75, 0.5, 0.25, 0.0, 0.0, 0.0];
        for (a, e) in out.iter().zip(expected) {
            assert!((a - e).abs() < 1e-6, "{out:?}");
        }
    }

    #[test]
    fn a_steered_clock_moves_commands_and_sounds_together() {
        let (mut mixer, mut tx, _rx) = mixer(100, 1);
        let clip = ramp_clip(20);
        mixer.control.set_speed(0.5);
        tx.push(start(1, &clip, 2, vec![1.0])).ok().unwrap();
        let mut out = vec![0.0; 8];
        mixer.render(&mut out);
        // Half speed: clock frame 2 is output frame 4, and the sound plays at
        // half speed (whole frames exact, those between interpolated).
        assert_eq!(&out[..5], &[0.0; 5]);
        assert!((out[6] - 0.01).abs() < 1e-6, "{out:?}");
        assert!(out[5] > 0.0 && out[7] > 0.01, "{out:?}");
        assert_eq!((mixer.frame, mixer.clock()), (8, 4.0));

        // A jump moves the clock and the sound alike.
        mixer.control.set_speed(1.0);
        mixer.control.jump(10.0);
        let mut out = vec![0.0; 2];
        mixer.render(&mut out);
        assert_eq!(mixer.clock(), 16.0);
        assert!((out[0] - 0.12).abs() < 1e-6, "{out:?}");
        assert!((out[1] - 0.13).abs() < 1e-6, "{out:?}");
        // Back again, and a jump past the end ends it.
        mixer.control.jump(-4.0);
        mixer.render(&mut out);
        assert!((out[0] - 0.10).abs() < 1e-6, "{out:?}");
        mixer.control.jump(50.0);
        mixer.render(&mut out);
        assert_eq!(out, [0.0, 0.0]);
        assert_eq!(mixer.playing(), 0);
    }

    #[test]
    fn loops_and_resamples() {
        let (mut mixer, mut tx, _rx) = mixer(200, 1);
        let clip = ramp_clip(4); // 0.00 0.01 0.02 0.03 at 100 Hz
        let mut cmd = start(1, &clip, 0, vec![1.0]);
        if let Command::Start { looped, .. } = &mut cmd {
            *looped = true;
        }
        tx.push(cmd).ok().unwrap();
        let mut out = vec![0.0; 10];
        mixer.render(&mut out);
        // Output at 200 Hz: half steps through the file, then wraps (whole
        // frames exact; those between interpolated, across the wrap too).
        for (i, e) in [(0, 0.0), (2, 0.01), (4, 0.02), (6, 0.03), (8, 0.0)] {
            assert!((out[i] - e).abs() < 1e-6, "{out:?}");
        }
        assert!(out[3] > 0.01 && out[3] < 0.02, "{out:?}");
    }

    /// The largest difference between `out` and a sine of `freq` (output
    /// samples, at `SR`) from output frame `from` on, and its level.
    fn sine_error(out: &[f32], freq: f64, rate: f64, from: usize) -> (f64, f64) {
        let mut worst = 0.0f64;
        for (i, &s) in out.iter().enumerate().skip(from) {
            let ideal = (std::f64::consts::TAU * freq * i as f64 / rate).sin();
            worst = worst.max((f64::from(s) - ideal).abs());
        }
        (worst, rms(&out[from..]))
    }

    fn tone(rate: u32, freq: f64, seconds: f64) -> Arc<Clip> {
        let frames = (seconds * f64::from(rate)) as usize;
        Arc::new(Clip::new(
            rate,
            1,
            (0..frames)
                .map(|i| (std::f64::consts::TAU * freq * i as f64 / f64::from(rate)).sin() as f32)
                .collect(),
        ))
    }

    #[test]
    fn resamples_close_to_the_true_waveform() {
        // 44.1 kHz files on a 48 kHz device: 5 kHz within -60 dB, and 15 kHz
        // keeps its level (a straight line between samples is off by 15%).
        for (freq, within) in [(5000.0, 0.001), (15000.0, 0.03)] {
            let (mut mixer, mut tx, _rx) = mixer(48000, 1);
            let clip = tone(44100, freq, 0.1);
            tx.push(start(1, &clip, 0, vec![1.0])).ok().unwrap();
            let mut out = vec![0.0; 4000];
            mixer.render(&mut out);
            let (error, level) = sine_error(&out[..3000], freq, 48000.0, 100);
            assert!(error < within, "{freq} Hz: off by {error}");
            assert!((level - 0.707).abs() < 0.02, "{freq} Hz: level {level}");
        }
    }

    #[test]
    fn reading_faster_than_the_output_leaves_out_what_it_cant_play() {
        // An 18 kHz tone at twice its speed would be 36 kHz: more than a 48 kHz
        // output holds, so it would fold back down to 12 kHz. It's left out.
        let (mut mixer, mut tx, _rx) = mixer(48000, 1);
        let clip = tone(48000, 18000.0, 0.2);
        let mut cmd = start(1, &clip, 0, vec![1.0]);
        if let Command::Start { rate, .. } = &mut cmd {
            *rate = 2.0;
        }
        tx.push(cmd).ok().unwrap();
        let mut out = vec![0.0; 4000];
        mixer.render(&mut out);
        let level = rms(&out[200..3000]);
        assert!(level < 0.01, "folded back at {level}");
        // A tone it can play, at the same speed, comes through.
        let (mut mixer, mut tx, _rx) = super::mixer(48000, 1);
        let clip = tone(48000, 4000.0, 0.2);
        let mut cmd = start(1, &clip, 0, vec![1.0]);
        if let Command::Start { rate, .. } = &mut cmd {
            *rate = 2.0;
        }
        tx.push(cmd).ok().unwrap();
        mixer.render(&mut out);
        let (error, _) = sine_error(&out[..3000], 8000.0, 48000.0, 200);
        assert!(error < 0.01, "off by {error}");
    }

    const SR: u32 = 8000;

    /// `seconds` of a 440 Hz sine at `SR`.
    fn sine(seconds: f64) -> Arc<Clip> {
        let frames = (seconds * f64::from(SR)) as usize;
        Arc::new(Clip::new(
            SR,
            1,
            (0..frames)
                .map(|i| (std::f64::consts::TAU * 440.0 * i as f64 / f64::from(SR)).sin() as f32)
                .collect(),
        ))
    }

    fn sine_start(clip: &Arc<Clip>, rate: f64, keep_pitch: bool) -> Command {
        let mut cmd = start(1, clip, 0, vec![1.0]);
        if let Command::Start {
            rate: r, stretch, ..
        } = &mut cmd
        {
            *r = rate;
            *stretch = keep_pitch.then(|| Box::new(Stretch::new(SR, SR)));
        }
        cmd
    }

    /// The frequency of `s`, from its rising zero crossings.
    fn frequency(s: &[f32]) -> f64 {
        let rising = s.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
        rising as f64 * f64::from(SR) / s.len() as f64
    }

    fn rms(s: &[f32]) -> f64 {
        (s.iter().map(|&x| f64::from(x) * f64::from(x)).sum::<f64>() / s.len() as f64).sqrt()
    }

    fn render_secs(mixer: &mut Mixer, seconds: f64) -> Vec<f32> {
        let mut out = vec![0.0; (seconds * f64::from(SR)) as usize];
        mixer.render(&mut out);
        out
    }

    #[test]
    fn keeping_pitch_keeps_the_pitch_and_the_timing() {
        let clip = sine(2.0);
        for (keep, pitch) in [(true, 440.0), (false, 660.0)] {
            let (mut mixer, mut tx, _rx) = mixer(SR, 1);
            tx.push(sine_start(&clip, 1.5, keep)).ok().unwrap();
            let out = render_secs(&mut mixer, 1.3);
            let heard = frequency(&out[800..]);
            assert!(
                (heard - pitch).abs() < pitch * 0.02,
                "keep {keep}: {heard} Hz"
            );
            let level = rms(&out[800..]);
            assert!((level - 0.707).abs() < 0.08, "keep {keep}: level {level}");
            // Two seconds at 1.5 times: over at 1.333 s, either way.
            assert_eq!(mixer.playing(), 1);
            render_secs(&mut mixer, 0.05);
            assert_eq!(mixer.playing(), 0, "keep {keep}");
        }
    }

    #[test]
    fn keeping_pitch_at_rate_one_changes_nothing() {
        let clip = sine(0.5);
        let mut heard = vec![];
        for keep in [false, true] {
            let (mut mixer, mut tx, _rx) = mixer(SR, 1);
            tx.push(sine_start(&clip, 1.0, keep)).ok().unwrap();
            heard.push(render_secs(&mut mixer, 0.6));
        }
        assert_eq!(heard[0], heard[1]);
    }

    #[test]
    fn keeping_pitch_through_a_rate_glide_and_back() {
        let clip = sine(4.0);
        let mut heard = vec![];
        for keep in [false, true] {
            let (mut mixer, mut tx, _rx) = mixer(SR, 1);
            tx.push(sine_start(&clip, 1.0, keep)).ok().unwrap();
            let mut out = render_secs(&mut mixer, 0.2);
            tx.push(Command::Rate {
                id: 1,
                at: SR as u64,
                rate: 0.7,
            })
            .ok()
            .unwrap();
            out.extend(render_secs(&mut mixer, 1.0));
            tx.push(Command::Rate {
                id: 1,
                at: 2 * SR as u64,
                rate: 1.0,
            })
            .ok()
            .unwrap();
            out.extend(render_secs(&mut mixer, 1.5));
            heard.push(out);
        }
        let (plain, kept) = (&heard[0], &heard[1]);
        assert!(kept.iter().all(|s| s.is_finite()));
        // Steady level and pitch all through (the plain sound drops to 308 Hz).
        for window in kept[..(2.2 * f64::from(SR)) as usize].chunks(800) {
            let level = rms(window);
            assert!((level - 0.707).abs() < 0.1, "level {level}");
            let f = frequency(window);
            assert!((f - 440.0).abs() < 15.0, "{f} Hz");
        }
        assert!(frequency(&plain[7200..8000]) < 330.0);
        // Back at rate 1 it is the plain sound again, frame for frame.
        let after = (2.1 * f64::from(SR)) as usize;
        assert_eq!(&kept[after..], &plain[after..]);
    }
}
