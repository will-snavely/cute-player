//! Patch files: where a show's sound and pictures go on a computer, saved
//! to take to another one (or to keep for show day).
//!
//! ```yaml
//! cute_player_patch: 1
//! show: My Show
//! audio:
//!   device: Focusrite USB        # the main interface (left out: the default)
//!   slots:
//!     desk: {first_channel: 1}
//!     booth: {device: MOTU M4}
//!     spare: {play: false}
//! displays:
//!   main: {show: monitor, monitor: {name: DELL U2720Q, x: 1920, y: 0, width: 3840, height: 2160}}
//!   preview: {show: window}
//! ```
//!
//! Interfaces and monitors are found by name, exactly or else in part. The
//! `displays` section is the desktop app's: here it's any type `D`, so the
//! command line can keep it as it is.
//!
//! A file beside the show named like it (`show.patch.yaml` for `show.yaml`)
//! is used when nothing else was chosen: see [`beside`].

use crate::patch::Patch;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// The format's version. Files say which they are; a later one isn't read.
pub const VERSION: u32 = 1;

/// A patch file's contents. `D`: how the displays are written (the app's
/// placements; `serde_yaml_ng::Value` to keep them without knowing them).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PatchFile<D> {
    pub cute_player_patch: u32,
    /// The show it was made for (its title): a reminder, not checked.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub show: String,
    /// Where the sound plays; left out: as if nothing were chosen.
    #[serde(default = "none", skip_serializing_if = "Option::is_none")]
    pub audio: Option<Patch>,
    /// Where the pictures show; left out: by the show's monitor names.
    #[serde(default = "none", skip_serializing_if = "Option::is_none")]
    pub displays: Option<D>,
}

fn none<T>() -> Option<T> {
    None
}

/// What displays are, to a reader that only keeps them.
pub type Kept = serde_yaml_ng::Value;

impl<D> PatchFile<D> {
    pub fn new(show: &str, audio: Option<Patch>, displays: Option<D>) -> PatchFile<D> {
        PatchFile {
            cute_player_patch: VERSION,
            show: show.to_string(),
            audio,
            displays,
        }
    }
}

/// The patch file beside a show: `show.patch.yaml` for `show.yaml`.
pub fn beside(show: &Path) -> PathBuf {
    let stem = show
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    show.with_file_name(format!("{stem}.patch.yaml"))
}

/// Read a patch file.
pub fn read<D: DeserializeOwned>(path: &Path) -> Result<PatchFile<D>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    parse(&text).map_err(|e| format!("{}: {e}", path.display()))
}

/// A patch file's text, read.
pub fn parse<D: DeserializeOwned>(text: &str) -> Result<PatchFile<D>, String> {
    // The version first, so a newer file says so rather than failing oddly.
    let value: serde_yaml_ng::Value =
        serde_yaml_ng::from_str(text).map_err(|e| format!("not a patch file ({e})"))?;
    match value.get("cute_player_patch").and_then(|v| v.as_u64()) {
        None => return Err("not a cute-player patch file (no cute_player_patch: 1)".into()),
        Some(v) if v > u64::from(VERSION) => {
            return Err(format!(
                "made by a newer cute-player (patch format {v}; this one reads {VERSION})"
            ));
        }
        Some(_) => {}
    }
    serde_yaml_ng::from_value(value).map_err(|e| e.to_string())
}

const HEADER: &str = "\
# cute-player patch: where a show's sound and pictures go on a computer.
# Interfaces and monitors are found by name (exactly, else in part). Load
# it in the app (Show > Load patch), or give it to the command line
# (--patch-file); named like the show (show.patch.yaml), it's used for that
# show when nothing else was chosen.
";

/// A patch file's text.
pub fn to_text<D: Serialize>(file: &PatchFile<D>) -> Result<String, String> {
    let body = serde_yaml_ng::to_string(file).map_err(|e| e.to_string())?;
    Ok(format!("{HEADER}{body}"))
}

/// Write a patch file.
pub fn write<D: Serialize>(path: &Path, file: &PatchFile<D>) -> Result<(), String> {
    std::fs::write(path, to_text(file)?).map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::patch::SlotPatch;

    #[test]
    fn a_patch_file_reads_back_as_written() {
        let mut audio = Patch {
            device: Some("Focusrite USB".into()),
            ..Patch::default()
        };
        audio.slots.insert(
            "booth".into(),
            SlotPatch {
                play: true,
                first_channel: Some(3),
                device: Some("MOTU M4".into()),
            },
        );
        audio.slots.insert(
            "spare".into(),
            SlotPatch {
                play: false,
                first_channel: None,
                device: None,
            },
        );
        let file: PatchFile<Kept> = PatchFile::new("My Show", Some(audio), None);
        let text = to_text(&file).unwrap();
        assert!(text.starts_with("# cute-player patch"), "{text}");
        assert!(text.contains("device: MOTU M4"), "{text}");
        assert!(!text.contains("displays"), "{text}");
        assert_eq!(parse::<Kept>(&text).unwrap(), file);
    }

    #[test]
    fn hand_written_files_need_little() {
        let file: PatchFile<Kept> = parse(
            "cute_player_patch: 1
audio:
  slots:
    desk: {device: Focusrite}
displays:
  main: {show: window}",
        )
        .unwrap();
        let audio = file.audio.unwrap();
        assert_eq!(audio.device, None);
        let desk = &audio.slots["desk"];
        assert!(desk.play, "left out: it plays");
        assert_eq!(desk.device.as_deref(), Some("Focusrite"));
        assert!(file.displays.is_some(), "kept");
    }

    #[test]
    fn other_files_say_what_they_are() {
        assert!(
            parse::<Kept>("cute: 1\ncue_lists: []")
                .unwrap_err()
                .contains("not a cute-player patch file")
        );
        assert!(
            parse::<Kept>("cute_player_patch: 2")
                .unwrap_err()
                .contains("newer cute-player")
        );
        assert_eq!(
            beside(Path::new("/shows/hamlet.yaml")),
            Path::new("/shows/hamlet.patch.yaml")
        );
    }
}
