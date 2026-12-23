//! Playing the mixer on a sound device (cpal: WASAPI, CoreAudio, ALSA, ...).

use crate::mixer::Mixer;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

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
    let default = host.default_output_device().and_then(|d| d.name().ok());
    let mut found = Vec::new();
    for device in host.output_devices().map_err(|e| e.to_string())? {
        let Ok(name) = device.name() else { continue };
        let Ok(config) = device.default_output_config() else {
            continue;
        };
        found.push(DeviceInfo {
            default: default.as_deref() == Some(name.as_str()),
            name,
            channels: config.channels(),
            rate: config.sample_rate().0,
        });
    }
    Ok(found)
}

/// A running output. Keep it alive to keep playing.
pub struct Output {
    _stream: cpal::Stream,
    pub name: String,
    pub rate: u32,
    pub channels: usize,
    /// Frames the device has been given so far: the show's clock.
    pub frames: Arc<AtomicU64>,
}

impl Output {
    pub fn frame(&self) -> u64 {
        self.frames.load(Ordering::Acquire)
    }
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
                .filter_map(|d| d.name().ok().map(|n| (d, n)))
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
    Ok((device, config.sample_rate().0, config.channels() as usize))
}

/// Start playing `mixer` (made for the device's rate and channels) on `device`.
pub fn start(device: cpal::Device, mixer: Mixer) -> Result<Output, String> {
    let supported = device.default_output_config().map_err(|e| e.to_string())?;
    let name = device.name().unwrap_or_default();
    let config: cpal::StreamConfig = supported.clone().into();
    let frames = Arc::new(AtomicU64::new(0));
    let stream = match supported.sample_format() {
        cpal::SampleFormat::F32 => build::<f32>(&device, &config, mixer, frames.clone()),
        cpal::SampleFormat::I16 => build::<i16>(&device, &config, mixer, frames.clone()),
        cpal::SampleFormat::U16 => build::<u16>(&device, &config, mixer, frames.clone()),
        cpal::SampleFormat::I32 => build::<i32>(&device, &config, mixer, frames.clone()),
        other => return Err(format!("{name}: sample format {other} isn't supported")),
    }?;
    stream.play().map_err(|e| e.to_string())?;
    Ok(Output {
        _stream: stream,
        name,
        rate: config.sample_rate.0,
        channels: config.channels as usize,
        frames,
    })
}

const CHUNK: usize = 4096;

fn build<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    mut mixer: Mixer,
    frames: Arc<AtomicU64>,
) -> Result<cpal::Stream, String>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = config.channels as usize;
    let mut scratch = vec![0.0f32; CHUNK * channels];
    device
        .build_output_stream(
            config,
            move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
                for chunk in data.chunks_mut(CHUNK * channels) {
                    let buffer = &mut scratch[..chunk.len()];
                    mixer.render(buffer);
                    for (out, s) in chunk.iter_mut().zip(buffer.iter()) {
                        *out = T::from_sample(s.clamp(-1.0, 1.0));
                    }
                }
                frames.store(mixer.frame, Ordering::Release);
            },
            |err| eprintln!("audio device error: {err}"),
            None,
        )
        .map_err(|e| e.to_string())
}
