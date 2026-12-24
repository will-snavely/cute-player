//! Playing the mixer on a sound device (cpal: WASAPI, CoreAudio, ALSA, ...).

use crate::mixer::{ClockControl, Mixer};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Instant;

/// An output device, as the system names it.
#[derive(Debug, Clone)]
pub struct DeviceInfo {
    pub name: String,
    pub channels: u16,
    pub rate: u32,
    pub default: bool,
}

pub fn devices() -> Result<Vec<DeviceInfo>, String> {
    let host = cpal::default_host();
    let default = host.default_output_device().and_then(|d| device_name(&d));
    let mut found = Vec::new();
    for device in host.output_devices().map_err(|e| e.to_string())? {
        let Some(name) = device_name(&device) else {
            continue;
        };
        let Ok(config) = device.default_output_config() else {
            continue;
        };
        found.push(DeviceInfo {
            default: default.as_deref() == Some(name.as_str()),
            name,
            channels: config.channels(),
            rate: config.sample_rate(),
        });
    }
    Ok(found)
}

/// A device's name as the system shows it (on Windows, its friendly name:
/// "Speakers (Realtek(R) Audio)"). Saved patches name devices by it.
fn device_name(device: &cpal::Device) -> Option<String> {
    device.description().ok().map(|d| d.name().to_string())
}

/// A running output. Keep it alive to keep playing.
pub struct Output {
    _stream: cpal::Stream,
    pub name: String,
    pub rate: u32,
    pub channels: usize,
    /// The mixer's clock as far as it has rendered: the show's clock.
    pub frames: Arc<AtomicU64>,
    /// [`Output::heard_offset`], as f64 bits (NaN until it plays).
    offset: Arc<AtomicU64>,
    /// [`Output::latency`], as f64 bits.
    latency: Arc<AtomicU64>,
    /// Steers the mixer's clock (to follow another output).
    pub control: Arc<ClockControl>,
}

impl Output {
    pub fn frame(&self) -> u64 {
        self.frames.load(Ordering::Acquire)
    }

    /// When its clock is heard: [`steady_now`] minus this is the clock, in
    /// seconds, of what's coming out of the speakers. Comparing two outputs'
    /// offsets says how far apart they are as heard. None until it plays.
    pub fn heard_offset(&self) -> Option<f64> {
        let offset = f64::from_bits(self.offset.load(Ordering::Acquire));
        offset.is_finite().then_some(offset)
    }

    /// Seconds from rendering a buffer to hearing it, as the system last said.
    pub fn latency(&self) -> f64 {
        f64::from_bits(self.latency.load(Ordering::Acquire))
    }
}

/// Seconds on a steady clock shared by every output.
pub fn steady_now() -> f64 {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    EPOCH.get_or_init(Instant::now).elapsed().as_secs_f64()
}

/// The device to use: the one named `name` exactly, else the first whose name
/// contains it (ignoring case), or the default.
pub fn open_device(name: Option<&str>) -> Result<(cpal::Device, u32, usize), String> {
    let host = cpal::default_host();
    let device = match name {
        Some(wanted) => {
            let all: Vec<(cpal::Device, String)> = host
                .output_devices()
                .map_err(|e| e.to_string())?
                .filter_map(|d| device_name(&d).map(|n| (d, n)))
                .collect();
            let lower = wanted.to_lowercase();
            let index = all
                .iter()
                .position(|(_, n)| n == wanted)
                .or_else(|| {
                    all.iter()
                        .position(|(_, n)| n.to_lowercase().contains(&lower))
                })
                .ok_or_else(|| format!("no output device named like {wanted:?}"))?;
            all.into_iter().nth(index).expect("found above").0
        }
        None => host
            .default_output_device()
            .ok_or("no default output device")?,
    };
    let config = device.default_output_config().map_err(|e| e.to_string())?;
    Ok((device, config.sample_rate(), config.channels() as usize))
}

/// Start playing `mixer` (made for the device's rate and channels) on `device`.
pub fn start(device: cpal::Device, mixer: Mixer) -> Result<Output, String> {
    let supported = device.default_output_config().map_err(|e| e.to_string())?;
    let name = device_name(&device).unwrap_or_default();
    let config: cpal::StreamConfig = supported.into();
    let clock = Clock {
        frames: Arc::new(AtomicU64::new(0)),
        offset: Arc::new(AtomicU64::new(f64::NAN.to_bits())),
        latency: Arc::new(AtomicU64::new(0f64.to_bits())),
    };
    let control = mixer.control.clone();
    steady_now(); // start the shared clock off the audio thread
    let stream = match supported.sample_format() {
        cpal::SampleFormat::F32 => build::<f32>(&device, &config, mixer, clock.clone()),
        cpal::SampleFormat::I16 => build::<i16>(&device, &config, mixer, clock.clone()),
        cpal::SampleFormat::U16 => build::<u16>(&device, &config, mixer, clock.clone()),
        cpal::SampleFormat::I32 => build::<i32>(&device, &config, mixer, clock.clone()),
        other => return Err(format!("{name}: sample format {other} isn't supported")),
    }?;
    stream.play().map_err(|e| e.to_string())?;
    Ok(Output {
        _stream: stream,
        name,
        rate: config.sample_rate,
        channels: config.channels as usize,
        frames: clock.frames,
        offset: clock.offset,
        latency: clock.latency,
        control,
    })
}

const CHUNK: usize = 4096;

/// What the audio thread publishes about its clock.
#[derive(Clone)]
struct Clock {
    frames: Arc<AtomicU64>,
    offset: Arc<AtomicU64>,
    latency: Arc<AtomicU64>,
}

fn build<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    mut mixer: Mixer,
    clock: Clock,
) -> Result<cpal::Stream, String>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = config.channels as usize;
    let rate = f64::from(config.sample_rate);
    let mut scratch = vec![0.0f32; CHUNK * channels];
    device
        .build_output_stream(
            *config,
            move |data: &mut [T], info: &cpal::OutputCallbackInfo| {
                // This buffer's first frame is heard `latency` from now.
                let stamp = info.timestamp();
                let latency = stamp.playback.duration_since(stamp.callback).as_secs_f64();
                mixer.take_jump();
                let start = mixer.clock();
                let heard_at = steady_now() + latency;
                for chunk in data.chunks_mut(CHUNK * channels) {
                    let buffer = &mut scratch[..chunk.len()];
                    mixer.render(buffer);
                    for (out, s) in chunk.iter_mut().zip(buffer.iter()) {
                        *out = T::from_sample(s.clamp(-1.0, 1.0));
                    }
                }
                clock
                    .frames
                    .store(mixer.clock().max(0.0) as u64, Ordering::Release);
                clock
                    .offset
                    .store((heard_at - start / rate).to_bits(), Ordering::Release);
                clock.latency.store(latency.to_bits(), Ordering::Release);
            },
            |err| eprintln!("audio device error: {err}"),
            None,
        )
        .map_err(|e| e.to_string())
}
