//! cute-audio: sound for cute-player.
//!
//! - [`decode`]: media files into memory (symphonia).
//! - [`media`]: finding a show's files (beside the show, or in a chosen media folder).
//! - [`mixer`]: the real-time mixer, fed by lock-free queues.
//! - [`player`]: the audio output ([`AudioOutput`], a cute-engine `CueOutput`) feeding the mixer; routing.
//! - [`output`]: plays the mixer on a sound device (cpal).
//! - [`patch`]: where a show's audio devices play on this computer; several interfaces in time.
//! - [`render`]: the same, without a device, into samples.
//! - [`resample`]: reading a sound between its samples.
//! - [`stretch`]: keeping a sound's pitch while its rate changes.

pub mod decode;
pub mod media;
pub mod mixer;
pub mod output;
pub mod patch;
#[cfg(feature = "serde")]
pub mod patch_file;
pub mod player;
pub mod probe;
pub mod render;
pub mod resample;
pub mod stretch;
pub mod sync;

pub use decode::{Clip, decode_file, decode_sound, write_wav};
pub use media::MediaFiles;
pub use player::{
    AudioOutput, IMPLICIT_SLOT, LOOKAHEAD, LoadedMedia, Routing, Slot, SlotRoute, engine_for,
    load_media, load_more_media, show_time, slots,
};
pub use probe::container_length;
