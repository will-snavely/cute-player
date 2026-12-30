//! Show files: read into a [`Document`] to edit, and saved back as cute
//! writes them (cute's `io.dumps`): YAML with keys in their order, block
//! mappings, and lists of plain values on one line (`channels: [L, R]`), or
//! JSON indented by 2. Comments in a hand-written file aren't kept (cute's
//! own editor doesn't keep them either).
//!
//! Saving is careful: the first save of a session keeps the file as it was
//! as `show.yaml.bak`; the new text is written beside the file and then
//! moved over it, so a crash never leaves half a show; and a file changed
//! on disk since it was read (saved from cute's editor, say) isn't
//! overwritten unless asked, and then what was there is kept as the `.bak`.

use crate::edit::Document;
use serde_yaml_ng::Value;
use std::fmt;
use std::io::Write;
use std::path::{Path, PathBuf};

/// A show file being edited: where it is, and what was in it when read
/// (or last saved), to notice changes made elsewhere.
#[derive(Debug, Clone)]
pub struct ShowFile {
    path: PathBuf,
    /// The bytes as read or last saved.
    seen: Vec<u8>,
    /// Whether this session has kept a `.bak` yet.
    backed_up: bool,
}

/// Why a show wasn't saved.
#[derive(Debug, Clone, PartialEq)]
pub enum SaveError {
    /// The file changed on disk since it was read or last saved: save again
    /// with `overwrite` to replace it (it's kept as the `.bak`).
    ChangedOnDisk,
    Failed(String),
}

impl fmt::Display for SaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SaveError::ChangedOnDisk => f.write_str(
                "the show file changed on disk since it was opened (saved from cute's editor?)",
            ),
            SaveError::Failed(e) => f.write_str(e),
        }
    }
}

impl std::error::Error for SaveError {}

