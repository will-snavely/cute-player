//! Streaming long sounds from disk as they play.
//!
//! A long sound keeps only its first seconds in memory ([`crate::decode::HEAD`],
//! from where its cue starts), so a GO starts at once. Starting it also
//! gives its voice a [`Ring`], and one feeder thread (shared by every
//! stream) decodes the rest of the file into it, a few seconds ahead of
//! where the voice plays. The mixer only reads the ring, without locks or
//! waiting: a frame the disk hasn't delivered yet plays as silence, and is
//! counted so the operator can be told.
//!
//! Frames are placed in the ring by where they come in the voice's playing
//! (`u`): frame `f` of the file, on lap `k` of a loop from `s` to `e`, is
//! `k * (e - s) + (f - s)`. A loop comes back round to the frames in memory,
//! so the feeder starts each lap after them.
//!
//! The feeder reads every lap afresh from the cue's start exactly as the
//! frames in memory were decoded, so the two join sample for sample.

use crate::decode::{Clip, FrameReader};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, mpsc};
use std::time::Duration;

/// How far ahead of the voice the feeder decodes, in seconds.
pub const AHEAD: f64 = 4.0;
/// How much the ring keeps behind the voice (for reading between samples,
/// keeping pitch, and small clock jumps back), in seconds.
pub const BEHIND: f64 = 0.5;

/// A streamed voice's frames: written by the feeder, read by the mixer.
pub struct Ring {
    channels: usize,
    /// Frames it holds.
    cap: u64,
    /// f32 bits, `cap` frames, interleaved.
    data: Box<[AtomicU32]>,
    /// Frames before this are written (they may be gone: see `low`).
    high: AtomicU64,
    /// The reader needs nothing before this: the feeder may write over it.
    low: AtomicU64,
    /// The feeder has written all it will.
    ended: AtomicBool,
    /// Frames the voice wanted that weren't there yet.
    missed: AtomicU64,
    error: OnceLock<String>,
}

impl Ring {
    /// A ring for a sound of `channels` at `rate`.
    pub fn new(channels: usize, rate: u32) -> Ring {
        let channels = channels.max(1);
        let cap = (((AHEAD + BEHIND) * f64::from(rate)).ceil() as u64).max(256);
        Ring {
            channels,
            cap,
            data: (0..cap as usize * channels)
                .map(|_| AtomicU32::new(0))
                .collect(),
            high: AtomicU64::new(0),
            low: AtomicU64::new(0),
            ended: AtomicBool::new(false),
            missed: AtomicU64::new(0),
            error: OnceLock::new(),
        }
    }

    /// Where frame `u`'s samples are, if it's there to read. A frame from
    /// `low` on is never written over: the feeder writes only before
    /// `low + cap`. (`high` alone can't say: it jumps over a loop's frames in memory.)
    fn slot(&self, u: u64) -> Option<usize> {
        if u >= self.high.load(Ordering::Acquire) || u < self.low.load(Ordering::Relaxed) {
            return None;
        }
        Some((u % self.cap) as usize * self.channels)
    }

    /// Copy frame `u` into `out` (one value per channel); false if it isn't there.
    pub(crate) fn copy(&self, u: u64, out: &mut [f32]) -> bool {
        let Some(at) = self.slot(u) else {
            return false;
        };
        for (o, s) in out.iter_mut().zip(&self.data[at..at + self.channels]) {
            *o = f32::from_bits(s.load(Ordering::Relaxed));
        }
        true
    }

    /// Add `gain` times frame `u` into `out`; false if it isn't there.
    pub(crate) fn add(&self, u: u64, gain: f32, out: &mut [f32]) -> bool {
        let Some(at) = self.slot(u) else {
            return false;
        };
        for (o, s) in out.iter_mut().zip(&self.data[at..at + self.channels]) {
            *o += gain * f32::from_bits(s.load(Ordering::Relaxed));
        }
        true
    }

