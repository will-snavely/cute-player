//! Editing a show: changes to its document (the show file's whole contents,
//! every field kept, not just what the player reads), each checked by
//! loading the result. With undo and redo; writing the file is the caller's.
//!
//! A cue is found by its id in the loaded show, then at the same place in
//! the document (the show keeps the document's order, one cue for one), so
//! cues without an id in the file (given one when loaded) can be edited too.
//! Most edits change fields; `Insert` and `Delete` change which cues there are.

use crate::show::{Cue, CueKind, Matrix, Show, Trigger};
use serde_yaml_ng::{Mapping, Value};
use std::fmt;

/// A change to one cue.
#[derive(Debug, Clone, PartialEq)]
pub enum Edit {
    /// Set a field of a cue: `path` into its mapping (`["pre_wait"]`,
    /// `["outputs", "mains", "level"]`), making mappings on the way as
    /// needed. None removes it, and then any mapping it leaves empty.
    Field {
        cue: String,
        path: Vec<String>,
        value: Option<Value>,
    },
    /// Set one of a cue's sends (written as just a level when it has no
    /// matrix). None removes it; with its last send gone, `outputs` goes
    /// too, and the cue plays to the show's first output again.
    Send {
        cue: String,
        output: String,
        send: Option<SendEdit>,
    },
    /// Set all of a cue's sends at once, in this order (one undo). Empty
    /// removes `outputs`: the cue plays to the show's first output again.
    Sends {
        cue: String,
        sends: Vec<(String, SendEdit)>,
    },
    /// Set a cue's main level and some of its send levels (dB; -inf is
    /// silent), each send keeping its matrix as written (one undo). A send
    /// not written yet is added: with no `outputs`, that's the show's first
    /// output, which the cue plays to already.
    Levels {
        cue: String,
        level: Option<f64>,
        sends: Vec<(String, f64)>,
    },
    /// Add a cue (its whole mapping, type and id included) just after
    /// another, at that one's level; or, with no `after`, at the end of a list.
    Insert {
        list: String,
        after: Option<String>,
        cue: Value,
    },
    /// Delete a cue, a group with its cues. Refused while other cues point
    /// at it (their target, or a trigger), naming them.
    Delete { cue: String },
}

impl Edit {
    /// Whether it changes which cues there are, or where.
    pub fn is_structural(&self) -> bool {
        matches!(self, Edit::Insert { .. } | Edit::Delete { .. })
    }
}

/// A send: its level, and which file channels reach which output channels.
#[derive(Debug, Clone, PartialEq)]
pub struct SendEdit {
    /// dB; -inf is silent.
    pub level: f64,
    /// Output channel -> (file channel from 1, dB). None: the default matrix.
    pub matrix: Option<Matrix>,
}

/// Why an edit wasn't made.
#[derive(Debug, Clone, PartialEq)]
pub struct EditError(pub String);

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for EditError {}

type Result<T> = std::result::Result<T, EditError>;

/// A level as cute writes it: a whole number plainly, silence as "-inf".
pub fn level_value(db: f64) -> Value {
    if db == f64::NEG_INFINITY {
        Value::String("-inf".into())
    } else {
        number_value(db)
    }
}

/// A field's value sent as JSON (from the app's window).
pub fn from_json(value: &serde_json::Value) -> Value {
    serde_yaml_ng::to_value(value).unwrap_or(Value::Null)
}

/// A number, whole ones without a decimal point.
pub fn number_value(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        Value::Number((n as i64).into())
    } else {
        Value::Number(n.into())
    }
}

/// A show being edited: its document, the show loaded from it, and the
/// documents before (undo) and after (redo).
#[derive(Debug, Clone)]
pub struct Document {
    value: Value,
    show: Show,
    /// Each state has a number, so "changed since saved" survives undo.
    version: u64,
    next: u64,
    saved: u64,
    undo: Vec<(Value, Show, u64)>,
    redo: Vec<(Value, Show, u64)>,
}

/// How many edits can be undone.
const HISTORY: usize = 500;

/// An edit tried on a document: what it would become.
#[derive(Debug, Clone)]
pub struct Tried {
    value: Value,
    show: Show,
}

impl Tried {
    /// The show the edit would give.
    pub fn show(&self) -> &Show {
        &self.show
    }
}

/// A cue's fields that say which cue it is and where: not edited here.
const FIXED: [&str; 3] = ["id", "type", "cues"];

impl Document {
    /// A document as read from its file: YAML or JSON text.
    pub fn parse(text: &str) -> std::result::Result<Document, String> {
        let value: Value =
            serde_yaml_ng::from_str(text).map_err(|e| format!("not a show file: {e}"))?;
        Document::new(value)
    }

    /// A document, as saved (not changed).
    pub fn new(value: Value) -> std::result::Result<Document, String> {
        let show = Show::from_value(&value).map_err(|e| e.to_string())?;
        Ok(Document {
            value,
            show,
            version: 0,
            next: 1,
            saved: 0,
            undo: Vec::new(),
            redo: Vec::new(),
        })
    }

    /// The whole document.
    pub fn value(&self) -> &Value {
        &self.value
    }

