//! Decoding media files into memory, so playback never waits on the disk.

use std::fs::File;
use std::path::Path;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{CODEC_TYPE_NULL, DecoderOptions};
use symphonia::core::errors::Error;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

/// A decoded sound: interleaved f32 samples at the file's own rate.
#[derive(Debug, Clone, PartialEq)]
pub struct Clip {
    pub rate: u32,
    pub channels: u32,
    pub samples: Vec<f32>,
}

impl Clip {
    pub fn frames(&self) -> usize {
        self.samples.len() / self.channels.max(1) as usize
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

/// Decode a file's sound, if it has any (a video may not).
pub fn decode_sound(path: &Path) -> Result<Option<Clip>, String> {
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
    let mut format = probed.format;
    let Some(track) = format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
    else {
        return Ok(None);
    };
    let track_id = track.id;
    let mut rate = track.codec_params.sample_rate.unwrap_or(0);
    let mut channels = track.codec_params.channels.map_or(0, |c| c.count() as u32);
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| format!("can't decode {shown}: {e}"))?;

    let mut samples = Vec::new();
    loop {
        let packet = match format.next_packet() {
            Ok(packet) => packet,
            Err(Error::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(Error::ResetRequired) => break,
            Err(e) => return Err(format!("can't read {shown}: {e}")),
        };
        if packet.track_id() != track_id {
            continue;
        }
        match decoder.decode(&packet) {
            Ok(decoded) => {
                let spec = *decoded.spec();
                let mut buffer = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
                buffer.copy_interleaved_ref(decoded);
                samples.extend_from_slice(buffer.samples());
                rate = spec.rate;
                channels = spec.channels.count() as u32;
            }
            Err(Error::DecodeError(_)) => continue, // a damaged packet: skip it
            Err(e) => return Err(format!("can't decode {shown}: {e}")),
        }
    }
    if rate == 0 || channels == 0 {
        return Err(format!("{shown}: unknown sample rate or channels"));
    }
    Ok(Some(Clip {
        rate,
        channels,
        samples,
    }))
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