impl ShowFile {
    /// Read a show file, to play and edit.
    pub fn read(path: &Path) -> Result<(ShowFile, Document), String> {
        let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let text = String::from_utf8(bytes.clone())
            .map_err(|_| format!("{}: not UTF-8 text", path.display()))?;
        let doc = Document::parse(&text)?;
        Ok((
            ShowFile {
                path: path.to_path_buf(),
                seen: bytes,
                backed_up: false,
            },
            doc,
        ))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Where the file as it was is kept: `show.yaml.bak`.
    pub fn backup_path(&self) -> PathBuf {
        let mut name = self.path.file_name().unwrap_or_default().to_os_string();
        name.push(".bak");
        self.path.with_file_name(name)
    }

    /// Whether the file on disk isn't what was read or last saved.
    pub fn changed_on_disk(&self) -> bool {
        std::fs::read(&self.path).map_or(true, |now| now != self.seen)
    }

    /// Write `doc` to the file, and mark it saved. `overwrite`: even if the
    /// file changed on disk.
    pub fn save(&mut self, doc: &mut Document, overwrite: bool) -> Result<(), SaveError> {
        let fail = |what: &str, e: std::io::Error| {
            SaveError::Failed(format!("{what} {}: {e}", self.path.display()))
        };
        let elsewhere = self.changed_on_disk();
        if !overwrite && elsewhere {
            return Err(SaveError::ChangedOnDisk);
        }
        let text = to_text(doc.value(), is_json(&self.path)).map_err(SaveError::Failed)?;
        // Kept: the file as it was before this session's first save, or
        // what someone else saved over it since (else it would be lost).
        if (!self.backed_up || elsewhere) && self.path.exists() {
            std::fs::copy(&self.path, self.backup_path())
                .map_err(|e| fail("couldn't keep a copy of", e))?;
            self.backed_up = true;
        }
        let mut name = self.path.file_name().unwrap_or_default().to_os_string();
        name.push(".saving");
        let temp = self.path.with_file_name(name);
        let written = (|| {
            let mut f = std::fs::File::create(&temp)?;
            f.write_all(text.as_bytes())?;
            f.sync_all()
        })();
        if let Err(e) = written {
            let _ = std::fs::remove_file(&temp);
            return Err(fail("couldn't write", e));
        }
        if let Err(e) = std::fs::rename(&temp, &self.path) {
            let _ = std::fs::remove_file(&temp);
            return Err(fail("couldn't replace", e));
        }
        self.seen = text.into_bytes();
        doc.saved();
        Ok(())
    }
}

/// A blank show, as cute's editor starts one: `cute: 1`, a title, and one
/// empty cue list "Main".
pub fn blank_show(title: &str) -> Value {
    let mut m = serde_yaml_ng::Mapping::new();
    m.insert("cute".into(), 1.into());
    m.insert("title".into(), title.into());
    m.insert(
        "cue_lists".into(),
        Value::Sequence(vec![crate::edit::new_list(&crate::edit::new_id(), "Main")]),
    );
    Value::Mapping(m)
}

/// Write a new blank show at `path`, titled after the file's name. A file
/// already there (the save dialog asked first) is kept as its `.bak`.
pub fn create(path: &Path) -> Result<(), String> {
    let title = path
        .file_stem()
        .map(|s| s.to_string_lossy().trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Untitled show".to_string());
    let text = to_text(&blank_show(&title), is_json(path))?;
    let fail = |what: &str, e: std::io::Error| format!("{what} {}: {e}", path.display());
    if path.exists() {
        let mut name = path.file_name().unwrap_or_default().to_os_string();
        name.push(".bak");
        std::fs::copy(path, path.with_file_name(name))
            .map_err(|e| fail("couldn't keep a copy of", e))?;
    }
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".saving");
    let temp = path.with_file_name(name);
    let written = (|| {
        let mut f = std::fs::File::create(&temp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()
    })();
    if let Err(e) = written {
        let _ = std::fs::remove_file(&temp);
        return Err(fail("couldn't write", e));
    }
    if let Err(e) = std::fs::rename(&temp, path) {
        let _ = std::fs::remove_file(&temp);
        return Err(fail("couldn't write", e));
    }
    Ok(())
}

fn is_json(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("json"))
}

/// A document as cute writes it: YAML, or JSON (`json`).
pub fn to_text(value: &Value, json: bool) -> Result<String, String> {
    if json {
        let text = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
        return Ok(text + "\n");
    }
    let mut out = String::new();
    match value {
        Value::Mapping(m) if !m.is_empty() => block_mapping(m, 0, &mut out)?,
        Value::Sequence(s) if !s.is_empty() && !is_flow(s) => block_sequence(s, 0, &mut out)?,
        other => {
            out.push_str(&inline(other)?);
            out.push('\n');
        }
    }
    Ok(out)
}

/// A list of plain values goes on one line (cute's `_represent_list`).
fn is_flow(items: &[Value]) -> bool {
    items.iter().all(|v| {
        matches!(
            v,
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_)
        )
    })
}

/// A value written on the line it starts: a scalar, a flow list, or an
/// empty mapping or list.
fn inline(value: &Value) -> Result<String, String> {
    Ok(match value {
        Value::Sequence(s) if s.is_empty() => "[]".into(),
        Value::Mapping(m) if m.is_empty() => "{}".into(),
        Value::Sequence(items) => {
            let parts: Result<Vec<String>, String> = items.iter().map(flow_scalar).collect();
            format!("[{}]", parts?.join(", "))
        }
        other => scalar(other)?,
    })
}

fn fits_inline(value: &Value) -> bool {
    match value {
        Value::Sequence(s) => s.is_empty() || is_flow(s),
        Value::Mapping(m) => m.is_empty(),
        Value::Tagged(_) => false,
        _ => true,
    }
}

/// A scalar as YAML writes it, quoted when it must be.
fn scalar(value: &Value) -> Result<String, String> {
    if let Value::String(s) = value
        && s.contains('\n')
    {
        // Double quotes keep it on one line (serde would write a block scalar).
        return serde_json::to_string(s).map_err(|e| e.to_string());
    }
    let text = serde_yaml_ng::to_string(value).map_err(|e| e.to_string())?;
    let text = text.strip_suffix('\n').unwrap_or(&text);
    Ok(text.to_string())
}

/// A scalar inside `[...]`, where `,[]{}` mean something too.
fn flow_scalar(value: &Value) -> Result<String, String> {
    let text = scalar(value)?;
    match value {
        Value::String(_)
            if !text.starts_with(['\'', '"']) && text.contains([',', '[', ']', '{', '}']) =>
        {
            serde_json::to_string(value).map_err(|e| e.to_string())
        }
        _ => Ok(text),
    }
}