    /// The show as loaded from the document now.
    pub fn show(&self) -> &Show {
        &self.show
    }

    /// A field of a cue as written (see [`cue_field`]).
    pub fn cue_field(&self, cue: &str, name: &str) -> Option<&Value> {
        cue_field(&self.value, &self.show, cue, name)
    }

    /// Whether it has changed since it was read or last saved.
    pub fn changed(&self) -> bool {
        self.version != self.saved
    }

    /// Mark it saved as it is now.
    pub fn saved(&mut self) {
        self.saved = self.version;
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Make an edit, if the show still loads after it (else nothing changes
    /// and the error says why). The show as it is now.
    pub fn apply(&mut self, edit: &Edit) -> Result<&Show> {
        match self.try_edit(edit)? {
            Some(tried) => Ok(self.commit(tried)),
            None => Ok(&self.show),
        }
    }

    /// An edit tried, not yet made: the show it would give, to check
    /// elsewhere first (does the engine take it?), then [`Document::commit`].
    /// None if it would make no difference.
    pub fn try_edit(&self, edit: &Edit) -> Result<Option<Tried>> {
        let mut value = self.value.clone();
        apply(&mut value, &self.show, edit)?;
        if value == self.value {
            return Ok(None);
        }
        let show = Show::from_value(&value).map_err(|e| EditError(e.to_string()))?;
        Ok(Some(Tried { value, show }))
    }

    /// Make an edit tried with [`Document::try_edit`].
    pub fn commit(&mut self, tried: Tried) -> &Show {
        let Tried { value, show } = tried;
        let before = std::mem::replace(&mut self.value, value);
        let shown = std::mem::replace(&mut self.show, show);
        self.undo.push((before, shown, self.version));
        if self.undo.len() > HISTORY {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.version = self.next;
        self.next += 1;
        &self.show
    }

    /// Undo the last edit; the show as it is then.
    pub fn undo(&mut self) -> Option<&Show> {
        let (value, show, version) = self.undo.pop()?;
        let now = (
            std::mem::replace(&mut self.value, value),
            std::mem::replace(&mut self.show, show),
            std::mem::replace(&mut self.version, version),
        );
        self.redo.push(now);
        Some(&self.show)
    }

    /// Redo the last edit undone; the show as it is then.
    pub fn redo(&mut self) -> Option<&Show> {
        let (value, show, version) = self.redo.pop()?;
        let now = (
            std::mem::replace(&mut self.value, value),
            std::mem::replace(&mut self.show, show),
            std::mem::replace(&mut self.version, version),
        );
        self.undo.push(now);
        Some(&self.show)
    }
}

/// Make an edit to a show's document; `show` is the show loaded from it
/// (to find cues by id). Doesn't check that the result loads.
pub fn apply(doc: &mut Value, show: &Show, edit: &Edit) -> Result<()> {
    match edit {
        Edit::Field { cue, path, value } => {
            if path.is_empty() {
                return Err(EditError("which field?".into()));
            }
            if FIXED.contains(&path[0].as_str()) {
                return Err(EditError(format!(
                    "a cue's {} can't be changed here",
                    path[0]
                )));
            }
            let map = cue_mapping(doc, show, cue)?;
            match value {
                Some(v) => set_in(map, path, v.clone(), cue),
                None => {
                    remove_in(map, path);
                    Ok(())
                }
            }
        }
        Edit::Sends { cue, sends } => {
            for (output, _) in sends {
                check_output(show, output)?;
            }
            check_send_cue(show, cue)?;
            let map = cue_mapping(doc, show, cue)?;
            let path = ["outputs".to_string()];
            if sends.is_empty() {
                remove_in(map, &path);
                return Ok(());
            }
            let mut all = Mapping::new();
            for (output, send) in sends {
                if all
                    .insert(Value::String(output.clone()), send_value(send))
                    .is_some()
                {
                    return Err(EditError(format!("output {output:?} is sent to twice")));
                }
            }
            set_in(map, &path, Value::Mapping(all), cue)
        }
        Edit::Levels { cue, level, sends } => {
            for (output, _) in sends {
                check_output(show, output)?;
            }
            let found = show
                .find(cue)
                .ok_or_else(|| EditError(format!("no cue {cue:?}")))?;
            if found.playback().is_none() {
                return Err(EditError(format!("{} has no sound", found.label())));
            }
            let map = cue_mapping(doc, show, cue)?;
            if let Some(db) = level {
                set_in(map, &["level".to_string()], level_value(*db), cue)?;
            }
            for (output, db) in sends {
                // Written as {level, matrix}: just its level; else the send is its level.
                let written_whole = key_of(map, "outputs")
                    .and_then(|k| map.get(&k))
                    .and_then(|o| o.as_mapping())
                    .and_then(|o| key_of(o, output).and_then(|k| o.get(&k)))
                    .is_some_and(Value::is_mapping);
                let mut at = vec!["outputs".to_string(), output.clone()];
                if written_whole {
                    at.push("level".to_string());
                }
                set_in(map, &at, level_value(*db), cue)?;
            }
            Ok(())
        }
        Edit::Insert { list, after, cue } => {
            if !cue.is_mapping() {
                return Err(EditError("a cue is a mapping".into()));
            }
            let (siblings, index) = match after {
                Some(after) => {
                    let place =
                        place(show, after).ok_or_else(|| EditError(format!("no cue {after:?}")))?;
                    let (parent, last) = place.split_at(place.len() - 1);
                    (siblings_mut(doc, parent, after)?, last[0] + 1)
                }
                None => {
                    let l = show
                        .cue_lists
                        .iter()
                        .position(|l| &l.id == list)
                        .ok_or_else(|| EditError(format!("no cue list {list:?}")))?;
                    let siblings = siblings_mut(doc, &[l], list)?;
                    let end = siblings.len();
                    (siblings, end)
                }
            };
            siblings.insert(index.min(siblings.len()), cue.clone());
            Ok(())
        }
        Edit::Delete { cue } => {
            let found = show
                .find(cue)
                .ok_or_else(|| EditError(format!("no cue {cue:?}")))?;
            let pointing = pointing_at(show, found);
            if !pointing.is_empty() {
                return Err(EditError(format!(
                    "{} can't be deleted: {} {} at it. Retarget or delete {} first.",
                    found.label(),
                    pointing.join(", "),
                    if pointing.len() == 1 {
                        "points"
                    } else {
                        "point"
                    },
                    if pointing.len() == 1 { "that" } else { "those" },
                )));
            }
            let place = place(show, cue).ok_or_else(|| EditError(format!("no cue {cue:?}")))?;
            let (parent, last) = place.split_at(place.len() - 1);
            let siblings = siblings_mut(doc, parent, cue)?;
            if last[0] >= siblings.len() {
                return Err(EditError(format!(
                    "cue {cue:?} isn't where the show says it is"
                )));
            }
            siblings.remove(last[0]);
            Ok(())
        }
        Edit::Send { cue, output, send } => {
            check_output(show, output)?;
            check_send_cue(show, cue)?;
            let map = cue_mapping(doc, show, cue)?;
            let path = ["outputs".to_string(), output.clone()];
            match send {
                Some(s) => set_in(map, &path, send_value(s), cue),
                None => {
                    remove_in(map, &path);
                    Ok(())
                }
            }
        }
    }
}

fn check_output(show: &Show, output: &str) -> Result<()> {
    if show.output(output).is_none() {
        return Err(EditError(format!(
            "the show has no audio output {output:?}"
        )));
    }
    Ok(())
}

fn check_send_cue(show: &Show, cue: &str) -> Result<()> {
    let found = show
        .find(cue)
        .ok_or_else(|| EditError(format!("no cue {cue:?}")))?;
    if found.playback().is_none() && !is_fade(found) {
        return Err(EditError(format!("{} has no sound to send", found.label())));
    }
    Ok(())
}

/// A field of a cue as the document has it (`notes`, say: fields the
/// player doesn't read are kept, and can be shown and edited).
pub fn cue_field<'a>(doc: &'a Value, show: &Show, id: &str, name: &str) -> Option<&'a Value> {
    let place = place(show, id)?;
    let mut at = doc.get("cue_lists")?.get(place[0])?;
    for &i in &place[1..] {
        at = at.get("cues")?.get(i)?;
    }
    let map = at.as_mapping()?;
    map.get(key_of(map, name)?)
}

fn is_fade(cue: &Cue) -> bool {
    matches!(cue.kind, crate::show::CueKind::Fade(_))
}

/// A send as cute writes it: a level alone, or {level, matrix}.
fn send_value(send: &SendEdit) -> Value {
    let Some(matrix) = &send.matrix else {
        return level_value(send.level);
    };
    let mut rows = Mapping::new();
    for (channel, sources) in matrix {
        let mut row = Mapping::new();
        for (file_channel, db) in sources {
            row.insert(
                Value::Number(u64::from(*file_channel).into()),
                level_value(*db),
            );
        }
        rows.insert(Value::String(channel.clone()), Value::Mapping(row));
    }
    let mut m = Mapping::new();
    m.insert("level".into(), level_value(send.level));
    m.insert("matrix".into(), Value::Mapping(rows));
    Value::Mapping(m)
}

/// Where a cue is: its list's index, then its index in each sequence down.
fn place(show: &Show, id: &str) -> Option<Vec<usize>> {
    fn within(cues: &[Cue], id: &str, path: &mut Vec<usize>) -> bool {
        for (i, cue) in cues.iter().enumerate() {
            path.push(i);
            if cue.id == id || within(cue.children(), id, path) {
                return true;
            }
            path.pop();
        }
        false
    }
    for (l, list) in show.cue_lists.iter().enumerate() {
        let mut path = vec![l];
        if within(&list.cues, id, &mut path) {
            return Some(path);
        }
    }
    None
}

/// The cues at a place in the document: `[list]` is a list's cues,
/// `[list, i, ...]` the cues of the group there (made if missing).
fn siblings_mut<'a>(doc: &'a mut Value, parent: &[usize], who: &str) -> Result<&'a mut Vec<Value>> {
    let lost = || EditError(format!("{who:?} isn't where the show says it is"));
    let mut at = doc
        .get_mut("cue_lists")
        .and_then(|l| l.get_mut(parent[0]))
        .ok_or_else(lost)?;
    for &i in &parent[1..] {
        at = at
            .get_mut("cues")
            .and_then(|c| c.get_mut(i))
            .ok_or_else(lost)?;
    }
    let map = at.as_mapping_mut().ok_or_else(lost)?;
    let key = key_of(map, "cues").unwrap_or_else(|| Value::String("cues".into()));
    match map
        .entry(key)
        .or_insert_with(|| Value::Sequence(Vec::new()))
    {
        Value::Sequence(cues) => Ok(cues),
        _ => Err(lost()),
    }
}

