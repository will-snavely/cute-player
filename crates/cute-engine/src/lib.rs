//! cute-engine: loads cute shows and runs their cues, as cute's RUNTIME.md describes.
//!
//! - [`show`]: the show model and loader (YAML or JSON).
//! - [`engine`]: the cue engine, driven by the caller's clock.
//! - [`conformance`]: runs cute's conformance cases against the engine.
//!
//! No audio here: the engine says what should sound and how loud; an
//! output layer plays it.

pub mod conformance;
pub mod engine;
pub mod show;

pub use engine::{Engine, EngineError, Event, EventKind, MediaInfo, RunStatus, Values};
pub use show::{LoadError, Show, load_file, load_str};
