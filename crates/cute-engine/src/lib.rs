//! cute-engine: loads cute shows and runs their cues, as cute's RUNTIME.md describes.
//!
//! - [`show`]: the show model and loader (YAML or JSON).
//! - [`engine`]: the cue engine, driven by the caller's clock.
//! - [`runner`]: the engine plus outputs ([`CueOutput`]) that play its cues.
//! - [`conformance`]: runs cute's conformance cases against the engine.
//! - [`edit`]: changing a show's cues in its document, with undo.
//! - [`showfile`]: reading a show file to edit, and saving it as cute writes it.
//! - `script` (feature `scripts`): script cues, run in a Luau sandbox.
//!
//! No audio here: the engine says what should sound and how loud; outputs
//! (cute-audio's, for sound) play it.

pub mod conformance;
pub mod edit;
pub mod engine;
pub mod runner;
#[cfg(feature = "scripts")]
pub mod script;
pub mod setup;
pub mod show;
pub mod showfile;

pub use engine::{
    Engine, EngineError, Event, EventKind, LiveLevel, Look, MediaInfo, RunStatus, Values,
};
pub use runner::{CueOutput, Cx, Runner};
pub use show::{LoadError, Show, load_file, load_str};