    /// The channels' average at frame `u` (0 if it isn't there).
    pub(crate) fn mono(&self, u: u64) -> f32 {
        let Some(at) = self.slot(u) else {
            return 0.0;
        };
        let sum: f32 = self.data[at..at + self.channels]
            .iter()
            .map(|s| f32::from_bits(s.load(Ordering::Relaxed)))
            .sum();
        sum / self.channels as f32
    }

    /// Whether frame `u` is missing for want of the disk (not past the end).
    pub(crate) fn lacks(&self, u: u64) -> bool {
        !self.ended() && u >= self.high.load(Ordering::Acquire)
    }

    /// The reader needs nothing before frame `u` any more.
    pub(crate) fn release(&self, u: u64) {
        self.low.fetch_max(u, Ordering::Release);
    }

    pub(crate) fn miss(&self) {
        self.missed.fetch_add(1, Ordering::Relaxed);
    }

    /// Output frames that played silence because the disk hadn't delivered.
    pub fn missed(&self) -> u64 {
        self.missed.load(Ordering::Relaxed)
    }

    /// Whether the feeder has written all it will.
    pub fn ended(&self) -> bool {
        self.ended.load(Ordering::Acquire)
    }

    /// Why the file couldn't be streamed, if it couldn't.
    pub fn error(&self) -> Option<&str> {
        self.error.get().map(String::as_str)
    }

    /// Whether frame `u` is written (or never will be).
    pub fn ready(&self, u: u64) -> bool {
        self.high.load(Ordering::Acquire) > u || self.ended()
    }

    fn write(&self, u: u64, samples: &[f32]) {
        for (i, frame) in samples.chunks_exact(self.channels).enumerate() {
            let at = ((u + i as u64) % self.cap) as usize * self.channels;
            for (slot, &s) in self.data[at..at + self.channels].iter().zip(frame) {
                slot.store(s.to_bits(), Ordering::Relaxed);
            }
        }
    }

    fn publish(&self, high: u64) {
        self.high.fetch_max(high, Ordering::Release);
    }

    /// Frames before this may be written.
    fn room(&self) -> u64 {
        self.low.load(Ordering::Acquire) + self.cap
    }

    fn end(&self) {
        self.ended.store(true, Ordering::Release);
    }

    fn fail(&self, error: String) {
        let _ = self.error.set(error);
        self.end();
    }
}

/// Where a streamed voice's frames come from: it plays file frames `s` to
/// `e`, and the first `head` of them are in memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    pub s: i64,
    pub e: i64,
    pub head: i64,
}

impl Layout {
    /// For a voice of `clip` playing from `start` to `end` (file frames).
    pub fn of(clip: &Clip, start: f64, end: f64) -> Layout {
        let s = (start.floor() as i64).max(0);
        let e = (end.ceil() as i64).min(clip.frames() as i64).max(s);
        let (first, held) = (clip.offset() as i64, clip.held() as i64);
        let head = if s >= first && s < first + held {
            (first + held - s).min(e - s)
        } else {
            0 // its start moved since loading: all from disk
        };
        Layout { s, e, head }
    }

    /// Frames in a lap.
    pub fn period(&self) -> i64 {
        self.e - self.s
    }

    /// Whether any of it has to come from disk.
    pub fn streams(&self) -> bool {
        self.period() > self.head
    }
}

/// What the feeder is asked to do: fill `ring` from `path` as laid out.
pub struct Job {
    pub ring: Arc<Ring>,
    pub path: PathBuf,
    pub layout: Layout,
    pub looped: bool,
}

/// Hand a job to the feeder thread (started the first time).
pub fn feed(job: Job) {
    static FEEDER: OnceLock<mpsc::Sender<Job>> = OnceLock::new();
    let feeder = FEEDER.get_or_init(|| {
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("cute-stream".into())
            .spawn(move || run(&rx))
            .expect("starting the streaming thread");
        tx
    });
    let _ = feeder.send(job);
}

/// The most frames one stream gets at a turn, so each gets its share.
const CHUNK: u64 = 8192;

