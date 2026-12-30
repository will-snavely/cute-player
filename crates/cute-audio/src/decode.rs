//! Decoding media files: a short sound into memory whole, a long one's
//! first seconds (the rest is read from disk as it plays, see [`crate::stream`]).

use std::fs::File;
use std::path::{Path, PathBuf};
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{CODEC_TYPE_NULL, Decoder, DecoderOptions};
use symphonia::core::errors::Error;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;
use symphonia::core::units::TimeBase;

/// By default, sounds longer than this (seconds) are streamed when playing live.
pub const STREAM_OVER: f64 = 30.0;
/// How much of a streamed sound stays in memory (seconds, from where its cue
/// starts), so a GO never waits on the disk.
pub const HEAD: f64 = 4.0;

/// A decoded sound: interleaved f32 samples at the file's own rate.
#[derive(Debug, Clone, PartialEq)]
pub struct Clip {
    pub rate: u32,
    pub channels: u32,
    /// The whole sound, or for a streamed one its first seconds from
    /// [`Streamed::offset`].
    pub samples: Vec<f32>,
    /// Set for a sound read from disk as it plays.
    pub stream: Option<Streamed>,
}

/// Where the rest of a streamed sound is.
#[derive(Debug, Clone, PartialEq)]
pub struct Streamed {
    pub path: PathBuf,
    /// The file frame the clip's samples start at.
    pub offset: usize,
    /// The whole file's frames.
    pub frames: usize,
}

impl Clip {
    /// A sound held whole in memory.
    pub fn new(rate: u32, channels: u32, samples: Vec<f32>) -> Clip {
        Clip {
            rate,
            channels,
            samples,
            stream: None,
        }
    }

    /// The whole sound's frames (in memory or not).
    pub fn frames(&self) -> usize {
        self.stream
            .as_ref()
            .map_or_else(|| self.held(), |s| s.frames)
    }

    /// The frames in memory, from [`Clip::offset`].
    pub fn held(&self) -> usize {
        self.samples.len() / self.channels.max(1) as usize
    }

    /// The file frame the samples in memory start at.
    pub fn offset(&self) -> usize {
        self.stream.as_ref().map_or(0, |s| s.offset)
    }

    /// Seconds.
    pub fn length(&self) -> f64 {
        self.frames() as f64 / f64::from(self.rate.max(1))
    }
}

/// Decode a whole file: WAV, AIFF, FLAC, MP3, AAC/M4A, Ogg Vorbis, CAF, MKV audio.
pub fn decode_file(path: &Path) -> Result<Clip, String> {
    decode_sound(path)?.ok_or_else(|| format!("{} has no sound", path.display()))
}

/// Decode a file's whole sound, if it has any (a video may not).
pub fn decode_sound(path: &Path) -> Result<Option<Clip>, String> {
    load_sound(path, 0.0, None)
}

/// A file's sound, if it has any. With `stream_over`, a sound longer than
/// that (seconds) is only opened and measured, and [`HEAD`] seconds of it
/// decoded from `start` (seconds): the rest streams as it plays.
pub fn load_sound(
    path: &Path,
    start: f64,
    stream_over: Option<f64>,
) -> Result<Option<Clip>, String> {
    let Some(mut reader) = FrameReader::open(path)? else {
        return Ok(None);
    };
    let rate = f64::from(reader.rate);
    if let Some(over) = stream_over {
        let frames = match reader.frames {
            Some(frames) => frames,
            None => count_frames(path)?,
        };
        if frames as f64 > over.max(0.0) * rate {
            let offset = ((start * rate).floor().max(0.0) as u64).min(frames);
            reader.seek(offset)?;
            let mut samples = Vec::new();
            reader.read(&mut samples, (HEAD * rate).ceil() as usize)?;
            return Ok(Some(Clip {
                rate: reader.rate,
                channels: reader.channels,
                samples,
                stream: Some(Streamed {
                    path: path.to_path_buf(),
                    offset: offset as usize,
                    frames: frames as usize,
                }),
            }));
        }
    }
    let mut samples = Vec::new();
    while reader.read(&mut samples, 1 << 16)? > 0 {}
    Ok(Some(Clip::new(reader.rate, reader.channels, samples)))
}

