//! Finding a show's media files on this computer.
//!
//! Paths in a show are relative to the show file (`media/door.wav`). The media
//! may live elsewhere: a media folder chosen at load time stands for the show's
//! `media_dir`, as in cute's editor and QLab export, so `media/door.wav` is
//! looked for as `<folder>/door.wav`.

use cute_engine::show::Show;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct MediaFiles {
    /// The show file's folder.
    pub show_dir: PathBuf,
    /// A folder standing for the show's `media_dir`, if one was chosen.
    pub folder: Option<PathBuf>,
    media_dir: String,
}

impl MediaFiles {
    pub fn new(show: &Show, show_file: &Path) -> MediaFiles {
        MediaFiles {
            show_dir: show_file
                .parent()
                .map_or_else(|| PathBuf::from("."), Path::to_path_buf),
            folder: None,
            media_dir: show.media_dir.clone(),
        }
    }

    /// Look in `folder` first (None: only beside the show).
    pub fn with_folder(mut self, folder: Option<PathBuf>) -> MediaFiles {
        self.folder = folder;
        self
    }

    /// Where to look for a show path, in order.
    pub fn candidates(&self, path: &str) -> Vec<PathBuf> {
        let relative = Path::new(path);
        let mut found = Vec::new();
        if let Some(folder) = &self.folder {
            // 1. As if the folder were media_dir: media/sfx/door.wav -> <folder>/sfx/door.wav.
            let media_dir = Path::new(self.media_dir.trim_end_matches('/'));
            if let Ok(inside) = relative.strip_prefix(media_dir) {
                found.push(folder.join(inside));
            }
            // 2. The whole path inside the folder: the folder holds media_dir.
            found.push(folder.join(relative));
            // 3. Just the file name, for media gathered into one flat folder.
            if let Some(name) = relative.file_name() {
                found.push(folder.join(name));
            }
        }
        // 4. Beside the show file, as the show says.
        found.push(self.show_dir.join(relative));
        let mut unique: Vec<PathBuf> = Vec::new();
        for p in found {
            if !unique.contains(&p) {
                unique.push(p);
            }
        }
        unique
    }

    /// The first candidate that exists, or Err with the places looked.
    pub fn resolve(&self, path: &str) -> Result<PathBuf, String> {
        if Path::new(path).is_absolute() {
            return Ok(PathBuf::from(path));
        }
        let candidates = self.candidates(path);
        candidates
            .iter()
            .find(|p| p.is_file())
            .cloned()
            .ok_or_else(|| {
                let looked: Vec<String> =
                    candidates.iter().map(|p| p.display().to_string()).collect();
                format!("{path} not found (looked in {})", looked.join(", "))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(folder: Option<&str>) -> MediaFiles {
        let show = cute_engine::load_str("cute: 1\ncue_lists: []").unwrap();
        MediaFiles::new(&show, Path::new("/shows/play.yaml")).with_folder(folder.map(PathBuf::from))
    }

    #[test]
    fn without_a_folder_paths_start_beside_the_show() {
        assert_eq!(
            files(None).candidates("media/door.wav"),
            [PathBuf::from("/shows/media/door.wav")]
        );
    }

    #[test]
    fn a_folder_stands_for_media_dir_then_holds_it_then_holds_the_file() {
        assert_eq!(
            files(Some("/sounds")).candidates("media/sfx/door.wav"),
            [
                PathBuf::from("/sounds/sfx/door.wav"),
                PathBuf::from("/sounds/media/sfx/door.wav"),
                PathBuf::from("/sounds/door.wav"),
                PathBuf::from("/shows/media/sfx/door.wav"),
            ]
        );
        // Not under media_dir: no first form.
        assert_eq!(
            files(Some("/sounds")).candidates("door.wav"),
            [
                PathBuf::from("/sounds/door.wav"),
                PathBuf::from("/shows/door.wav")
            ]
        );
    }
}