/// Cues outside `cue` (and a group's cues) that point into it: by target or trigger.
fn pointing_at(show: &Show, cue: &Cue) -> Vec<String> {
    fn ids<'a>(cue: &'a Cue, out: &mut Vec<&'a str>) {
        out.push(&cue.id);
        for c in cue.children() {
            ids(c, out);
        }
    }
    let mut inside = Vec::new();
    ids(cue, &mut inside);
    show.walk()
        .into_iter()
        .filter(|c| !inside.contains(&c.id.as_str()))
        .filter(|c| {
            let target = match &c.kind {
                CueKind::Start { target }
                | CueKind::Stop { target }
                | CueKind::Pause { target } => Some(target),
                CueKind::Fade(f) => Some(&f.target),
                _ => None,
            };
            target.is_some_and(|t| inside.contains(&t.as_str()))
                || c.triggers.iter().any(|t| match t {
                    Trigger::Cue { cue, .. } => inside.contains(&cue.as_str()),
                    _ => false,
                })
        })
        .map(|c| c.label())
        .collect()
}

/// A number for a cue added after `after` in `list` (at its end if None):
/// after 3, 4 if that's free and comes before the next numbered cue, else
/// one between (3.5). "" if none fits in three decimals.
pub fn next_number(show: &Show, list: &str, after: Option<&str>) -> String {
    let Some(l) = show.cue_lists.iter().find(|l| l.id == list) else {
        return String::new();
    };
    fn flat<'a>(cues: &'a [Cue], out: &mut Vec<&'a Cue>) {
        for c in cues {
            out.push(c);
            flat(c.children(), out);
        }
    }
    let mut cues = Vec::new();
    flat(&l.cues, &mut cues);
    let numeric = |c: &Cue| {
        c.number
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|n| n.is_finite())
    };
    // Past `after` and its group's cues.
    let at = after
        .and_then(|a| cues.iter().position(|c| c.id == a))
        .map(|i| {
            let mut inside = Vec::new();
            flat(cues[i].children(), &mut inside);
            i + inside.len()
        });
    let (before, rest) = match at {
        Some(i) => cues.split_at(i + 1),
        None => (&cues[..], &[][..]),
    };
    let low = before.iter().rev().find_map(|c| numeric(c)).unwrap_or(0.0);
    let high = rest.iter().find_map(|c| numeric(c));
    let used: Vec<f64> = show.walk().into_iter().filter_map(numeric).collect();
    for decimals in 0..=3 {
        let step = 10f64.powi(-decimals);
        let first = (low / step + 1e-9).floor() as i64 + 1;
        let last = match high {
            Some(h) => (h / step - 1e-9).ceil() as i64 - 1,
            None => first + 9,
        };
        if first > last {
            continue;
        }
        // The whole number next, or the middle of the gap.
        let mut tries: Vec<i64> = if decimals == 0 {
            (first..=last).collect()
        } else {
            let mid = (first + last) / 2;
            let mut t = vec![mid];
            t.extend((first..=last).filter(|&k| k != mid));
            t
        };
        tries.retain(|&k| !used.iter().any(|u| (u - k as f64 * step).abs() < 1e-9));
        if let Some(&k) = tries.first() {
            return format!("{:.*}", decimals as usize, k as f64 * step);
        }
    }
    String::new()
}

