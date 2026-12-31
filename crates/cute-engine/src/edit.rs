//! Editing a show: changes to its document (the show file's whole contents,
//! every field kept, not just what the player reads), each checked by
//! loading the result. With undo and redo; writing the file is the caller's.
//!
//! A cue is found by its id in the loaded show, then at the same place in
//! the document (the show keeps the document's order, one cue for one), so
//! cues without an id in the file (given one when loaded) can be edited too.
//! Most edits change fields; `Insert` and `Delete` change which cues there are.

use crate::setup;
pub use crate::setup::Part;
use crate::show::{Cue, CueKind, CueList, Matrix, Show, Trigger};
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
    /// Set the same field of several cues, as `Field` does one (one undo).
    FieldAll {
        cues: Vec<String>,
        path: Vec<String>,
        value: Option<Value>,
    },
    /// Set the same field of several cues, each to its own value (one undo):
    /// a change made relative to each cue's value.
    FieldEach {
        path: Vec<String>,
        values: Vec<(String, Option<Value>)>,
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
    /// Move a cue (a group with its cues) to another place, in its list or
    /// another.
    Move { cue: String, to: Spot },
    /// Put a cue in a new group, where the cue was: `group` is the group's
    /// mapping (type and id included; its cues are the cue).
    Group { cue: String, group: Value },
    /// Replace a group with its cues. Refused while other cues point at the
    /// group itself; what was the group's own (its wait, triggers) goes.
    Ungroup { group: String },
    /// Add cues one after another (each its whole mapping), as `Insert` does
    /// one.
    InsertAll {
        list: String,
        after: Option<String>,
        cues: Vec<Value>,
    },
    /// Add cues one after another at a spot: just before or after a cue (at
    /// its level), or last in a group; at the end of `list` if None.
    InsertAt {
        list: String,
        to: Option<Spot>,
        cues: Vec<Value>,
    },
    /// Delete several cues (one undo), each a group with its cues. Pointers
    /// from among them don't count; any other refuses it, naming them.
    DeleteAll { cues: Vec<String> },
    /// Move several cues to one place, together, in the order they were in
    /// (one undo). Onto one of them: the others gather round it.
    MoveAll { cues: Vec<String>, to: Spot },
    /// Put several cues in one new group, where the first of them was.
    GroupAll { cues: Vec<String>, group: Value },
    /// Replace several groups with their cues.
    UngroupAll { groups: Vec<String> },
    /// Set a cue's keyboard shortcut: its first hotkey trigger's key (one
    /// is added if it has none). None removes that trigger. Its other
    /// triggers are kept. The key is checked as cute checks it.
    Hotkey { cue: String, key: Option<String> },
    /// Set a media cue's file. Its `source` and `sha256`, which were about
    /// the file it had, go.
    File { cue: String, file: String },
    /// Set the show's title or media folder (`title`, `media_dir`); None
    /// removes it. (These and the setup edits below: see [`crate::setup`].)
    Setting { name: String, value: Option<Value> },
    /// Add an audio output or device (its whole mapping, id included), last.
    AddPart { part: Part, item: Value },
    /// Set a field of an output or device (`["name"]`, `["routes"]`); None
    /// removes it. `["id"]` renames it, and what uses it follows.
    PartField {
        part: Part,
        id: String,
        path: Vec<String>,
        value: Option<Value>,
    },
    /// Delete an output or device; an output cues send to is refused.
    DeletePart { part: Part, id: String },
    /// Move an output or device one place up or down.
    MovePart { part: Part, id: String, up: bool },
    /// Add a cue list (its whole mapping: id, name, cues), last.
    AddList { list: Value },
    /// Set a cue list's name; None (or blank) removes it.
    ListName { list: String, name: Option<String> },
    /// Delete a cue list with its cues. Refused for the show's last list,
    /// and while cues in other lists point at its cues, naming them.
    DeleteList { list: String },
}

/// Where a moved cue goes: just before or after another cue, at that
/// cue's level, or last in a group.
#[derive(Debug, Clone, PartialEq)]
pub enum Spot {
    Before(String),
    After(String),
    Into(String),
}

impl Edit {
    /// Whether it changes which cues there are, or where.
    pub fn is_structural(&self) -> bool {
        matches!(
            self,
            Edit::Insert { .. }
                | Edit::Delete { .. }
                | Edit::Move { .. }
                | Edit::Group { .. }
                | Edit::Ungroup { .. }
                | Edit::InsertAll { .. }
                | Edit::InsertAt { .. }
                | Edit::DeleteAll { .. }
                | Edit::MoveAll { .. }
                | Edit::GroupAll { .. }
                | Edit::UngroupAll { .. }
                | Edit::AddList { .. }
                | Edit::DeleteList { .. }
        )
    }