/// Reads a file's sound frame by frame, from the start or from where it seeks to.
pub(crate) struct FrameReader {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn Decoder>,
    track_id: u32,
    pub rate: u32,
    pub channels: u32,
    /// The whole file's frames, if it says.
    pub frames: Option<u64>,
    time_base: Option<TimeBase>,
    buffer: Option<SampleBuffer<f32>>,
    /// Decoded and not yet taken (from `taken` on).
    held: Vec<f32>,
    taken: usize,
    /// After a seek: frames before this timestamp are dropped.
    until: Option<u64>,
    shown: String,
}

fn open_format(path: &Path) -> Result<Box<dyn FormatReader>, String> {
    let shown = path.display();
    let file = File::open(path).map_err(|e| format!("can't open {shown}: {e}"))?;
    let stream = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            stream,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| format!("can't read {shown}: {e}"))?;
    Ok(probed.format)
}

fn read_error(shown: &str, e: Error) -> Result<bool, String> {
    match e {
        Error::IoError(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => Ok(false),
        Error::ResetRequired => Ok(false),
        e => Err(format!("can't read {shown}: {e}")),
    }
}

/// A file's frames, counted from its packets (for files whose header doesn't say).
fn count_frames(path: &Path) -> Result<u64, String> {
    let shown = path.display().to_string();
    let mut format = open_format(path)?;
    let Some(track) = format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
    else {
        return Ok(0);
    };
    let (id, rate, time_base) = (
        track.id,
        track.codec_params.sample_rate.unwrap_or(0),
        track.codec_params.time_base,
    );
    let mut ts = 0u64;
    loop {
        match format.next_packet() {
            Ok(packet) if packet.track_id() == id => ts = ts.max(packet.ts() + packet.dur()),
            Ok(_) => {}
            Err(e) => {
                read_error(&shown, e)?;
                break;
            }
        }
    }
    Ok(ts_frames(ts, time_base, rate))
}

/// Timestamp `ts` in frames.
fn ts_frames(ts: u64, time_base: Option<TimeBase>, rate: u32) -> u64 {
    match time_base {
        Some(tb) if tb.denom > 0 => {
            (u128::from(ts) * u128::from(tb.numer) * u128::from(rate) / u128::from(tb.denom)) as u64
        }
        _ => ts,
    }
}

impl FrameReader {
    /// Open a file at its start; None if it has no sound.
    pub fn open(path: &Path) -> Result<Option<FrameReader>, String> {
        let shown = path.display().to_string();
        let format = open_format(path)?;
        let Some(track) = format
            .tracks()
            .iter()
            .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
        else {
            return Ok(None);
        };
        let params = track.codec_params.clone();
        let decoder = symphonia::default::get_codecs()
            .make(&params, &DecoderOptions::default())
            .map_err(|e| format!("can't decode {shown}: {e}"))?;
        let mut reader = FrameReader {
            track_id: track.id,
            format,
            decoder,
            rate: params.sample_rate.unwrap_or(0),
            channels: params.channels.map_or(0, |c| c.count() as u32),
            frames: params.n_frames,
            time_base: params.time_base,
            buffer: None,
            held: Vec::new(),
            taken: 0,
            until: None,
            shown,
        };
        if reader.rate == 0 || reader.channels == 0 {
            reader.fill()?; // the first packet says
        }
        if reader.rate == 0 || reader.channels == 0 {
            return Err(format!("{}: unknown sample rate or channels", reader.shown));
        }
        Ok(Some(reader))
    }

    fn frame_ts(&self, frame: u64) -> u64 {
        match self.time_base {
            Some(tb) if tb.numer > 0 && self.rate > 0 => {
                (u128::from(frame) * u128::from(tb.denom)
                    / (u128::from(tb.numer) * u128::from(self.rate))) as u64
            }
            _ => frame,
        }
    }

    /// Go to file frame `frame` (on a reader just opened).
    pub fn seek(&mut self, frame: u64) -> Result<(), String> {
        if frame == 0 {
            return Ok(());
        }
        let to = SeekTo::TimeStamp {
            ts: self.frame_ts(frame),
            track_id: self.track_id,
        };
        match self.format.seek(SeekMode::Accurate, to) {
            Ok(seeked) => {
                self.decoder.reset();
                self.held.clear();
                self.taken = 0;
                self.until = Some(seeked.required_ts);
                Ok(())
            }
            // A file that can't seek: decode up to it.
            Err(_) => self.skip(frame).map(|_| ()),
        }
    }

    /// Decode the next packet into `held`; false at the end.
    fn fill(&mut self) -> Result<bool, String> {
        loop {
            let packet = match self.format.next_packet() {
                Ok(packet) => packet,
                Err(e) => return read_error(&self.shown, e),
            };
            if packet.track_id() != self.track_id {
                continue;
            }
            let ts = packet.ts();
            match self.decoder.decode(&packet) {
                Ok(decoded) => {
                    let spec = *decoded.spec();
                    self.rate = spec.rate;
                    self.channels = spec.channels.count() as u32;
                    let wanted = decoded.capacity() as u64;
                    let buffer = match &mut self.buffer {
                        Some(b) if b.capacity() as u64 >= wanted * spec.channels.count() as u64 => {
                            b
                        }
                        b => b.insert(SampleBuffer::<f32>::new(wanted, spec)),
                    };
                    buffer.copy_interleaved_ref(decoded);
                    let mut samples = buffer.samples();
                    if let Some(until) = self.until {
                        let skip = ts_frames(until.saturating_sub(ts), self.time_base, self.rate)
                            as usize
                            * self.channels as usize;
                        if skip >= samples.len() {
                            continue; // all before where it seeked to
                        }
                        samples = &samples[skip..];
                        self.until = None;
                    }
                    self.held.extend_from_slice(samples);
                    return Ok(true);
                }
                Err(Error::DecodeError(_)) => continue, // a damaged packet: skip it
                Err(e) => return Err(format!("can't decode {}: {e}", self.shown)),
            }
        }
    }

    /// Make sure something is held; false at the end.
    fn more(&mut self) -> Result<bool, String> {
        if self.taken < self.held.len() {
            return Ok(true);
        }
        self.held.clear();
        self.taken = 0;
        while self.held.is_empty() {
            if !self.fill()? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Append up to `most` frames to `out`; how many (0 at the end).
    pub fn read(&mut self, out: &mut Vec<f32>, most: usize) -> Result<usize, String> {
        let channels = self.channels.max(1) as usize;
        let mut got = 0;
        while got < most && self.more()? {
            let n = ((self.held.len() - self.taken) / channels).min(most - got);
            if n == 0 {
                break; // a partial frame: the file changed its channels
            }
            out.extend_from_slice(&self.held[self.taken..self.taken + n * channels]);
            self.taken += n * channels;
            got += n;
        }
        Ok(got)
    }

    /// Pass over `frames` frames; false if the sound ended first.
    pub fn skip(&mut self, mut frames: u64) -> Result<bool, String> {
        let channels = self.channels.max(1) as usize;
        while frames > 0 {
            if !self.more()? {
                return Ok(false);
            }
            let n = (((self.held.len() - self.taken) / channels) as u64).min(frames);
            if n == 0 {
                return Ok(false);
            }
            self.taken += n as usize * channels;
            frames -= n;
        }
        Ok(true)
    }
}

/// Write interleaved f32 samples as a 32-bit float WAV file.
pub fn write_wav(path: &Path, rate: u32, channels: u16, samples: &[f32]) -> Result<(), String> {
    let spec = hound::WavSpec {
        channels,
        sample_rate: rate,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut writer = hound::WavWriter::create(path, spec)
        .map_err(|e| format!("can't write {}: {e}", path.display()))?;
    for &s in samples {
        writer.write_sample(s).map_err(|e| e.to_string())?;
    }
    writer.finalize().map_err(|e| e.to_string())
}