/// A new cue's id: random, in UUID form, as cute's editor makes them.
pub fn new_id() -> String {
    use std::hash::{BuildHasher, RandomState};
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let n = COUNT.fetch_add(1, Ordering::Relaxed);
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let random = RandomState::new();
    let mut bytes = [0u8; 16];
    bytes[..8].copy_from_slice(&random.hash_one((t, n, 1u8)).to_le_bytes());
    bytes[8..].copy_from_slice(&random.hash_one((t, n, 2u8)).to_le_bytes());
    bytes[6] = (bytes[6] & 0x0f) | 0x40; // version 4
    bytes[8] = (bytes[8] & 0x3f) | 0x80; // variant
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}

/// A new cue's mapping as cute writes one: type, id, then number, file,
/// target when given; a group gets an empty `cues`.
pub fn new_cue(
    kind: &str,
    id: &str,
    number: &str,
    file: Option<&str>,
    target: Option<&str>,
) -> Value {
    let mut m = Mapping::new();
    m.insert("type".into(), kind.into());
    m.insert("id".into(), id.into());
    if !number.is_empty() {
        m.insert("number".into(), number.into());
    }
    if let Some(f) = file {
        m.insert("file".into(), f.into());
    }
    if let Some(t) = target {
        m.insert("target".into(), t.into());
    }
    if kind == "group" {
        m.insert("cues".into(), Value::Sequence(Vec::new()));
    }
    Value::Mapping(m)
}