fn run(rx: &mpsc::Receiver<Job>) {
    let mut feeds: Vec<Feed> = Vec::new();
    loop {
        let job = if feeds.is_empty() {
            rx.recv().ok()
        } else {
            rx.try_recv().ok()
        };
        if let Some(job) = job {
            feeds.push(Feed::new(job));
            continue; // take every job waiting first
        }
        let mut wrote = false;
        feeds.retain_mut(|feed| match feed.turn() {
            Turn::Wrote => {
                wrote = true;
                true
            }
            Turn::Idle => true,
            Turn::Done => false,
        });
        if !wrote && !feeds.is_empty() {
            match rx.recv_timeout(Duration::from_millis(5)) {
                Ok(job) => feeds.push(Feed::new(job)),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
        }
    }
}

enum Turn {
    Wrote,
    Idle,
    Done,
}

struct Feed {
    job: Job,
    reader: Option<FrameReader>,
    /// The reader's next frame, counted from the cue's start.
    at: u64,
    /// The next frame to write (see the module notes).
    next: u64,
    lap: u64,
    /// The file ended before the lap did (it was shorter than it said):
    /// the lap is finished with silence.
    padding: bool,
    scratch: Vec<f32>,
}

impl Feed {
    fn new(job: Job) -> Feed {
        let next = job.layout.head as u64;
        job.ring.publish(next);
        Feed {
            job,
            reader: None,
            at: 0,
            next,
            lap: 0,
            padding: false,
            scratch: Vec::new(),
        }
    }

    fn turn(&mut self) -> Turn {
        let ring = self.job.ring.clone();
        if Arc::strong_count(&ring) <= 2 {
            return Turn::Done; // the voice is gone (the other is ours, just now)
        }
        if ring.ended() {
            return Turn::Done;
        }
        let period = self.job.layout.period() as u64;
        let lap_end = self.lap * period + period;
        if self.next >= lap_end {
            if !self.job.looped {
                ring.end();
                return Turn::Done;
            }
            self.lap += 1;
            self.next = self.lap * period + self.job.layout.head as u64;
            self.reader = None;
            self.padding = false;
            ring.publish(self.next);
            return Turn::Wrote;
        }
        let room = ring.room();
        if self.next >= room {
            return Turn::Idle;
        }
        let want = (room.min(lap_end) - self.next).min(CHUNK) as usize;
        self.scratch.clear();
        if !self.padding {
            match self.read(want) {
                Ok(0) if self.job.looped => self.padding = true,
                Ok(0) => {
                    ring.end();
                    return Turn::Done;
                }
                Ok(_) => {}
                Err(e) => {
                    ring.fail(e);
                    return Turn::Done;
                }
            }
        }
        if self.padding {
            self.scratch.resize(want * ring.channels, 0.0);
        }
        ring.write(self.next, &self.scratch);
        self.next += (self.scratch.len() / ring.channels) as u64;
        ring.publish(self.next);
        Turn::Wrote
    }

    /// Read up to `want` frames from where `next` is into `scratch`.
    fn read(&mut self, want: usize) -> Result<usize, String> {
        let shown = self.job.path.display();
        if self.reader.is_none() {
            let mut reader = FrameReader::open(&self.job.path)?
                .ok_or_else(|| format!("{shown} has no sound"))?;
            if reader.channels as usize != self.job.ring.channels {
                return Err(format!("{shown} changed while the show was open"));
            }
            reader.seek(self.job.layout.s as u64)?;
            self.reader = Some(reader);
            self.at = 0;
        }
        let reader = self.reader.as_mut().expect("opened above");
        let period = self.job.layout.period() as u64;
        let local = self.next - self.lap * period;
        if self.at < local {
            if !reader.skip(local - self.at)? {
                return Ok(0);
            }
            self.at = local;
        }
        let n = reader.read(&mut self.scratch, want)?;
        self.at += n as u64;
        Ok(n)
    }
}