    /// Whether it changes the show's setup rather than a cue.
    pub fn is_setup(&self) -> bool {
        matches!(
            self,
            Edit::Setting { .. }
                | Edit::AddPart { .. }
                | Edit::PartField { .. }
                | Edit::DeletePart { .. }
                | Edit::MovePart { .. }
        )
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
        if edit.is_setup() {
            // Refuse what it would break (not what was already so).
            let before = setup::problems(&self.show);
            let new: Vec<String> = setup::problems(&show)
                .into_iter()
                .filter(|p| !before.contains(p))
                .collect();
            if !new.is_empty() {
                return Err(EditError(new.join("; ")));
            }
        }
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

/// Set (None: remove) a field of a cue: what `Edit::Field` does.
fn set_field(
    doc: &mut Value,
    show: &Show,
    cue: &str,
    path: &[String],
    value: Option<&Value>,
) -> Result<()> {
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

/// Make an edit to a show's document; `show` is the show loaded from it
/// (to find cues by id). Doesn't check that the result loads.
pub fn apply(doc: &mut Value, show: &Show, edit: &Edit) -> Result<()> {
    match edit {
        Edit::Field { cue, path, value } => set_field(doc, show, cue, path, value.as_ref()),
        Edit::Hotkey { cue, key } => {
            let key = key
                .as_deref()
                .map(crate::show::check_key)
                .transpose()
                .map_err(EditError)?;
            let map = cue_mapping(doc, show, cue)?;
            let mut triggers: Vec<Value> = map
                .get("triggers")
                .and_then(Value::as_sequence)
                .cloned()
                .unwrap_or_default();
            let at = triggers
                .iter()
                .position(|t| t.get("type").and_then(Value::as_str) == Some("hotkey"));
            match (at, key) {
                (Some(i), Some(key)) => {
                    if let Some(m) = triggers[i].as_mapping_mut() {
                        m.insert("key".into(), key.into());
                    }
                }
                (None, Some(key)) => {
                    let mut m = Mapping::new();
                    m.insert("type".into(), "hotkey".into());
                    m.insert("key".into(), key.into());
                    triggers.push(Value::Mapping(m));
                }
                (Some(i), None) => {
                    triggers.remove(i);
                }
                (None, None) => {}
            }
            if triggers.is_empty() {
                map.remove("triggers");
            } else {
                map.insert("triggers".into(), Value::Sequence(triggers));
            }
            Ok(())
        }
        Edit::FieldAll { cues, path, value } => {
            if cues.is_empty() {
                return Err(EditError("which cues?".into()));
            }
            // A field moves no cue, so each is found where the show has it.
            for cue in cues {
                set_field(doc, show, cue, path, value.as_ref())?;
            }
            Ok(())
        }
        Edit::FieldEach { path, values } => {
            if values.is_empty() {
                return Err(EditError("which cues?".into()));
            }
            for (cue, value) in values {
                set_field(doc, show, cue, path, value.as_ref())?;
            }
            Ok(())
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
            insert_all(doc, show, list, after.as_deref(), std::slice::from_ref(cue))
        }
        Edit::InsertAll { list, after, cues } => {
            insert_all(doc, show, list, after.as_deref(), cues)
        }
        Edit::InsertAt { list, to, cues } => insert_at(doc, show, list, to.as_ref(), cues),
        Edit::Delete { cue } => delete_all(doc, show, std::slice::from_ref(cue)),
        Edit::DeleteAll { cues } => delete_all(doc, show, cues),
        Edit::Move { cue, to } => move_all(doc, show, std::slice::from_ref(cue), to),
        Edit::MoveAll { cues, to } => move_all(doc, show, cues, to),
        Edit::Group { cue, group } => group_all(doc, show, std::slice::from_ref(cue), group),
        Edit::GroupAll { cues, group } => group_all(doc, show, cues, group),
        Edit::Ungroup { group } => ungroup_all(doc, show, std::slice::from_ref(group)),
        Edit::UngroupAll { groups } => ungroup_all(doc, show, groups),
        Edit::File { cue, file } => {
            let found = show
                .find(cue)
                .ok_or_else(|| EditError(format!("no cue {cue:?}")))?;
            if found.media().is_none() {
                return Err(EditError(format!("{} has no file", found.label())));
            }
            if file.trim().is_empty() {
                return Err(EditError("which file?".into()));
            }
            let map = cue_mapping(doc, show, cue)?;
            set_in(map, &["file".to_string()], file.as_str().into(), cue)?;
            remove_in(map, &["source".to_string()]);
            remove_in(map, &["sha256".to_string()]);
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
        Edit::Setting { name, value } => setup::setting(doc, name, value.as_ref()),
        Edit::AddPart { part, item } => setup::add(doc, show, *part, item),
        Edit::PartField {
            part,
            id,
            path,
            value,
        } => setup::field(doc, show, *part, id, path, value.as_ref()),
        Edit::DeletePart { part, id } => setup::delete(doc, show, *part, id),
        Edit::MovePart { part, id, up } => setup::move_part(doc, *part, id, *up),
        Edit::AddList { list } => {
            if !list.is_mapping() {
                return Err(EditError("a cue list is a mapping".into()));
            }
            lists_mut(doc)?.push(list.clone());
            Ok(())
        }
        Edit::ListName { list, name } => {
            let i = list_index(show, list)?;
            let map = lists_mut(doc)?
                .get_mut(i)
                .and_then(Value::as_mapping_mut)
                .ok_or_else(|| lost(list))?;
            let path = ["name".to_string()];
            match name.as_deref().map(str::trim) {
                Some(name) if !name.is_empty() => set_in(map, &path, name.into(), list),
                _ => {
                    remove_in(map, &path);
                    Ok(())
                }
            }
        }
        Edit::DeleteList { list } => {
            let i = list_index(show, list)?;
            let found = &show.cue_lists[i];
            let label = list_label(found);
            if show.cue_lists.len() == 1 {
                return Err(EditError(format!(
                    "{label} can't be deleted: a show needs a cue list"
                )));
            }
            let mut inside = vec![found.id.as_str()];
            for cue in &found.cues {
                ids_in(cue, &mut inside);
            }
            refuse_pointers(show, &label, &inside, "deleted")?;
            lists_mut(doc)?.remove(i);
            Ok(())
        }
    }
}

/// The cues `ids` name, each once, in the order they're in the show, with
/// where each is. A cue inside another of them is left out: it goes with
/// that one.
pub fn outermost(show: &Show, ids: &[String]) -> Result<Vec<(String, Vec<usize>)>> {
    if ids.is_empty() {
        return Err(EditError("which cues?".into()));
    }
    let mut found: Vec<(String, Vec<usize>)> = Vec::new();
    for id in ids {
        let at = place(show, id).ok_or_else(|| EditError(format!("no cue {id:?}")))?;
        if !found.iter().any(|(_, p)| *p == at) {
            found.push((id.clone(), at));
        }
    }
    found.sort_by(|a, b| a.1.cmp(&b.1));
    let all: Vec<Vec<usize>> = found.iter().map(|(_, p)| p.clone()).collect();
    found.retain(|(_, p)| {
        !all.iter()
            .any(|q| q.len() < p.len() && p[..q.len()] == q[..])
    });
    Ok(found)
}

/// A place in the document after the cue at `gone` is taken out: later
/// cues at its level, and what's in them, move up one.
fn shift_up(at: &mut [usize], gone: &[usize]) {
    let n = gone.len();
    if at.len() >= n && at[..n - 1] == gone[..n - 1] && at[n - 1] > gone[n - 1] {
        at[n - 1] -= 1;
    }
}

/// Cues added one after another just after `after`, at its level; with no
/// `after`, at the end of `list`.
fn insert_all(
    doc: &mut Value,
    show: &Show,
    list: &str,
    after: Option<&str>,
    cues: &[Value],
) -> Result<()> {
    if cues.iter().any(|c| !c.is_mapping()) {
        return Err(EditError("a cue is a mapping".into()));
    }
    let (siblings, index) = match after {
        Some(after) => {
            let place = place(show, after).ok_or_else(|| EditError(format!("no cue {after:?}")))?;
            let (parent, last) = place.split_at(place.len() - 1);
            (siblings_mut(doc, parent, after)?, last[0] + 1)
        }
        None => {
            let l = list_index(show, list)?;
            let siblings = siblings_mut(doc, &[l], list)?;
            let end = siblings.len();
            (siblings, end)
        }
    };
    let at = index.min(siblings.len());
    siblings.splice(at..at, cues.iter().cloned());
    Ok(())
}

/// Insert cues at a spot (see [`Edit::InsertAt`]).
fn insert_at(
    doc: &mut Value,
    show: &Show,
    list: &str,
    to: Option<&Spot>,
    cues: &[Value],
) -> Result<()> {
    let (anchor, into) = match to {
        None => return insert_all(doc, show, list, None, cues),
        Some(Spot::After(a)) => return insert_all(doc, show, list, Some(a), cues),
        Some(Spot::Before(a)) => (a, false),
        Some(Spot::Into(g)) => (g, true),
    };
    if cues.iter().any(|c| !c.is_mapping()) {
        return Err(EditError("a cue is a mapping".into()));
    }
    let target = show
        .find(anchor)
        .ok_or_else(|| EditError(format!("no cue {anchor:?}")))?;
    let at = place(show, anchor).ok_or_else(|| lost(anchor))?;
    let (siblings, index) = if into {
        if !matches!(target.kind, CueKind::Group { .. }) {
            return Err(EditError(format!("{} isn't a group", target.label())));
        }
        let siblings = siblings_mut(doc, &at, anchor)?;
        let end = siblings.len();
        (siblings, end)
    } else {
        let (parent, last) = at.split_at(at.len() - 1);
        (siblings_mut(doc, parent, anchor)?, last[0])
    };
    let i = index.min(siblings.len());
    siblings.splice(i..i, cues.iter().cloned());
    Ok(())
}

/// Delete cues, each a group with its cues; refused while cues not among
/// them point at any of them.
fn delete_all(doc: &mut Value, show: &Show, cues: &[String]) -> Result<()> {
    let picked = outermost(show, cues)?;
    let found = picked
        .iter()
        .map(|(id, _)| show.find(id).ok_or_else(|| lost(id)))
        .collect::<Result<Vec<&Cue>>>()?;
    let mut all = Vec::new();
    for cue in &found {
        ids_in(cue, &mut all);
    }
    for cue in &found {
        let mut inside = Vec::new();
        ids_in(cue, &mut inside);
        refuse_pointers_from(show, &cue.label(), &inside, &all, "deleted")?;
    }
    // Last first, so the places of those before stay right.
    for (id, _) in picked.iter().rev() {
        take(doc, show, id)?;
    }
    Ok(())
}

/// Move cues to one place together, in the order they were in. Before or
/// after one of them: the others gather round it, those before it before.
fn move_all(doc: &mut Value, show: &Show, cues: &[String], to: &Spot) -> Result<()> {
    let picked = outermost(show, cues)?;
    let (anchor, into) = match to {
        Spot::Before(a) | Spot::After(a) => (a, false),
        Spot::Into(g) => (g, true),
    };
    let target = show
        .find(anchor)
        .ok_or_else(|| EditError(format!("no cue {anchor:?}")))?;
    let anchor_at = place(show, anchor).ok_or_else(|| lost(anchor))?;
    for (id, p) in &picked {
        let within = anchor_at.len() > p.len() && anchor_at[..p.len()] == p[..];
        if within || (into && id == anchor) {
            let label = show.find(id).map(Cue::label).unwrap_or_default();
            return Err(EditError(format!("{label} can't go inside itself")));
        }
    }
    if into && !matches!(target.kind, CueKind::Group { .. }) {
        return Err(EditError(format!("{} isn't a group", target.label())));
    }
    let anchor_moves = picked.iter().any(|(id, _)| id == anchor);
    let movers: Vec<&(String, Vec<usize>)> = picked.iter().filter(|(id, _)| id != anchor).collect();
    if movers.is_empty() {
        return Ok(()); // just before or after itself: where it is
    }
    // Taken out last first, so the places of those before stay right; the
    // anchor's place follows.
    let mut at = anchor_at.clone();
    let mut taken = Vec::new();
    for (id, p) in movers.iter().rev() {
        taken.push((*p < anchor_at, take(doc, show, id)?));
        shift_up(&mut at, p);
    }
    taken.reverse();
    if into {
        siblings_mut(doc, &at, anchor)?.extend(taken.into_iter().map(|(_, v)| v));
        return Ok(());
    }
    let (before, after): (Vec<_>, Vec<_>) = if anchor_moves {
        taken.into_iter().partition(|(b, _)| *b)
    } else if matches!(to, Spot::Before(_)) {
        (taken, Vec::new())
    } else {
        (Vec::new(), taken)
    };
    let (parent, last) = at.split_at(at.len() - 1);
    let siblings = siblings_mut(doc, parent, anchor)?;
    let i = last[0].min(siblings.len());
    let n = before.len();
    siblings.splice(i..i, before.into_iter().map(|(_, v)| v));
    let j = (i + n + 1).min(siblings.len());
    siblings.splice(j..j, after.into_iter().map(|(_, v)| v));
    Ok(())
}

/// Put cues in one new group (its mapping: type and id included), where the
/// first of them was, in the order they were in.
fn group_all(doc: &mut Value, show: &Show, cues: &[String], group: &Value) -> Result<()> {
    let Some(mut group) = group.as_mapping().cloned() else {
        return Err(EditError("a group is a mapping".into()));
    };
    if group.get("type").and_then(Value::as_str) != Some("group") {
        return Err(EditError("a group's type is group".into()));
    }
    let picked = outermost(show, cues)?;
    let (first, first_at) = &picked[0];
    let mut at = first_at.clone();
    let mut rest = Vec::new();
    for (id, p) in picked[1..].iter().rev() {
        rest.push(take(doc, show, id)?);
        shift_up(&mut at, p);
    }
    rest.reverse();
    let (parent, last) = at.split_at(at.len() - 1);
    let siblings = siblings_mut(doc, parent, first)?;
    let slot = siblings.get_mut(last[0]).ok_or_else(|| lost(first))?;
    let mut inner = vec![std::mem::replace(slot, Value::Null)];
    inner.extend(rest);
    let key = key_of(&group, "cues").unwrap_or_else(|| Value::String("cues".into()));
    group.insert(key, Value::Sequence(inner));
    *slot = Value::Mapping(group);
    Ok(())
}

/// Replace groups with their cues; refused while others point at a group
/// itself (what was the group's own, its wait and triggers, goes).
fn ungroup_all(doc: &mut Value, show: &Show, groups: &[String]) -> Result<()> {
    let picked = outermost(show, groups)?;
    for (id, _) in &picked {
        let found = show.find(id).ok_or_else(|| lost(id))?;
        if !matches!(found.kind, CueKind::Group { .. }) {
            return Err(EditError(format!("{} isn't a group", found.label())));
        }
        refuse_if_pointed_at(show, found, &[id.as_str()], "ungrouped")?;
    }
    for (id, at) in picked.iter().rev() {
        let (parent, last) = at.split_at(at.len() - 1);
        let siblings = siblings_mut(doc, parent, id)?;
        let value = siblings.get(last[0]).ok_or_else(|| lost(id))?;
        let cues = value
            .as_mapping()
            .and_then(|m| key_of(m, "cues").and_then(|k| m.get(&k)))
            .and_then(Value::as_sequence)
            .cloned()
            .unwrap_or_default();
        siblings.splice(last[0]..=last[0], cues);
    }
    Ok(())
}

/// A cue list as the operator knows it: by its name, else its id.
pub fn list_label(list: &CueList) -> String {
    if list.name.is_empty() {
        format!("cue list '{}'", list.id)
    } else {
        format!("cue list \"{}\"", list.name)
    }
}

/// Where a cue list is in the show (the document has its lists in the same order).
fn list_index(show: &Show, id: &str) -> Result<usize> {
    show.cue_lists
        .iter()
        .position(|l| l.id == id)
        .ok_or_else(|| EditError(format!("no cue list {id:?}")))
}

/// The document's cue lists (made, if it has none).
fn lists_mut(doc: &mut Value) -> Result<&mut Vec<Value>> {
    let map = doc
        .as_mapping_mut()
        .ok_or_else(|| EditError("the show file isn't a mapping".into()))?;
    let key = key_of(map, "cue_lists").unwrap_or_else(|| Value::String("cue_lists".into()));
    match map
        .entry(key)
        .or_insert_with(|| Value::Sequence(Vec::new()))
    {
        Value::Sequence(lists) => Ok(lists),
        _ => Err(EditError("the show's cue_lists isn't a list".into())),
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

fn lost(id: &str) -> EditError {
    EditError(format!("cue {id:?} isn't where the show says it is"))
}

/// Take a cue's mapping out of the document.
fn take(doc: &mut Value, show: &Show, id: &str) -> Result<Value> {
    let place = place(show, id).ok_or_else(|| EditError(format!("no cue {id:?}")))?;
    let (parent, last) = place.split_at(place.len() - 1);
    let siblings = siblings_mut(doc, parent, id)?;
    if last[0] >= siblings.len() {
        return Err(lost(id));
    }
    Ok(siblings.remove(last[0]))
}

/// A cue's id and its cues' ids, all the way down.
fn ids_in<'a>(cue: &'a Cue, out: &mut Vec<&'a str>) {
    out.push(&cue.id);
    for c in cue.children() {
        ids_in(c, out);
    }
}

/// The cue a cue acts on (start, stop, pause and fade cues).
fn target_of(cue: &Cue) -> Option<&String> {
    match &cue.kind {
        CueKind::Start { target } | CueKind::Stop { target } | CueKind::Pause { target } => {
            Some(target)
        }
        CueKind::Fade(f) => Some(&f.target),
        _ => None,
    }
}

/// Refuse to `what` (delete, ungroup) `cue` while cues other than `inside`
/// point at any of `inside`, by target or trigger, naming them.
fn refuse_if_pointed_at(show: &Show, cue: &Cue, inside: &[&str], what: &str) -> Result<()> {
    refuse_pointers(show, &cue.label(), inside, what)
}

/// Refuse to `what` the thing called `label` while cues other than
/// `inside` point at any of `inside`, naming them.
fn refuse_pointers(show: &Show, label: &str, inside: &[&str], what: &str) -> Result<()> {
    refuse_pointers_from(show, label, inside, inside, what)
}

/// Refuse to `what` the thing called `label` while cues other than
/// `going` (all that go with it) point at any of `inside`, naming them.
fn refuse_pointers_from(
    show: &Show,
    label: &str,
    inside: &[&str],
    going: &[&str],
    what: &str,
) -> Result<()> {
    let pointing: Vec<String> = show
        .walk()
        .into_iter()
        .filter(|c| !going.contains(&c.id.as_str()))
        .filter(|c| {
            target_of(c).is_some_and(|t| inside.contains(&t.as_str()))
                || c.triggers.iter().any(|t| match t {
                    Trigger::Cue { cue, .. } => inside.contains(&cue.as_str()),
                    _ => false,
                })
        })
        .map(|c| c.label())
        .collect();
    if pointing.is_empty() {
        return Ok(());
    }
    let one = pointing.len() == 1;
    Err(EditError(format!(
        "{label} can't be {what}: {} {} at it. Retarget or delete {} first.",
        pointing.join(", "),
        if one { "points" } else { "point" },
        if one { "that" } else { "those" },
    )))
}

/// The cues at a place in the show (`[list]`, or `[list, i, ...]` a
/// group's), and the group they're in.
fn cues_at<'a>(show: &'a Show, parent: &[usize]) -> Option<(&'a [Cue], Option<&'a Cue>)> {
    let mut cues: &[Cue] = &show.cue_lists.get(parent[0])?.cues;
    let mut group = None;
    for &i in &parent[1..] {
        let g = cues.get(i)?;
        cues = g.children();
        group = Some(g);
    }
    Some((cues, group))
}

/// Where Move Up (or Move Down) takes a cue: past the cue before (after) it
/// at its level; the first (last) cue in a group goes out, just before
/// (after) the group.
pub fn nudge(show: &Show, cue: &str, up: bool) -> Result<Spot> {
    let found = show
        .find(cue)
        .ok_or_else(|| EditError(format!("no cue {cue:?}")))?;
    let place = place(show, cue).ok_or_else(|| lost(cue))?;
    let (parent, last) = place.split_at(place.len() - 1);
    let (siblings, group) = cues_at(show, parent).ok_or_else(|| lost(cue))?;
    let i = last[0];
    let spot = if up {
        match (i.checked_sub(1).and_then(|j| siblings.get(j)), group) {
            (Some(before), _) => Spot::Before(before.id.clone()),
            (None, Some(g)) => Spot::Before(g.id.clone()),
            (None, None) => return Err(EditError(format!("{} is first", found.label()))),
        }
    } else {
        match (siblings.get(i + 1), group) {
            (Some(after), _) => Spot::After(after.id.clone()),
            (None, Some(g)) => Spot::After(g.id.clone()),
            (None, None) => return Err(EditError(format!("{} is last", found.label()))),
        }
    };
    Ok(spot)
}

/// The edit that duplicates a cue (a group with its cues) just after it,
/// and the copy's id. Each cue in the copy gets a new id; those numbered in
/// the original get free numbers after it. Targets and cue triggers in the
/// copy that pointed inside the original point at the copies; others are
/// kept.
pub fn duplicate(doc: &Document, cue: &str) -> Result<(Edit, String)> {
    let (edit, mut made) = duplicate_all(doc, &[cue.to_string()])?;
    let Edit::InsertAll {
        list,
        after,
        mut cues,
    } = edit
    else {
        unreachable!("duplicate_all inserts");
    };
    Ok((
        Edit::Insert {
            list,
            after,
            cue: cues.remove(0),
        },
        made.remove(0),
    ))
}

/// The edit that duplicates cues (groups with their cues) together, just
/// after the last of them, in the order they're in; and the copies' ids.
/// As [`duplicate`]: new ids, free numbers after it, and targets and cue
/// triggers that pointed among the originals point at the copies.
pub fn duplicate_all(doc: &Document, cues: &[String]) -> Result<(Edit, Vec<String>)> {
    let show = doc.show();
    let picked = outermost(show, cues)?;
    let found = picked
        .iter()
        .map(|(id, _)| show.find(id).ok_or_else(|| lost(id)))
        .collect::<Result<Vec<&Cue>>>()?;
    let (last, last_at) = picked.last().expect("outermost finds one at least");
    let list = show.cue_lists[last_at[0]].id.clone();

    let mut old = Vec::new();
    for cue in &found {
        ids_in(cue, &mut old);
    }
    let ids: std::collections::HashMap<String, String> =
        old.iter().map(|id| (id.to_string(), new_id())).collect();
    fn numbered(cue: &Cue) -> usize {
        usize::from(!cue.number.trim().is_empty())
            + cue.children().iter().map(numbered).sum::<usize>()
    }
    let count = found.iter().map(|c| numbered(c)).sum();
    let numbers = next_numbers(show, &list, Some(last), count);

    struct Renew<'a> {
        ids: &'a std::collections::HashMap<String, String>,
        numbers: std::vec::IntoIter<String>,
    }
    fn renew(value: &mut Value, cue: &Cue, r: &mut Renew) -> Result<()> {
        let map = value.as_mapping_mut().ok_or_else(|| lost(&cue.id))?;
        set_in(map, &["id".into()], r.ids[&cue.id].as_str().into(), &cue.id)?;
        if !cue.number.trim().is_empty() {
            match r.numbers.next().filter(|n| !n.is_empty()) {
                Some(n) => set_in(map, &["number".into()], n.into(), &cue.id)?,
                None => remove_in(map, &["number".into()]),
            }
        }
        if let Some(k) = key_of(map, "target")
            && let Some(new) = map
                .get(&k)
                .and_then(Value::as_str)
                .and_then(|t| r.ids.get(t))
        {
            map.insert(k, new.as_str().into());
        }
        if let Some(k) = key_of(map, "triggers")
            && let Some(Value::Sequence(triggers)) = map.get_mut(&k)
        {
            for t in triggers.iter_mut().filter_map(Value::as_mapping_mut) {
                let is_cue = t.get("type").and_then(Value::as_str) == Some("cue");
                if let Some(k) = key_of(t, "cue")
                    && is_cue
                    && let Some(new) = t.get(&k).and_then(Value::as_str).and_then(|c| r.ids.get(c))
                {
                    t.insert(k, new.as_str().into());
                }
            }
        }
        if let Some(k) = key_of(map, "cues")
            && let Some(Value::Sequence(cues)) = map.get_mut(&k)
        {
            for (v, c) in cues.iter_mut().zip(cue.children()) {
                renew(v, c, r)?;
            }
        }
        Ok(())
    }
    let mut r = Renew {
        ids: &ids,
        numbers: numbers.into_iter(),
    };
    let mut copies = Vec::new();
    for ((id, at), cue) in picked.iter().zip(&found) {
        let mut value = doc
            .value
            .get("cue_lists")
            .and_then(|l| l.get(at[0]))
            .ok_or_else(|| lost(id))?;
        for &i in &at[1..] {
            value = value
                .get("cues")
                .and_then(|c| c.get(i))
                .ok_or_else(|| lost(id))?;
        }
        let mut copy = value.clone();
        renew(&mut copy, cue, &mut r)?;
        copies.push(copy);
    }
    let made = picked.iter().map(|(id, _)| ids[id].clone()).collect();
    Ok((
        Edit::InsertAll {
            list,
            after: Some(last.clone()),
            cues: copies,
        },
        made,
    ))
}

/// A number for a cue added after `after` in `list` (at its end if None):
/// after 3, 4 if that's free and comes before the next numbered cue, else
/// one between (3.5). "" if none fits in three decimals.
pub fn next_number(show: &Show, list: &str, after: Option<&str>) -> String {
    next_numbers(show, list, after, 1).pop().unwrap_or_default()
}

/// `count` numbers in a row for cues added after `after` (as
/// [`next_number`]), each after the one before; "" where none fits.
pub fn next_numbers(show: &Show, list: &str, after: Option<&str>, count: usize) -> Vec<String> {
    numbers_at(
        show,
        list,
        after.map(|a| Spot::After(a.to_string())).as_ref(),
        count,
    )
}

/// `count` numbers in a row for cues added at a spot in `list` (at its end
/// if None), as [`next_number`] numbers them: after the numbered cue before
/// the spot, before the one after it.
pub fn numbers_at(show: &Show, list: &str, to: Option<&Spot>, count: usize) -> Vec<String> {
    let Some(l) = show.cue_lists.iter().find(|l| l.id == list) else {
        return vec![String::new(); count];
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
    // How many of the list's cues (in order, groups' cues in them) come
    // before the spot: after a cue or into a group, past its group's cues.
    let past = |i: usize| {
        let mut inside = Vec::new();
        flat(cues[i].children(), &mut inside);
        i + inside.len() + 1
    };
    let find = |id: &str| cues.iter().position(|c| c.id == id);
    let split = match to {
        Some(Spot::After(a) | Spot::Into(a)) => find(a).map(past),
        Some(Spot::Before(a)) => find(a),
        None => None,
    }
    .unwrap_or(cues.len());
    let (before, rest) = cues.split_at(split);
    let mut low = before.iter().rev().find_map(|c| numeric(c)).unwrap_or(0.0);
    let high = rest.iter().find_map(|c| numeric(c));
    let mut used: Vec<f64> = show.walk().into_iter().filter_map(numeric).collect();
    let mut out = Vec::new();
    for _ in 0..count {
        match free_number(low, high, &used) {
            Some((n, text)) => {
                used.push(n);
                low = n;
                out.push(text);
            }
            None => out.push(String::new()),
        }
    }
    out
}

/// A number after `low` and before `high` that isn't `used`: the next whole
/// number if one fits, else the middle of the gap (3.5), to three decimals.
fn free_number(low: f64, high: Option<f64>, used: &[f64]) -> Option<(f64, String)> {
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
            let n = k as f64 * step;
            return Some((n, format!("{:.*}", decimals as usize, n)));
        }
    }
    None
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

/// A new cue list's mapping: id, name, no cues.
pub fn new_list(id: &str, name: &str) -> Value {
    let mut m = Mapping::new();
    m.insert("id".into(), id.into());
    if !name.is_empty() {
        m.insert("name".into(), name.into());
    }
    m.insert("cues".into(), Value::Sequence(Vec::new()));
    Value::Mapping(m)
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
pub(crate) fn key_of(map: &Mapping, name: &str) -> Option<Value> {
    map.keys()
        .find(|k| match k {
            Value::String(s) => s == name,
            Value::Number(n) => n.to_string() == name,
            Value::Bool(b) => b.to_string() == name,
            _ => false,
        })
        .cloned()
}

pub(crate) fn set_in(map: &mut Mapping, path: &[String], value: Value, cue: &str) -> Result<()> {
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
pub(crate) fn remove_in(map: &mut Mapping, path: &[String]) {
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
    use crate::show::{ContinueMode, CueKind};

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
    fn cue_lists_are_added_renamed_and_deleted() {
        let mut d = Document::parse(
            "cute: 1
cue_lists: [{id: main, cues: [{type: memo, id: a, number: 1}]}]",
        )
        .unwrap();
        let lists = |d: &Document| -> Vec<(String, String, usize)> {
            d.show()
                .cue_lists
                .iter()
                .map(|l| (l.id.clone(), l.name.clone(), l.cues.len()))
                .collect()
        };
        // A new list, empty, last; then a cue in it.
        d.apply(&Edit::AddList {
            list: new_list("songs", "Songs"),
        })
        .unwrap();
        d.apply(&Edit::Insert {
            list: "songs".into(),
            after: None,
            cue: new_cue("memo", "s1", "1", None, None),
        })
        .unwrap();
        assert_eq!(
            lists(&d),
            [
                ("main".into(), "".into(), 1),
                ("songs".into(), "Songs".into(), 1)
            ]
        );
        // An id a cue has already is refused (ids are shared).
        let err = d
            .apply(&Edit::AddList {
                list: new_list("a", "Again"),
            })
            .unwrap_err();
        assert!(err.0.contains("\"a\""), "{err}");
        // Renamed (trimmed); blank removes the name.
        d.apply(&Edit::ListName {
            list: "songs".into(),
            name: Some("  Act 2 ".into()),
        })
        .unwrap();
        assert_eq!(d.show().cue_lists[1].name, "Act 2");
        assert_eq!(d.value()["cue_lists"][1]["name"], "Act 2");
        d.apply(&Edit::ListName {
            list: "main".into(),
            name: Some(" ".into()),
        })
        .unwrap();
        assert!(d.value()["cue_lists"][0].get("name").is_none());
        // Deleted with its cues; undo brings them back.
        d.apply(&Edit::DeleteList {
            list: "songs".into(),
        })
        .unwrap();
        assert_eq!(lists(&d), [("main".into(), "".into(), 1)]);
        d.undo();
        assert_eq!(lists(&d)[1], ("songs".into(), "Act 2".into(), 1));
        // Not the last list.
        d.apply(&Edit::DeleteList {
            list: "songs".into(),
        })
        .unwrap();
        let err = d
            .apply(&Edit::DeleteList {
                list: "main".into(),
            })
            .unwrap_err();
        assert!(
            err.0
                .contains("cue list 'main' can't be deleted: a show needs a cue list"),
            "{err}"
        );
        assert!(Edit::AddList { list: Value::Null }.is_structural());
        assert!(
            !Edit::ListName {
                list: "main".into(),
                name: None
            }
            .is_structural()
        );
    }

    #[test]
    fn a_list_whose_cues_others_point_at_isnt_deleted() {
        let mut d = Document::parse(
            "cute: 1
cue_lists:
  - {id: main, cues: [{type: start, id: go, number: 1, target: b1}]}
  - {id: band, name: Band, cues: [
      {type: memo, id: b1, number: 1},
      {type: memo, id: b2, number: 2, triggers: [{type: cue, cue: b1, event: end}]}]}",
        )
        .unwrap();
        let err = d
            .apply(&Edit::DeleteList {
                list: "band".into(),
            })
            .unwrap_err();
        // Pointers inside the list itself don't count.
        assert_eq!(
            err.0,
            "cue list \"Band\" can't be deleted: cue 1 points at it. Retarget or delete that first."
        );
        d.apply(&Edit::Delete { cue: "go".into() }).unwrap();
        d.apply(&Edit::DeleteList {
            list: "band".into(),
        })
        .unwrap();
        assert_eq!(d.show().cue_lists.len(), 1);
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
        // At a spot: before a cue, into a group (after its cues).
        let at = |to: Spot, count| numbers_at(&show, "main", Some(&to), count);
        assert_eq!(at(Spot::Before("b".into()), 1), ["1.5"]);
        assert_eq!(at(Spot::Before("a".into()), 2), ["0.5", "0.7"]);
        assert_eq!(at(Spot::Before("e".into()), 1), ["5.05"]); // between the group's 5 and 5.1
        assert_eq!(at(Spot::Into("g".into()), 2), ["6", "7"]);
        assert_eq!(at(Spot::After("c".into()), 1), ["3.2"]);
    }

    #[test]
    fn cues_are_inserted_before_one_or_into_a_group_as_one_undo() {
        let mut d = Document::parse(
            "cute: 1
cue_lists: [{id: main, cues: [
  {type: memo, id: a},
  {type: group, id: g, cues: [{type: memo, id: e}]},
  {type: memo, id: z}]}]",
        )
        .unwrap();
        let two = |p: &str| {
            vec![
                new_cue("memo", &format!("{p}1"), "", None, None),
                new_cue("memo", &format!("{p}2"), "", None, None),
            ]
        };
        for (to, p) in [
            (Some(Spot::Before("a".into())), "b"),
            (Some(Spot::Before("e".into())), "i"),
            (Some(Spot::Into("g".into())), "n"),
            (Some(Spot::After("z".into())), "y"),
            (None, "x"),
        ] {
            d.apply(&Edit::InsertAt {
                list: "main".into(),
                to,
                cues: two(p),
            })
            .unwrap();
        }
        assert_eq!(
            ids(d.show()),
            [
                "b1", "b2", "a", "g", "i1", "i2", "e", "n1", "n2", "z", "y1", "y2", "x1", "x2"
            ]
        );
        d.undo();
        assert!(d.show().find("x1").is_none() && d.show().find("x2").is_none());
        let err = d
            .apply(&Edit::InsertAt {
                list: "main".into(),
                to: Some(Spot::Into("a".into())),
                cues: two("q"),
            })
            .unwrap_err();
        assert!(err.0.contains("isn't a group"), "{err}");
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
    fn a_field_is_set_on_several_cues_at_once() {
        let mut d = doc();
        let both = |value: Option<Value>| Edit::FieldAll {
            cues: vec!["a".into(), "f".into()],
            path: vec!["continue".into()],
            value,
        };
        let mode = |show: &Show, cue: &str| show.find(cue).unwrap().continue_mode;
        d.apply(&both(Some("auto_follow".into()))).unwrap();
        assert_eq!(mode(d.show(), "a"), ContinueMode::AutoFollow);
        assert_eq!(mode(d.show(), "f"), ContinueMode::AutoFollow);
        // One undo takes back both.
        d.undo().unwrap();
        assert_eq!(mode(d.show(), "a"), ContinueMode::None);
        assert_eq!(mode(d.show(), "f"), ContinueMode::None);
        assert!(!d.changed());
        // One cue that can't take it: none of them changes.
        let err = d
            .apply(&Edit::FieldAll {
                cues: vec!["a".into(), "nope".into()],
                path: vec!["pre_wait".into()],
                value: Some(number_value(2.0)),
            })
            .unwrap_err();
        assert!(err.0.contains("no cue \"nope\""), "{err}");
        assert!(!d.changed(), "nothing changed");
        let err = d
            .apply(&Edit::FieldAll {
                cues: vec![],
                path: vec!["pre_wait".into()],
                value: None,
            })
            .unwrap_err();
        assert_eq!(err.0, "which cues?");
    }

    #[test]
    fn a_field_is_set_on_several_cues_each_to_its_own_value() {
        let mut d = doc();
        let wait = |show: &Show, cue: &str| show.find(cue).unwrap().pre_wait;
        let each = |values: Vec<(&str, Option<Value>)>| Edit::FieldEach {
            path: vec!["pre_wait".into()],
            values: values
                .into_iter()
                .map(|(c, v)| (c.to_string(), v))
                .collect(),
        };
        d.apply(&each(vec![
            ("a", Some(number_value(1.5))),
            ("f", Some(number_value(3.0))),
        ]))
        .unwrap();
        assert_eq!((wait(d.show(), "a"), wait(d.show(), "f")), (1.5, 3.0));
        d.undo().unwrap();
        assert_eq!((wait(d.show(), "a"), wait(d.show(), "f")), (0.0, 0.0));
        // One cue refused: nothing changes.
        let err = d
            .apply(&each(vec![
                ("a", Some(number_value(1.0))),
                ("f", Some("soon".into())),
            ]))
            .unwrap_err();
        assert!(!d.changed(), "nothing changed: {err}");
        assert_eq!(d.apply(&each(vec![])).unwrap_err().0, "which cues?");
    }

    #[test]
    fn a_shortcut_is_the_cues_first_hotkey_trigger_and_keeps_the_rest() {
        let mut d = Document::parse(
            "cute: 1
cue_lists: [{id: main, cues: [
  {type: memo, id: a, number: 1},
  {type: memo, id: b, number: 2, triggers: [{type: cue, cue: a, event: start}, {type: hotkey, key: f1}]}]}]",
        )
        .unwrap();
        let hotkeys = |show: &Show, cue: &str| -> Vec<String> {
            show.find(cue)
                .unwrap()
                .triggers
                .iter()
                .filter_map(|t| match t {
                    Trigger::Hotkey(k) => Some(k.clone()),
                    _ => None,
                })
                .collect()
        };
        let set = |cue: &str, key: Option<&str>| Edit::Hotkey {
            cue: cue.into(),
            key: key.map(str::to_string),
        };
        // Added where there were no triggers, normalized as cute does.
        d.apply(&set("a", Some("Shift+T"))).unwrap();
        assert_eq!(hotkeys(d.show(), "a"), ["shift+t"]);
        // Replaced, keeping the cue trigger before it.
        d.apply(&set("b", Some("ctrl+5"))).unwrap();
        assert_eq!(hotkeys(d.show(), "b"), ["ctrl+5"]);
        assert_eq!(d.show().find("b").unwrap().triggers.len(), 2);
        // Removed: the cue trigger stays; a's empty list goes.
        d.apply(&set("b", None)).unwrap();
        assert_eq!(d.show().find("b").unwrap().triggers.len(), 1);
        d.apply(&set("a", None)).unwrap();
        assert!(d.cue_field("a", "triggers").is_none());
        // Refused as cute refuses them; nothing changes.
        let before = d.changed();
        for bad in ["hyper+t", "shift+", "banana"] {
            let err = d.apply(&set("a", Some(bad))).unwrap_err();
            assert!(
                err.0.contains("unknown") || err.0.contains("no key"),
                "{bad}: {err}"
            );
        }
        assert_eq!(d.changed(), before);
        assert_eq!(crate::show::check_key("F12").unwrap(), "f12");
        assert_eq!(
            crate::show::check_key("cmd+shift+1").unwrap(),
            "shift+cmd+1"
        );
        assert!(crate::show::check_key("f21").is_err());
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

    const STRUCTURE: &str = "cute: 1
cue_lists: [{id: main, cues: [
  {type: audio, id: a, number: 1, file: a.wav, sha256: abc123, source: 'https://example.com/a.wav'},
  {type: group, id: g, number: 2, cues: [
    {type: audio, id: b, number: 2.1, file: b.wav},
    {type: fade, id: fb, number: 2.2, target: b, level: -10},
    {type: memo, id: m, triggers: [{type: cue, cue: b, event: end}]}]},
  {type: stop, id: s, number: 3, target: a},
  {type: memo, id: z, number: 4}]}]";

    fn moved(cue: &str, to: Spot) -> Edit {
        Edit::Move {
            cue: cue.into(),
            to,
        }
    }

    fn before(id: &str) -> Spot {
        Spot::Before(id.into())
    }

    fn after(id: &str) -> Spot {
        Spot::After(id.into())
    }

    fn into(id: &str) -> Spot {
        Spot::Into(id.into())
    }

    #[test]
    fn cues_move_before_after_and_into_groups() {
        let mut d = Document::parse(STRUCTURE).unwrap();
        let start = ids(d.show());
        assert!(moved("a", into("g")).is_structural());
        // Into a group (last), and to later and earlier places at other levels.
        d.apply(&moved("a", into("g"))).unwrap();
        assert_eq!(ids(d.show()), ["g", "b", "fb", "m", "a", "s", "z"]);
        d.apply(&moved("a", after("s"))).unwrap();
        assert_eq!(ids(d.show()), ["g", "b", "fb", "m", "s", "a", "z"]);
        d.apply(&moved("z", before("b"))).unwrap();
        assert_eq!(ids(d.show()), ["g", "z", "b", "fb", "m", "s", "a"]);
        d.apply(&moved("z", before("g"))).unwrap();
        assert_eq!(ids(d.show()), ["z", "g", "b", "fb", "m", "s", "a"]);
        // A group moves with its cues; what pointed at them still does.
        d.apply(&moved("g", after("a"))).unwrap();
        assert_eq!(ids(d.show()), ["z", "s", "a", "g", "b", "fb", "m"]);
        assert!(matches!(&d.show().find("fb").unwrap().kind, CueKind::Fade(f) if f.target == "b"));
        // Just before or after itself is where it is: no edit.
        let undos = d.undo.len();
        d.apply(&moved("a", before("a"))).unwrap();
        d.apply(&moved("a", after("a"))).unwrap();
        assert_eq!(d.undo.len(), undos);
        // Refused: a group into itself or its own cues, into what isn't a group.
        let err = d.apply(&moved("g", into("g"))).unwrap_err();
        assert!(err.0.contains("cue 2 can't go inside itself"), "{err}");
        assert!(d.apply(&moved("g", before("fb"))).is_err());
        let err = d.apply(&moved("a", into("s"))).unwrap_err();
        assert!(err.0.contains("cue 3 isn't a group"), "{err}");
        assert!(d.apply(&moved("a", after("nope"))).is_err());
        // One undo each.
        for _ in 0..5 {
            d.undo();
        }
        assert_eq!(ids(d.show()), start);
        assert!(!d.changed());
    }

    #[test]
    fn move_up_and_down_go_past_the_next_cue_and_out_of_groups() {
        let show = crate::show::load_str(STRUCTURE).unwrap();
        let nudged = |cue: &str, up: bool| nudge(&show, cue, up);
        assert_eq!(nudged("fb", true).unwrap(), before("b"));
        assert_eq!(nudged("fb", false).unwrap(), after("m"));
        assert_eq!(nudged("b", true).unwrap(), before("g")); // first in its group: out
        assert_eq!(nudged("m", false).unwrap(), after("g")); // last in its group: out
        assert_eq!(nudged("a", false).unwrap(), after("g")); // past the whole group
        assert_eq!(nudged("s", true).unwrap(), before("g"));
        assert!(nudged("a", true).unwrap_err().0.contains("cue 1 is first"));
        assert!(nudged("z", false).unwrap_err().0.contains("cue 4 is last"));
    }

    #[test]
    fn a_cue_is_grouped_and_a_group_ungrouped_in_its_place() {
        let mut d = Document::parse(STRUCTURE).unwrap();
        let original = d.value().clone();
        let mut group = new_cue("group", "g2", "", None, None);
        group
            .as_mapping_mut()
            .unwrap()
            .insert("name".into(), "Group".into());
        d.apply(&Edit::Group {
            cue: "s".into(),
            group,
        })
        .unwrap();
        assert_eq!(ids(d.show()), ["a", "g", "b", "fb", "m", "g2", "s", "z"]);
        let g2 = &d.value()["cue_lists"][0]["cues"][2];
        assert_eq!(g2["name"], "Group");
        assert_eq!(g2["cues"][0]["target"], "a"); // the cue as it was
        // Ungrouping puts its cues back where it was.
        d.apply(&Edit::Ungroup { group: "g2".into() }).unwrap();
        assert_eq!(d.value(), &original);
        d.apply(&Edit::Ungroup { group: "g".into() }).unwrap();
        assert_eq!(ids(d.show()), ["a", "b", "fb", "m", "s", "z"]);
        d.undo();
        // Refused: not a group; a group other cues point at.
        let err = d.apply(&Edit::Ungroup { group: "a".into() }).unwrap_err();
        assert!(err.0.contains("cue 1 isn't a group"), "{err}");
        d.apply(&Edit::Insert {
            list: "main".into(),
            after: None,
            cue: new_cue("stop", "sg", "5", None, Some("g")),
        })
        .unwrap();
        let err = d.apply(&Edit::Ungroup { group: "g".into() }).unwrap_err();
        assert!(
            err.0
                .contains("cue 2 can't be ungrouped: cue 5 points at it"),
            "{err}"
        );
        let not_a_group = Edit::Group {
            cue: "a".into(),
            group: new_cue("memo", "x", "", None, None),
        };
        assert!(d.apply(&not_a_group).is_err());
    }

    #[test]
    fn a_duplicate_gets_new_ids_and_numbers_and_points_inside_itself() {
        let mut d = Document::parse(STRUCTURE).unwrap();
        let (edit, copy) = duplicate(&d, "g").unwrap();
        assert!(edit.is_structural());
        d.apply(&edit).unwrap();
        let all = ids(d.show());
        assert_eq!(all.len(), 11); // the group and its three cues, again
        assert_eq!(all[5], copy); // just after the group and its cues
        let g = d.show().find(&copy).unwrap();
        assert_eq!(g.number, "2.6"); // between 2.2 and 3
        let kids = g.children();
        assert_eq!(
            kids.iter().map(|c| c.number.as_str()).collect::<Vec<_>>(),
            ["2.8", "2.9", ""] // the memo had none
        );
        assert!(
            kids.iter()
                .all(|c| !["b", "fb", "m"].contains(&c.id.as_str()))
        );
        // Inside the copy, the fade and the trigger point at the copy's sound.
        let b2 = kids[0].id.clone();
        assert!(matches!(&kids[1].kind, CueKind::Fade(f) if f.target == b2));
        assert!(matches!(&kids[2].triggers[0], Trigger::Cue { cue, .. } if *cue == b2));
        // The original is as it was.
        assert!(matches!(&d.show().find("fb").unwrap().kind, CueKind::Fade(f) if f.target == "b"));
        // A cue pointing outside keeps its target; one cue gets one number.
        let (edit, copy) = duplicate(&d, "s").unwrap();
        d.apply(&edit).unwrap();
        let s2 = d.show().find(&copy).unwrap();
        assert!(matches!(&s2.kind, CueKind::Stop { target } if target == "a"));
        assert_eq!(s2.number, "3.5");
        assert_eq!(d.show().find("s").unwrap().number, "3");
        d.undo();
        d.undo();
        assert!(!d.changed());
    }

    #[test]
    fn a_new_file_drops_what_was_about_the_old_one() {
        let mut d = Document::parse(STRUCTURE).unwrap();
        let edit = Edit::File {
            cue: "a".into(),
            file: "media/rain.wav".into(),
        };
        assert!(!edit.is_structural());
        d.apply(&edit).unwrap();
        let a = &d.value()["cue_lists"][0]["cues"][0];
        assert_eq!(a["file"], "media/rain.wav");
        assert!(a.get("sha256").is_none() && a.get("source").is_none());
        let err = d
            .apply(&Edit::File {
                cue: "z".into(),
                file: "x.wav".into(),
            })
            .unwrap_err();
        assert!(err.0.contains("cue 4 has no file"), "{err}");
    }

    /// The show's cues by id, a group's in brackets after it: "a g[b fb m] s z".
    fn shape(show: &Show) -> String {
        fn one(cue: &Cue) -> String {
            match cue.children() {
                [] if !matches!(cue.kind, CueKind::Group { .. }) => cue.id.clone(),
                inner => format!(
                    "{}[{}]",
                    cue.id,
                    inner.iter().map(one).collect::<Vec<_>>().join(" ")
                ),
            }
        }
        show.cue_lists
            .iter()
            .map(|l| l.cues.iter().map(one).collect::<Vec<_>>().join(" "))
            .collect::<Vec<_>>()
            .join(" | ")
    }

    fn several(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn several_cues_are_picked_in_order_without_those_inside_others() {
        let show = crate::show::load_str(STRUCTURE).unwrap();
        let picked: Vec<String> = outermost(&show, &several(&["z", "b", "g", "a", "z"]))
            .unwrap()
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        assert_eq!(picked, ["a", "g", "z"]);
        assert!(outermost(&show, &[]).is_err());
        let err = outermost(&show, &several(&["a", "nope"])).unwrap_err();
        assert!(err.0.contains("no cue \"nope\""), "{err}");
    }

    #[test]
    fn several_cues_are_deleted_at_once() {
        let mut d = Document::parse(STRUCTURE).unwrap();
        let start = shape(d.show());
        // s points at a: both together is fine, a alone isn't.
        let err = d
            .apply(&Edit::DeleteAll {
                cues: several(&["a", "z"]),
            })
            .unwrap_err();
        assert!(
            err.0.contains("cue 1 can't be deleted: cue 3 points at it"),
            "{err}"
        );
        assert_eq!(shape(d.show()), start);
        let all = Edit::DeleteAll {
            cues: several(&["s", "a", "fb", "z"]),
        };
        assert!(all.is_structural());
        d.apply(&all).unwrap();
        assert_eq!(shape(d.show()), "g[b m]");
        d.undo();
        assert_eq!(shape(d.show()), start, "one undo");
    }

    #[test]
    fn several_cues_move_together() {
        let mut d = Document::parse(STRUCTURE).unwrap();
        let start = shape(d.show());
        let move_all = |cues: &[&str], to: Spot| Edit::MoveAll {
            cues: several(cues),
            to,
        };
        // Scattered cues land together, in the order they were in.
        d.apply(&move_all(&["z", "a"], after("b"))).unwrap();
        assert_eq!(shape(d.show()), "g[b a z fb m] s");
        d.apply(&move_all(&["a", "z"], before("g"))).unwrap();
        assert_eq!(shape(d.show()), "a z g[b fb m] s");
        d.apply(&move_all(&["a", "fb", "z"], into("g"))).unwrap();
        assert_eq!(shape(d.show()), "g[b m a z fb] s");
        // Onto one of them: the others gather round it.
        d.apply(&move_all(&["b", "a", "s"], before("a"))).unwrap();
        assert_eq!(shape(d.show()), "g[m b a s z fb]");
        // A group with one of its own cues: the group carries it.
        d.apply(&move_all(&["g", "m"], before("g"))).unwrap();
        assert_eq!(shape(d.show()), "g[m b a s z fb]");
        let err = d.apply(&move_all(&["a", "g"], into("g"))).unwrap_err();
        assert!(err.0.contains("can't go inside itself"), "{err}");
        let err = d.apply(&move_all(&["g"], after("b"))).unwrap_err();
        assert!(err.0.contains("can't go inside itself"), "{err}");
        for _ in 0..4 {
            d.undo();
        }
        assert_eq!(shape(d.show()), start, "one undo each");
    }

    #[test]
    fn several_cues_are_grouped_and_groups_ungrouped() {
        let mut d = Document::parse(STRUCTURE).unwrap();
        let start = shape(d.show());
        let group = new_cue("group", "n", "", None, None);
        d.apply(&Edit::GroupAll {
            cues: several(&["z", "b", "a"]),
            group,
        })
        .unwrap();
        assert_eq!(shape(d.show()), "n[a b z] g[fb m] s");
        d.apply(&Edit::UngroupAll {
            groups: several(&["g", "n"]),
        })
        .unwrap();
        assert_eq!(shape(d.show()), "a b z fb m s");
        // fb points at b, but not at a group: ungrouping n and g was fine.
        let err = d
            .apply(&Edit::UngroupAll {
                groups: several(&["a"]),
            })
            .unwrap_err();
        assert!(err.0.contains("isn't a group"), "{err}");
        d.undo();
        d.undo();
        assert_eq!(shape(d.show()), start);
    }

    #[test]
    fn several_cues_are_duplicated_together() {
        let mut d = Document::parse(STRUCTURE).unwrap();
        // s stops a: a copy of both stops the copy of a.
        let (edit, made) = duplicate_all(&d, &several(&["s", "a"])).unwrap();
        d.apply(&edit).unwrap();
        let show = d.show();
        let top: Vec<&str> = show.cue_lists[0]
            .cues
            .iter()
            .map(|c| c.id.as_str())
            .collect();
        assert_eq!(top[..3], ["a", "g", "s"]);
        assert_eq!(top[3..5], [made[0].as_str(), made[1].as_str()]);
        assert_eq!(top[5], "z");
        let copy_a = show.find(&made[0]).unwrap();
        let copy_s = show.find(&made[1]).unwrap();
        assert!(matches!(&copy_s.kind, CueKind::Stop { target } if *target == made[0]));
        // Numbered after s (3) and before z (4).
        assert_eq!(
            (copy_a.number.as_str(), copy_s.number.as_str()),
            ("3.5", "3.7")
        );
        // One cue: as duplicate.
        let (one, id) = duplicate(&d, "z").unwrap();
        assert!(matches!(one, Edit::Insert { .. }));
        d.apply(&one).unwrap();
        assert_eq!(d.show().find(&id).unwrap().number, "5");
    }
}