/// A cue's mapping in the document.
fn cue_mapping<'a>(doc: &'a mut Value, show: &Show, id: &str) -> Result<&'a mut Mapping> {
    let place = place(show, id).ok_or_else(|| EditError(format!("no cue {id:?}")))?;
    let lost = || EditError(format!("cue {id:?} isn't where the show says it is"));
    let mut at = doc
        .get_mut("cue_lists")
        .and_then(|l| l.get_mut(place[0]))
        .ok_or_else(lost)?;
    for &i in &place[1..] {
        at = at
            .get_mut("cues")
            .and_then(|c| c.get_mut(i))
            .ok_or_else(lost)?;
    }
    match at {
        Value::Mapping(m) => Ok(m),
        _ => Err(lost()),
    }
}

/// The key in `map` written as `name` (a string, or a number like 1 for "1").
fn key_of(map: &Mapping, name: &str) -> Option<Value> {
    map.keys()
        .find(|k| match k {
            Value::String(s) => s == name,
            Value::Number(n) => n.to_string() == name,
            Value::Bool(b) => b.to_string() == name,
            _ => false,
        })
        .cloned()
}

fn set_in(map: &mut Mapping, path: &[String], value: Value, cue: &str) -> Result<()> {
    let (name, rest) = path.split_first().expect("a path");
    let key = key_of(map, name).unwrap_or_else(|| Value::String(name.clone()));
    if rest.is_empty() {
        // An existing key keeps its place in the mapping.
        map.insert(key, value);
        return Ok(());
    }
    let inner = map
        .entry(key)
        .or_insert_with(|| Value::Mapping(Mapping::new()));
    match inner {
        Value::Mapping(m) => set_in(m, rest, value, cue),
        _ => Err(EditError(format!(
            "cue {cue:?}: {name} isn't a mapping, so it has no {}",
            rest.join(".")
        ))),
    }
}