fn key_text(key: &Value) -> Result<String, String> {
    match key {
        Value::Mapping(_) | Value::Sequence(_) | Value::Tagged(_) => {
            Err("a mapping key that isn't a plain value can't be written".into())
        }
        other => scalar(other),
    }
}

fn block_mapping(
    map: &serde_yaml_ng::Mapping,
    indent: usize,
    out: &mut String,
) -> Result<(), String> {
    let pad = " ".repeat(indent);
    for (k, v) in map {
        out.push_str(&pad);
        out.push_str(&key_text(k)?);
        out.push(':');
        value_after_key(v, indent, out)?;
    }
    Ok(())
}

/// What follows `key:`: on the same line, or block content below it.
fn value_after_key(value: &Value, indent: usize, out: &mut String) -> Result<(), String> {
    if fits_inline(value) {
        out.push(' ');
        out.push_str(&inline(value)?);
        out.push('\n');
        return Ok(());
    }
    out.push('\n');
    match value {
        Value::Mapping(m) => block_mapping(m, indent + 2, out),
        // PyYAML doesn't indent a list under a key.
        Value::Sequence(s) => block_sequence(s, indent, out),
        Value::Tagged(t) => {
            let text =
                serde_yaml_ng::to_string(&Value::Tagged(t.clone())).map_err(|e| e.to_string())?;
            for line in text.lines() {
                out.push_str(&" ".repeat(indent + 2));
                out.push_str(line);
                out.push('\n');
            }
            Ok(())
        }
        _ => unreachable!("scalars fit inline"),
    }
}

