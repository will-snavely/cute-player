//! cute-audio: sound for cute-player.
//!
//! - [`decode`]: media files into memory (symphonia).
//! - [`mixer`]: the real-time mixer, fed by lock-free queues.
//! - [`player`]: drives the engine on the audio clock and feeds the mixer; routing.
//! - [`output`]: plays the mixer on a sound device (cpal).
//! - [`render`]: the same, without a device, into samples.

pub mod decode;
pub mod mixer;
pub mod output;
pub mod player;
pub mod render;

pub use decode::{Clip, decode_file, write_wav};
pub use player::{Player, Routing, engine_for, load_media};