/// Remove the field at `path`; then any mapping on the way it left empty.
fn remove_in(map: &mut Mapping, path: &[String]) {
    let (name, rest) = path.split_first().expect("a path");
    let Some(key) = key_of(map, name) else {
        return;
    };
    if rest.is_empty() {
        map.shift_remove(&key);
        return;
    }
    if let Some(Value::Mapping(inner)) = map.get_mut(&key) {
        remove_in(inner, rest);
        if inner.is_empty() {
            map.shift_remove(&key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::show::CueKind;

    const SHOW: &str = "cute: 1
title: Edits
notes_for_crew: kept as it is   # the player doesn't read this
audio:
  outputs: [{id: mains, channels: [L, R]}, {id: fx, channels: 1}]
cue_lists:
  - id: main
    cues:
      - {type: audio, id: a, file: a.wav, level: -6, outputs: {mains: 0}}
      - type: group
        id: g
        cues:
          - {type: audio, file: b.wav}
      - {type: fade, id: f, target: a, level: -20, duration: 3}
";

    fn doc() -> Document {
        Document::parse(SHOW).unwrap()
    }

    fn field(cue: &str, path: &[&str], value: Option<Value>) -> Edit {
        Edit::Field {
            cue: cue.into(),
            path: path.iter().map(|s| s.to_string()).collect(),
            value,
        }
    }

    fn level(show: &Show, cue: &str) -> f64 {
        show.find(cue).unwrap().playback().unwrap().level
    }

    #[test]
    fn a_field_changes_and_everything_else_is_kept() {
        let mut d = doc();
        d.apply(&field("a", &["level"], Some(level_value(-3.0))))
            .unwrap();
        assert_eq!(level(d.show(), "a"), -3.0);
        assert!(d.changed());
        let text = serde_yaml_ng::to_string(d.value()).unwrap();
        assert!(text.contains("notes_for_crew: kept as it is"), "{text}");
        assert!(text.contains("level: -3\n"), "{text}");
        // Keys stay in their places.
        let a = &d.value()["cue_lists"][0]["cues"][0];
        let keys: Vec<&str> = a
            .as_mapping()
            .unwrap()
            .keys()
            .filter_map(|k| k.as_str())
            .collect();
        assert_eq!(keys, ["type", "id", "file", "level", "outputs"]);
    }

    #[test]
    fn a_cue_without_an_id_is_found_by_its_place() {
        let mut d = doc();
        let id = match &d.show().find("g").unwrap().kind {
            CueKind::Group { cues, .. } => cues[0].id.clone(),
            _ => unreachable!(),
        };
        d.apply(&field(&id, &["pre_wait"], Some(number_value(1.5))))
            .unwrap();
        assert_eq!(d.show().find(&id).unwrap().pre_wait, 1.5);
        assert_eq!(
            d.value()["cue_lists"][0]["cues"][1]["cues"][0]["pre_wait"],
            1.5
        );
        assert!(
            d.value()["cue_lists"][0]["cues"][1]["cues"][0]
                .get("id")
                .is_none(),
            "no id written"
        );
    }

    #[test]
    fn sends_are_written_as_cute_writes_them() {
        let mut d = doc();
        let send = |output: &str, send: Option<SendEdit>| Edit::Send {
            cue: "a".into(),
            output: output.into(),
            send,
        };
        d.apply(&send(
            "fx",
            Some(SendEdit {
                level: f64::NEG_INFINITY,
                matrix: Some(vec![("1".into(), vec![(1, -3.0), (2, -3.0)])]),
            }),
        ))
        .unwrap();
        let outputs = &d.value()["cue_lists"][0]["cues"][0]["outputs"];
        assert_eq!(outputs["mains"], 0);
        assert_eq!(outputs["fx"]["level"], "-inf");
        assert_eq!(outputs["fx"]["matrix"]["1"][1], -3);
        let p = d.show().find("a").unwrap().playback().unwrap().clone();
        assert_eq!(p.outputs.len(), 2);
        assert_eq!(
            p.outputs[1].1.matrix.as_ref().unwrap()[0].1,
            [(1, -3.0), (2, -3.0)]
        );

        // Back to a plain level; then both removed: outputs goes.
        d.apply(&send(
            "fx",
            Some(SendEdit {
                level: -10.0,
                matrix: None,
            }),
        ))
        .unwrap();
        assert_eq!(d.value()["cue_lists"][0]["cues"][0]["outputs"]["fx"], -10);
        d.apply(&send("fx", None)).unwrap();
        d.apply(&send("mains", None)).unwrap();
        assert!(
            d.value()["cue_lists"][0]["cues"][0]
                .get("outputs")
                .is_none()
        );
        assert!(
            d.show()
                .find("a")
                .unwrap()
                .playback()
                .unwrap()
                .outputs
                .is_empty()
        );
    }

    #[test]
    fn all_sends_at_once_in_their_order() {
        let mut d = doc();
        let plain = |level: f64| SendEdit {
            level,
            matrix: None,
        };
        // A cue that plays to the first output by default gets two sends: one undo.
        let id = match &d.show().find("g").unwrap().kind {
            CueKind::Group { cues, .. } => cues[0].id.clone(),
            _ => unreachable!(),
        };
        d.apply(&Edit::Sends {
            cue: id.clone(),
            sends: vec![("mains".into(), plain(0.0)), ("fx".into(), plain(-6.0))],
        })
        .unwrap();
        let outputs = d.cue_field(&id, "outputs").unwrap().as_mapping().unwrap();
        let keys: Vec<&str> = outputs.keys().filter_map(|k| k.as_str()).collect();
        assert_eq!(keys, ["mains", "fx"]);
        assert_eq!(outputs["fx"], -6);
        d.undo();
        assert!(d.cue_field(&id, "outputs").is_none());
        assert!(!d.changed());
        d.redo();
        // None: back to the default.
        d.apply(&Edit::Sends {
            cue: id.clone(),
            sends: vec![],
        })
        .unwrap();
        assert!(d.cue_field(&id, "outputs").is_none());
        // Refused: twice to one output, an output the show hasn't, a cue with no sound.
        let twice = Edit::Sends {
            cue: "a".into(),
            sends: vec![("fx".into(), plain(0.0)), ("fx".into(), plain(-3.0))],
        };
        assert!(d.apply(&twice).unwrap_err().0.contains("twice"));
        let missing = Edit::Sends {
            cue: "a".into(),
            sends: vec![("sub".into(), plain(0.0))],
        };
        assert!(d.apply(&missing).unwrap_err().0.contains("no audio output"));
        // A field the player doesn't read is there to show.
        assert_eq!(d.cue_field("a", "file").unwrap(), "a.wav");
        assert!(d.cue_field("a", "notes").is_none());
    }

    fn ids(show: &Show) -> Vec<String> {
        show.walk().iter().map(|c| c.id.clone()).collect()
    }

    #[test]
    fn cues_are_inserted_after_one_at_its_level_or_at_the_end() {
        let mut d = doc();
        let g1 = ids(d.show())[2].clone(); // the group's cue (given an id when loaded)
        d.apply(&Edit::Insert {
            list: "main".into(),
            after: Some("a".into()),
            cue: new_cue("memo", "m1", "1.5", None, None),
        })
        .unwrap();
        d.apply(&Edit::Insert {
            list: "main".into(),
            after: Some(g1.clone()),
            cue: new_cue("wait", "w", "", None, None),
        })
        .unwrap();
        d.apply(&Edit::Insert {
            list: "main".into(),
            after: None,
            cue: new_cue("stop", "s", "9", None, Some("a")),
        })
        .unwrap();
        assert_eq!(ids(d.show()), ["a", "m1", "g", g1.as_str(), "w", "f", "s"]);
        let m1 = &d.value()["cue_lists"][0]["cues"][1];
        assert_eq!(
            (m1["type"].as_str(), m1["number"].as_str()),
            (Some("memo"), Some("1.5"))
        );
        assert!(d.value()["cue_lists"][0]["cues"][2]["cues"][1]["type"] == "wait");
        // One undo each; a cue the loader refuses isn't added.
        d.undo();
        assert!(d.show().find("s").is_none());
        let bad = Edit::Insert {
            list: "main".into(),
            after: None,
            cue: new_cue("fade", "a", "", None, Some("a")),
        };
        assert!(d.apply(&bad).unwrap_err().0.contains("duplicate id"));
    }

    #[test]
    fn a_cue_others_point_at_isnt_deleted() {
        let mut d = Document::parse(
            "cute: 1
cue_lists: [{id: main, cues: [
  {type: audio, id: a, number: 1, name: Rain, file: a.wav},
  {type: group, id: g, number: 2, cues: [{type: memo, id: inner}]},
  {type: fade, id: f, number: 3, target: a, level: -10},
  {type: memo, id: t, number: 4, triggers: [{type: cue, cue: inner, event: end}]}]}]",
        )
        .unwrap();
        let err = d.apply(&Edit::Delete { cue: "a".into() }).unwrap_err();
        assert!(
            err.0
                .contains("cue 1 \"Rain\" can't be deleted: cue 3 points at it"),
            "{err}"
        );
        // A group whose cue is pointed at, by a trigger.
        let err = d.apply(&Edit::Delete { cue: "g".into() }).unwrap_err();
        assert!(err.0.contains("cue 4 points at it"), "{err}");
        assert!(!d.changed());
        // The pointing cues go first, then the rest can.
        d.apply(&Edit::Delete { cue: "f".into() }).unwrap();
        d.apply(&Edit::Delete { cue: "t".into() }).unwrap();
        d.apply(&Edit::Delete { cue: "g".into() }).unwrap();
        d.apply(&Edit::Delete { cue: "a".into() }).unwrap();
        assert!(ids(d.show()).is_empty());
        d.undo();
        d.undo();
        assert_eq!(ids(d.show()), ["a", "g", "inner"]);
    }

    #[test]
    fn new_numbers_fit_after_the_cue() {
        let show = crate::show::load_str(
            "cute: 1
cue_lists: [{id: main, cues: [
  {type: memo, id: a, number: 1}, {type: memo, id: b, number: 2},
  {type: memo, id: c, number: 3}, {type: memo, id: d, number: 3.5},
  {type: group, id: g, number: 5, cues: [{type: memo, id: e, number: 5.1}]},
  {type: memo, id: x}]}]",
        )
        .unwrap();
        let n = |after: Option<&str>| next_number(&show, "main", after);
        assert_eq!(n(Some("a")), "1.5"); // 2 is taken
        assert_eq!(n(Some("c")), "3.2"); // between 3 and 3.5
        assert_eq!(n(Some("d")), "4");
        assert_eq!(n(Some("g")), "6"); // past the group's cues
        assert_eq!(n(Some("x")), "6"); // x has none: after the last that has
        assert_eq!(n(None), "6");
        assert_eq!(n(Some("e")), "6"); // after 5.1 with nothing numbered past it
        let id = new_id();
        assert_eq!((id.len(), &id[14..15]), (36, "4"));
        assert_ne!(new_id(), new_id());
    }

    #[test]
    fn playback_and_picture_fields_as_the_window_sends_them() {
        let mut d = Document::parse(
            "cute: 1
video: {stages: [{id: main, width: 1920, height: 1080}, {id: back, width: 800, height: 600}]}
cue_lists: [{id: main, cues: [
  {type: audio, id: a, file: a.wav},
  {type: video, id: v, file: v.mp4},
  {type: image, id: i, file: i.png}]}]",
        )
        .unwrap();
        let json = |s: &str| Some(from_json(&serde_json::from_str(s).unwrap()));
        for (cue, path, value) in [
            ("a", "start", json("\"1:02.5\"")),
            ("a", "end", json("70")),
            ("a", "play_count", json("3")),
            ("a", "loop", json("true")),
            ("a", "rate", json("1.5")),
            ("a", "preserve_pitch", json("false")),
            ("a", "fade_in", json("\"500ms\"")),
            ("v", "position", json("{\"x\": 10, \"y\": -5}")),
            ("v", "scale", json("0.5")),
            ("v", "stage", json("\"back\"")),
            ("v", "fit", json("\"fill\"")),
            ("v", "hold_last_frame", json("true")),
            ("i", "scale", json("{\"x\": 2, \"y\": 1}")),
            ("i", "layer", json("7")),
            ("i", "opacity", json("40")),
            ("i", "duration", json("4")),
        ] {
            d.apply(&field(cue, &[path], value))
                .unwrap_or_else(|e| panic!("{cue}.{path}: {e}"));
        }
        let show = d.show();
        let a = show.find("a").unwrap().playback().unwrap();
        assert_eq!(
            (a.start, a.end, a.play_count, a.looped),
            (62.5, Some(70.0), 3, true)
        );
        assert_eq!(
            (a.rate, a.preserve_pitch, a.media.fade_in),
            (1.5, false, 0.5)
        );
        let CueKind::Video {
            visual,
            hold_last_frame,
            ..
        } = &show.find("v").unwrap().kind
        else {
            unreachable!()
        };
        assert_eq!((visual.position, visual.scale), ((10.0, -5.0), (0.5, 0.5)));
        assert_eq!(
            (visual.stage.as_deref(), visual.fit.name(), *hold_last_frame),
            (Some("back"), "fill", true)
        );
        let CueKind::Image {
            visual, duration, ..
        } = &show.find("i").unwrap().kind
        else {
            unreachable!()
        };
        assert_eq!(
            (visual.scale, visual.layer, visual.opacity, *duration),
            ((2.0, 1.0), Some(7), 40.0, Some(4.0))
        );
        // Written as cute writes them.
        let v = &d.value()["cue_lists"][0]["cues"][1];
        assert_eq!(v["position"]["x"], 10);
        assert_eq!(v["scale"], 0.5);
        // What the loader refuses isn't made.
        for (cue, path, value) in [
            ("a", "end", json("1")),
            ("a", "rate", json("0")),
            ("a", "play_count", json("0")),
            ("i", "layer", json("2000")),
            ("v", "scale", json("0")),
        ] {
            assert!(
                d.apply(&field(cue, &[path], value)).is_err(),
                "{cue}.{path}"
            );
        }
    }

    #[test]
    fn levels_keep_each_sends_matrix_in_one_undo() {
        let mut d = doc();
        d.apply(&Edit::Send {
            cue: "a".into(),
            output: "fx".into(),
            send: Some(SendEdit {
                level: 0.0,
                matrix: Some(vec![("1".into(), vec![(1, -3.0)])]),
            }),
        })
        .unwrap();
        d.apply(&Edit::Levels {
            cue: "a".into(),
            level: Some(-2.5),
            sends: vec![("mains".into(), -4.0), ("fx".into(), f64::NEG_INFINITY)],
        })
        .unwrap();
        let a = &d.value()["cue_lists"][0]["cues"][0];
        assert_eq!(a["level"], -2.5);
        assert_eq!(a["outputs"]["mains"], -4);
        assert_eq!(a["outputs"]["fx"]["level"], "-inf");
        assert_eq!(a["outputs"]["fx"]["matrix"]["1"][1], -3);
        d.undo();
        let a = &d.value()["cue_lists"][0]["cues"][0];
        assert_eq!(
            (a["level"].clone(), a["outputs"]["mains"].clone()),
            (Value::from(-6), Value::from(0))
        );

        // A cue playing to the first output by default gets that send written.
        let id = match &d.show().find("g").unwrap().kind {
            CueKind::Group { cues, .. } => cues[0].id.clone(),
            _ => unreachable!(),
        };
        d.apply(&Edit::Levels {
            cue: id.clone(),
            level: None,
            sends: vec![("mains".into(), -9.0)],
        })
        .unwrap();
        assert_eq!(d.cue_field(&id, "outputs").unwrap()["mains"], -9);
        assert!(d.cue_field(&id, "level").is_none());
        let not_sound = Edit::Levels {
            cue: "f".into(),
            level: Some(0.0),
            sends: vec![],
        };
        assert!(d.apply(&not_sound).unwrap_err().0.contains("has no sound"));
    }

    #[test]
    fn edits_that_wouldnt_load_are_refused() {
        let mut d = doc();
        let err = d
            .apply(&field("a", &["level"], Some(level_value(30.0))))
            .unwrap_err();
        assert!(err.0.contains("+24 dB limit"), "{err}");
        assert!(!d.changed(), "nothing changed");
        let err = d
            .apply(&Edit::Send {
                cue: "a".into(),
                output: "sub".into(),
                send: None,
            })
            .unwrap_err();
        assert!(err.0.contains("no audio output \"sub\""), "{err}");
        let err = d
            .apply(&field("a", &["level", "x"], Some(number_value(1.0))))
            .unwrap_err();
        assert!(err.0.contains("level isn't a mapping"), "{err}");
        let err = d.apply(&field("nope", &["level"], None)).unwrap_err();
        assert!(err.0.contains("no cue \"nope\""), "{err}");
        let err = d
            .apply(&field("a", &["type"], Some("memo".into())))
            .unwrap_err();
        assert!(
            err.0.contains("a cue's type can't be changed here"),
            "{err}"
        );
    }

    #[test]
    fn undo_and_redo_and_what_counts_as_changed() {
        let mut d = doc();
        d.apply(&field("f", &["duration"], Some(number_value(8.0))))
            .unwrap();
        d.apply(&field("a", &["level"], Some(level_value(-1.0))))
            .unwrap();
        d.saved();
        assert!(!d.changed());
        assert_eq!(level(d.undo().unwrap(), "a"), -6.0);
        assert!(d.changed(), "undone past the save");
        assert_eq!(level(d.redo().unwrap(), "a"), -1.0);
        assert!(!d.changed(), "back where it was saved");
        d.undo();
        d.undo();
        assert!(d.undo().is_none());
        let fade = |s: &Show| match &s.find("f").unwrap().kind {
            CueKind::Fade(f) => f.duration,
            _ => unreachable!(),
        };
        assert_eq!(fade(d.show()), 3.0);
        // A new edit drops what could be redone.
        d.apply(&field("f", &["curve"], Some("linear".into())))
            .unwrap();
        assert!(!d.can_redo());
        // Making no difference isn't an edit.
        let before = d.can_undo();
        d.apply(&field("f", &["curve"], Some("linear".into())))
            .unwrap();
        assert_eq!(d.can_undo(), before);
        assert_eq!(d.undo.len(), 1);
    }
}