fn block_sequence(items: &[Value], indent: usize, out: &mut String) -> Result<(), String> {
    let pad = " ".repeat(indent);
    for item in items {
        out.push_str(&pad);
        out.push('-');
        match item {
            Value::Mapping(m) if !m.is_empty() => {
                // The first key on the dash's line, the rest under it.
                let mut first = true;
                for (k, v) in m {
                    if first {
                        out.push(' ');
                        first = false;
                    } else {
                        out.push_str(&" ".repeat(indent + 2));
                    }
                    out.push_str(&key_text(k)?);
                    out.push(':');
                    value_after_key(v, indent + 2, out)?;
                }
            }
            Value::Sequence(s) if !fits_inline(item) => {
                out.push('\n');
                block_sequence(s, indent + 2, out)?;
            }
            other => {
                out.push(' ');
                out.push_str(&inline(other)?);
                out.push('\n');
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::{Edit, number_value};

    const SHOW: &str = "cute: 1
title: 'Hamlet: act 1'
notes: |
  Two lines
  of notes.
audio:
  outputs:
  - id: mains
    channels: [L, R]
  - {id: fx, channels: 1}
cue_lists:
- id: main
  cues:
  - type: audio
    id: a
    number: '1'
    file: a.wav
    level: -inf
    outputs: {mains: 0, fx: {level: -3, matrix: {'1': {1: -3, 2: -3}}}}
  - type: group
    id: g
    cues:
    - {type: memo, name: 'odd, [name]'}
    - {type: wait, duration: '1:30', notes: ''}
";

    fn round_trip(text: &str) {
        let value: Value = serde_yaml_ng::from_str(text).unwrap();
        let written = to_text(&value, false).unwrap();
        let back: Value =
            serde_yaml_ng::from_str(&written).unwrap_or_else(|e| panic!("{e}\n{written}"));
        assert_eq!(back, value, "{written}");
    }

    #[test]
    fn written_as_cute_writes_it() {
        let value: Value = serde_yaml_ng::from_str(SHOW).unwrap();
        let text = to_text(&value, false).unwrap();
        assert!(
            text.starts_with("cute: 1\ntitle: 'Hamlet: act 1'\n"),
            "{text}"
        );
        assert!(
            text.contains("\n  - id: mains\n    channels: [L, R]\n"),
            "{text}"
        );
        assert!(
            text.contains("\n- id: main\n  cues:\n  - type: audio\n"),
            "{text}"
        );
        assert!(
            text.contains("    outputs:\n      mains: 0\n      fx:\n        level: -3\n"),
            "{text}"
        );
        assert!(
            text.contains("name: odd, [name]") || text.contains("name: 'odd, [name]'"),
            "{text}"
        );
        round_trip(SHOW);
    }

    #[test]
    fn every_conformance_case_reads_back_as_it_was() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance");
        let mut seen = 0;
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|e| e == "yaml") {
                round_trip(&std::fs::read_to_string(&path).unwrap());
                seen += 1;
            }
        }
        assert!(seen > 10, "found {seen} cases in {}", dir.display());
    }

    #[test]
    fn json_stays_json() {
        let value: Value = serde_yaml_ng::from_str(SHOW).unwrap();
        let text = to_text(&value, true).unwrap();
        assert!(text.starts_with("{\n  \"cute\": 1,"), "{text}");
        // JSON keys are text: the matrix's file channels come back as "1".
        let back = crate::load_str(&text).unwrap();
        let p = back.find("a").unwrap().playback().unwrap();
        let fx = &p.outputs[1].1;
        assert_eq!(fx.matrix.as_ref().unwrap()[0].1, [(1, -3.0), (2, -3.0)]);
        assert_eq!(back.title, "Hamlet: act 1");
    }

    fn temp_show(name: &str, text: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("cute-showfile-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("show.yaml");
        std::fs::write(&path, text).unwrap();
        path
    }

    #[test]
    fn saving_keeps_a_copy_and_minds_changes_elsewhere() {
        let path = temp_show("save", SHOW);
        let (mut file, mut doc) = ShowFile::read(&path).unwrap();
        assert!(!file.changed_on_disk());
        doc.apply(&Edit::Field {
            cue: "a".into(),
            path: vec!["pre_wait".into()],
            value: Some(number_value(2.0)),
        })
        .unwrap();
        file.save(&mut doc, false).unwrap();
        assert!(!doc.changed());
        assert_eq!(
            std::fs::read_to_string(file.backup_path()).unwrap(),
            SHOW,
            "the original kept"
        );
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(saved.contains("    pre_wait: 2\n"), "{saved}");
        assert!(!path.with_file_name("show.yaml.saving").exists());
        let (_, reread) = ShowFile::read(&path).unwrap();
        assert_eq!(reread.show().find("a").unwrap().pre_wait, 2.0);

        // Someone else saves it: not overwritten unless asked.
        std::fs::write(&path, SHOW.replace("Hamlet", "Macbeth")).unwrap();
        assert!(file.changed_on_disk());
        doc.apply(&Edit::Field {
            cue: "a".into(),
            path: vec!["pre_wait".into()],
            value: Some(number_value(3.0)),
        })
        .unwrap();
        assert_eq!(file.save(&mut doc, false), Err(SaveError::ChangedOnDisk));
        assert!(doc.changed());
        file.save(&mut doc, true).unwrap();
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .contains("pre_wait: 3")
        );
        // What the other save wrote is kept as the .bak, not lost.
        let bak_path = file.backup_path();
        let bak = || std::fs::read_to_string(&bak_path).unwrap();
        assert!(bak().contains("Macbeth"));
        // Saving again, with nothing changed elsewhere, leaves the .bak.
        doc.apply(&Edit::Field {
            cue: "a".into(),
            path: vec!["pre_wait".into()],
            value: Some(number_value(4.0)),
        })
        .unwrap();
        file.save(&mut doc, false).unwrap();
        assert!(bak().contains("Macbeth"));
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_new_show_is_blank_and_opens() {
        let dir = std::env::temp_dir().join(format!("cute-showfile-new-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Spring concert.yaml");
        create(&path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            text.starts_with("cute: 1\ntitle: Spring concert\ncue_lists:\n- id: "),
            "{text}"
        );
        assert!(text.contains("  name: Main\n  cues: []\n"), "{text}");
        let (_, doc) = ShowFile::read(&path).unwrap();
        let show = doc.show();
        assert_eq!(show.title, "Spring concert");
        assert_eq!(show.cue_lists.len(), 1);
        assert!(show.cue_lists[0].cues.is_empty());

        // Over a file the dialog said to replace: it's kept as the .bak.
        std::fs::write(&path, SHOW).unwrap();
        create(&path).unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.join("Spring concert.yaml.bak")).unwrap(),
            SHOW
        );
        let json = dir.join("Other.json");
        create(&json).unwrap();
        let (_, doc) = ShowFile::read(&json).unwrap();
        assert_eq!(doc.show().title, "Other");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
