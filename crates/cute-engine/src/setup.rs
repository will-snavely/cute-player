//! Editing a show's setup: its title and media folder, its audio outputs and
//! devices, its stages and displays. The edits themselves are [`Edit`](crate::edit::Edit)s
//! (`Setting`, `AddPart`, `PartField`, `DeletePart`, `MovePart`); this is
//! how they change the document, and what they must not break.
//!
//! An output or device is found by its id in the document. Renaming one
//! carries what uses it along: an output's cue sends and device routes. An
//! output cues send to can't be deleted (they're named); its device routes
//! go with it. Renaming a stage carries the cues and displays on it along;
//! one they use can't be deleted.

use crate::edit::{EditError, key_of, remove_in, set_in};
use crate::show::{Cue, CueKind, Send, Show};
use serde_yaml_ng::{Mapping, Value};
use std::collections::HashSet;

type Result<T> = std::result::Result<T, EditError>;

/// The show's fields a `Setting` edit may set.
pub const SETTINGS: [&str; 2] = ["title", "media_dir"];

/// A kind of thing in the show's setup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Output,
    Device,
    Stage,
    Display,
}

impl Part {
    /// Where its list is in the document.
    fn section(self) -> [&'static str; 2] {
        match self {
            Part::Output => ["audio", "outputs"],
            Part::Device => ["audio", "devices"],
            Part::Stage => ["video", "stages"],
            Part::Display => ["video", "displays"],
        }
    }

    pub fn noun(self) -> &'static str {
        match self {
            Part::Output => "audio output",
            Part::Device => "audio device",
            Part::Stage => "stage",
            Part::Display => "display",
        }
    }

    /// Its noun with "a" or "an".
    fn a(self) -> String {
        let n = self.noun();
        let an = n.starts_with(['a', 'e', 'i', 'o', 'u']);
        format!("{} {n}", if an { "an" } else { "a" })
    }

    fn ids(self, show: &Show) -> Vec<&str> {
        match self {
            Part::Output => show.audio.outputs.iter().map(|o| o.id.as_str()).collect(),
            Part::Device => show.audio.devices.iter().map(|d| d.id.as_str()).collect(),
            Part::Stage => show.video.stages.iter().map(|s| s.id.as_str()).collect(),
            Part::Display => show.video.displays.iter().map(|d| d.id.as_str()).collect(),
        }
    }
}

/// A scalar as text: an id written as a number is its digits.
fn text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn get<'a>(v: &'a Value, name: &str) -> Option<&'a Value> {
    let m = v.as_mapping()?;
    m.get(key_of(m, name)?)
}

fn get_mut<'a>(v: &'a mut Value, name: &str) -> Option<&'a mut Value> {
    let m = v.as_mapping_mut()?;
    let k = key_of(m, name)?;
    m.get_mut(k)
}

/// The list of `part`s in the document, made (with its section) if missing.
fn list_mut(doc: &mut Value, part: Part) -> Result<&mut Vec<Value>> {
    let [section, list] = part.section();
    let bad = || EditError(format!("the show's {section}.{list} isn't a list"));
    let top = doc
        .as_mapping_mut()
        .ok_or_else(|| EditError("the show isn't a mapping".into()))?;
    let key = key_of(top, section).unwrap_or_else(|| section.into());
    let inner = top
        .entry(key)
        .or_insert_with(|| Value::Mapping(Mapping::new()));
    if inner.is_null() {
        *inner = Value::Mapping(Mapping::new());
    }
    let inner = inner.as_mapping_mut().ok_or_else(bad)?;
    let key = key_of(inner, list).unwrap_or_else(|| list.into());
    let items = inner
        .entry(key)
        .or_insert_with(|| Value::Sequence(Vec::new()));
    if items.is_null() {
        *items = Value::Sequence(Vec::new());
    }
    match items {
        Value::Sequence(items) => Ok(items),
        _ => Err(bad()),
    }
}

/// Where the `part` with this id is in its list.
fn index_of(items: &[Value], part: Part, id: &str) -> Result<usize> {
    items
        .iter()
        .position(|item| get(item, "id").and_then(text).as_deref() == Some(id))
        .ok_or_else(|| EditError(format!("the show has no {} {id:?}", part.noun())))
}

/// A new id: not empty, not one another of its kind has.
fn check_new_id(show: &Show, part: Part, id: &str) -> Result<()> {
    if id.trim().is_empty() {
        return Err(EditError(format!("{} needs an id", part.a())));
    }
    if id.contains('.') && part == Part::Output {
        // Routes name an output's channel as output.channel.
        return Err(EditError(format!(
            "an output's id can't have a dot: {id:?}"
        )));
    }
    if part.ids(show).contains(&id) {
        return Err(EditError(format!(
            "the show already has {} {id:?}",
            part.a()
        )));
    }
    Ok(())
}

/// Set (or with None, remove) one of the show's own fields.
pub(crate) fn setting(doc: &mut Value, name: &str, value: Option<&Value>) -> Result<()> {
    if !SETTINGS.contains(&name) {
        return Err(EditError(format!(
            "the show's {name} can't be changed here"
        )));
    }
    let top = doc
        .as_mapping_mut()
        .ok_or_else(|| EditError("the show isn't a mapping".into()))?;
    let path = [name.to_string()];
    match value {
        Some(v) => set_in(top, &path, v.clone(), "show"),
        None => {
            remove_in(top, &path);
            Ok(())
        }
    }
}

/// Add an output or device, last.
pub(crate) fn add(doc: &mut Value, show: &Show, part: Part, item: &Value) -> Result<()> {
    let id = get(item, "id")
        .and_then(text)
        .ok_or_else(|| EditError(format!("{} needs an id", part.a())))?;
    check_new_id(show, part, &id)?;
    list_mut(doc, part)?.push(item.clone());
    Ok(())
}

/// Set a field of an output or device; `["id"]` renames it.
pub(crate) fn field(
    doc: &mut Value,
    show: &Show,
    part: Part,
    id: &str,
    path: &[String],
    value: Option<&Value>,
) -> Result<()> {
    let Some(first) = path.first() else {
        return Err(EditError("which field?".into()));
    };
    if first == "id" {
        let new = value
            .and_then(text)
            .ok_or_else(|| EditError(format!("{} needs an id", part.a())))?;
        if new == id {
            return Ok(());
        }
        check_new_id(show, part, &new)?;
        rename(doc, part, id, &new)?;
        return Ok(());
    }
    let items = list_mut(doc, part)?;
    let i = index_of(items, part, id)?;
    let map = items[i]
        .as_mapping_mut()
        .ok_or_else(|| EditError(format!("{} {id:?} isn't a mapping", part.noun())))?;
    match value {
        Some(v) => set_in(map, path, v.clone(), id),
        None => {
            remove_in(map, path);
            Ok(())
        }
    }
}

/// Delete an output or device. An output cues send to is refused, naming
/// them; its device routes go with it.
pub(crate) fn delete(doc: &mut Value, show: &Show, part: Part, id: &str) -> Result<()> {
    if part == Part::Output {
        let users = senders(show, id);
        if !users.is_empty() {
            let one = users.len() == 1;
            return Err(EditError(format!(
                "audio output {id:?} can't be deleted: {} {} to it. Change {} sends first.",
                users.join(", "),
                if one { "sends" } else { "send" },
                if one { "its" } else { "their" },
            )));
        }
    }
    if part == Part::Stage {
        let users = stage_users(show, id);
        if !users.is_empty() {
            let one = users.len() == 1;
            return Err(EditError(format!(
                "stage {id:?} can't be deleted: {} {} on it. Move {} to another stage first.",
                users.join(", "),
                if one { "is" } else { "are" },
                if one { "that" } else { "those" },
            )));
        }
    }
    let items = list_mut(doc, part)?;
    let i = index_of(items, part, id)?;
    items.remove(i);
    if part == Part::Output {
        for_each_routes(doc, |routes| {
            routes.retain(|k, _| text(k).is_none_or(|k| route_output(&k) != id));
        });
    }
    Ok(())
}

/// Move an output or device one place up or down its list.
pub(crate) fn move_part(doc: &mut Value, part: Part, id: &str, up: bool) -> Result<()> {
    let items = list_mut(doc, part)?;
    let i = index_of(items, part, id)?;
    let j = if up {
        i.checked_sub(1)
    } else {
        Some(i + 1).filter(|&j| j < items.len())
    };
    if let Some(j) = j {
        items.swap(i, j);
    }
    Ok(())
}

/// The output a route names (`mains`, or `mains.L` for one of its channels).
fn route_output(key: &str) -> &str {
    key.split_once('.').map_or(key, |(o, _)| o)
}

/// Every device's routes mapping in the document.
fn for_each_routes(doc: &mut Value, mut f: impl FnMut(&mut Mapping)) {
    let Some(devices) = get_mut(doc, "audio").and_then(|a| get_mut(a, "devices")) else {
        return;
    };
    for device in devices.as_sequence_mut().into_iter().flatten() {
        if let Some(Value::Mapping(routes)) = get_mut(device, "routes") {
            f(routes);
        }
    }
}

/// Every cue's mapping in the document, groups' cues too.
fn for_each_cue(doc: &mut Value, f: &mut impl FnMut(&mut Mapping)) {
    fn walk(cues: &mut Value, f: &mut impl FnMut(&mut Mapping)) {
        for cue in cues.as_sequence_mut().into_iter().flatten() {
            if let Some(inner) = get_mut(cue, "cues") {
                walk(inner, f);
            }
            if let Value::Mapping(m) = cue {
                f(m);
            }
        }
    }
    let Some(lists) = get_mut(doc, "cue_lists") else {
        return;
    };
    for list in lists.as_sequence_mut().into_iter().flatten() {
        if let Some(cues) = get_mut(list, "cues") {
            walk(cues, f);
        }
    }
}

/// Rename the keys of `map` that `rename` gives a new name, keeping their order.
fn rename_keys(map: &mut Mapping, rename: impl Fn(&str) -> Option<String>) {
    if !map
        .keys()
        .any(|k| text(k).is_some_and(|k| rename(&k).is_some()))
    {
        return;
    }
    let entries: Vec<(Value, Value)> = std::mem::take(map).into_iter().collect();
    *map = entries
        .into_iter()
        .map(|(k, v)| match text(&k).and_then(|t| rename(&t)) {
            Some(new) => (Value::String(new), v),
            None => (k, v),
        })
        .collect();
}

/// Rename an output or device, and what uses it.
fn rename(doc: &mut Value, part: Part, old: &str, new: &str) -> Result<()> {
    let items = list_mut(doc, part)?;
    let i = index_of(items, part, old)?;
    let map = items[i]
        .as_mapping_mut()
        .ok_or_else(|| EditError(format!("{} {old:?} isn't a mapping", part.noun())))?;
    set_in(map, &["id".to_string()], new.into(), old)?;
    if part == Part::Output {
        for_each_cue(doc, &mut |cue| {
            if let Some(k) = key_of(cue, "outputs")
                && let Some(Value::Mapping(sends)) = cue.get_mut(&k)
            {
                rename_keys(sends, |k| (k == old).then(|| new.to_string()));
            }
        });
        for_each_routes(doc, |routes| {
            rename_keys(routes, |k| match k.split_once('.') {
                Some((o, c)) if o == old => Some(format!("{new}.{c}")),
                None if k == old => Some(new.to_string()),
                _ => None,
            });
        });
    }
    if part == Part::Stage {
        let follow = |m: &mut Mapping| {
            if let Some(k) = key_of(m, "stage")
                && m.get(&k).and_then(text).as_deref() == Some(old)
            {
                m.insert(k, new.into());
            }
        };
        for_each_cue(doc, &mut |cue| follow(cue));
        if let Some(displays) = get_mut(doc, "video").and_then(|v| get_mut(v, "displays")) {
            for d in displays.as_sequence_mut().into_iter().flatten() {
                if let Value::Mapping(m) = d {
                    follow(m);
                }
            }
        }
    }
    Ok(())
}

/// The cues that play on a stage (by name: not those on the first stage by
/// default) and the displays that show it, as labels.
pub fn stage_users(show: &Show, stage: &str) -> Vec<String> {
    let mut out: Vec<String> = show
        .walk()
        .into_iter()
        .filter(|c| c.visual().and_then(|v| v.stage.as_deref()) == Some(stage))
        .map(|c| c.label())
        .collect();
    out.extend(
        show.video
            .displays
            .iter()
            .filter(|d| d.stage == stage)
            .map(|d| format!("display {:?}", d.id)),
    );
    out
}

/// A cue's sends: a sound's, or a fade's.
fn sends_of(cue: &Cue) -> &[(String, Send)] {
    match (&cue.kind, cue.playback()) {
        (CueKind::Fade(f), _) => &f.outputs,
        (_, Some(p)) => &p.outputs,
        _ => &[],
    }
}

/// The cues that send to an output, as labels.
pub fn senders(show: &Show, output: &str) -> Vec<String> {
    show.walk()
        .into_iter()
        .filter(|c| sends_of(c).iter().any(|(o, _)| o == output))
        .map(|c| c.label())
        .collect()
}

/// What's wrong with a show's audio setup: ids used twice, routes to
/// outputs or channels it doesn't have, matrices sending to channels an
/// output doesn't have. (The loader lets these by; an edit mustn't make one.)
pub fn problems(show: &Show) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for o in &show.audio.outputs {
        if !seen.insert(o.id.as_str()) {
            out.push(format!("two audio outputs are {:?}", o.id));
        }
    }
    let mut seen = HashSet::new();
    for d in &show.audio.devices {
        if !seen.insert(d.id.as_str()) {
            out.push(format!("two audio devices are {:?}", d.id));
        }
        for (key, _) in &d.routes {
            let (o, channel) = key
                .split_once('.')
                .map_or((key.as_str(), None), |(o, c)| (o, Some(c)));
            match show.output(o) {
                None => out.push(format!(
                    "audio device {:?} routes audio output {o:?}, which the show doesn't have",
                    d.id
                )),
                Some(output) => {
                    if let Some(c) = channel
                        && !output.channels.iter().any(|x| x == c)
                    {
                        out.push(format!(
                            "audio device {:?} routes channel {c:?} of {o:?}, which it doesn't have",
                            d.id
                        ));
                    }
                }
            }
        }
    }
    for cue in show.walk() {
        for (o, send) in sends_of(cue) {
            let Some(output) = show.output(o) else {
                out.push(format!(
                    "{} sends to audio output {o:?}, which the show doesn't have",
                    cue.label()
                ));
                continue;
            };
            for (c, _) in send.matrix.iter().flatten() {
                if !output.channels.iter().any(|x| x == c) {
                    out.push(format!(
                        "{}'s matrix sends to channel {c:?} of {o:?}, which it doesn't have",
                        cue.label()
                    ));
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::{Document, Edit};

    const SHOW: &str = "cute: 1
title: Setup
audio:
  outputs:
    - {id: mains, name: Mains, channels: [L, R]}
    - {id: fx, channels: 1}
  devices:
    - {id: desk, name: Desk, routes: {mains: [1, 2], fx.1: 3}}
    - {id: lobby, routes: {fx: [1, 2]}}
cue_lists:
  - id: main
    cues:
      - {type: audio, id: a, number: 1, file: a.wav, outputs: {mains: {level: 0, matrix: {L: {1: 0}}}, fx: -6}}
      - type: group
        id: g
        cues:
          - {type: audio, id: b, number: 2, file: b.wav, outputs: {fx: 0}}
      - {type: fade, id: f, number: 3, target: a, duration: 2, outputs: {fx: -20}}
      - {type: audio, id: c, file: c.wav}
";

    fn doc() -> Document {
        Document::parse(SHOW).unwrap()
    }

    fn yaml(text: &str) -> Value {
        serde_yaml_ng::from_str(text).unwrap()
    }

    fn field(part: Part, id: &str, path: &[&str], value: Option<&str>) -> Edit {
        Edit::PartField {
            part,
            id: id.into(),
            path: path.iter().map(|s| s.to_string()).collect(),
            value: value.map(yaml),
        }
    }

    fn routes(doc: &Document, device: usize) -> Vec<(String, Vec<u32>)> {
        doc.show().audio.devices[device].routes.clone()
    }

    #[test]
    fn title_and_media_folder() {
        let mut d = doc();
        d.apply(&Edit::Setting {
            name: "title".into(),
            value: Some("Opening night".into()),
        })
        .unwrap();
        d.apply(&Edit::Setting {
            name: "media_dir".into(),
            value: Some("sounds".into()),
        })
        .unwrap();
        assert_eq!(d.show().title, "Opening night");
        assert_eq!(d.show().media_dir, "sounds");
        // Only those.
        let e = d
            .apply(&Edit::Setting {
                name: "cute".into(),
                value: Some(2.into()),
            })
            .unwrap_err();
        assert!(e.0.contains("can't be changed"), "{e}");
    }

    #[test]
    fn renaming_an_output_carries_sends_and_routes_along() {
        let mut d = doc();
        d.apply(&field(Part::Output, "fx", &["id"], Some("effects")))
            .unwrap();
        let show = d.show();
        assert_eq!(show.audio.outputs[1].id, "effects");
        let sends = |id: &str| -> Vec<String> {
            let cue = show.find(id).unwrap();
            match &cue.kind {
                CueKind::Fade(f) => f.outputs.iter().map(|(o, _)| o.clone()).collect(),
                _ => cue
                    .playback()
                    .unwrap()
                    .outputs
                    .iter()
                    .map(|(o, _)| o.clone())
                    .collect(),
            }
        };
        // In the same order as before.
        assert_eq!(sends("a"), ["mains", "effects"]);
        assert_eq!(sends("b"), ["effects"]);
        assert_eq!(sends("f"), ["effects"]);
        assert_eq!(
            routes(&d, 0),
            [("mains".into(), vec![1, 2]), ("effects.1".into(), vec![3])]
        );
        assert_eq!(routes(&d, 1), [("effects".into(), vec![1, 2])]);
        // One undo puts it all back.
        d.undo();
        assert_eq!(d.show().audio.outputs[1].id, "fx");
        assert_eq!(routes(&d, 1), [("fx".into(), vec![1, 2])]);
    }

    #[test]
    fn ids_must_be_new_and_whole() {
        let mut d = doc();
        for (id, says) in [
            ("mains", "already has"),
            ("", "needs an id"),
            ("a.b", "dot"),
        ] {
            let e = d
                .apply(&field(
                    Part::Output,
                    "fx",
                    &["id"],
                    Some(&format!("{id:?}")),
                ))
                .unwrap_err();
            assert!(e.0.contains(says), "{id:?}: {e}");
        }
        let e = d
            .apply(&Edit::AddPart {
                part: Part::Device,
                item: yaml("{id: desk}"),
            })
            .unwrap_err();
        assert!(e.0.contains("already has an audio device"), "{e}");
    }

    #[test]
    fn an_output_in_use_isnt_deleted() {
        let mut d = doc();
        let e = d
            .apply(&Edit::DeletePart {
                part: Part::Output,
                id: "fx".into(),
            })
            .unwrap_err();
        assert!(e.0.contains("cue 1, cue 2, cue 3 send to it"), "{e}");
        // Unused: gone, and its routes with it.
        d.apply(&Edit::AddPart {
            part: Part::Output,
            item: yaml("{id: booth, channels: 2}"),
        })
        .unwrap();
        d.apply(&field(
            Part::Device,
            "lobby",
            &["routes", "booth"],
            Some("[3, 4]"),
        ))
        .unwrap();
        assert_eq!(routes(&d, 1).len(), 2);
        d.apply(&Edit::DeletePart {
            part: Part::Output,
            id: "booth".into(),
        })
        .unwrap();
        assert_eq!(d.show().audio.outputs.len(), 2);
        assert_eq!(routes(&d, 1), [("fx".into(), vec![1, 2])]);
    }

    #[test]
    fn devices_are_added_edited_moved_and_deleted() {
        let mut d = doc();
        d.apply(&Edit::AddPart {
            part: Part::Device,
            item: yaml("{id: booth, name: Booth}"),
        })
        .unwrap();
        d.apply(&field(
            Part::Device,
            "booth",
            &["routes"],
            Some("{mains: [5, 6]}"),
        ))
        .unwrap();
        d.apply(&Edit::MovePart {
            part: Part::Device,
            id: "booth".into(),
            up: true,
        })
        .unwrap();
        let ids: Vec<&str> = d
            .show()
            .audio
            .devices
            .iter()
            .map(|x| x.id.as_str())
            .collect();
        assert_eq!(ids, ["desk", "booth", "lobby"]);
        d.apply(&field(Part::Device, "desk", &["id"], Some("front")))
            .unwrap();
        d.apply(&Edit::DeletePart {
            part: Part::Device,
            id: "lobby".into(),
        })
        .unwrap();
        let ids: Vec<&str> = d
            .show()
            .audio
            .devices
            .iter()
            .map(|x| x.id.as_str())
            .collect();
        assert_eq!(ids, ["front", "booth"]);
        assert_eq!(d.show().audio.devices[1].name, "Booth");
    }

    #[test]
    fn what_would_break_is_refused() {
        let mut d = doc();
        // mains.L is in cue 1's matrix.
        let e = d
            .apply(&field(
                Part::Output,
                "mains",
                &["channels"],
                Some("[Left, Right]"),
            ))
            .unwrap_err();
        assert!(e.0.contains("cue 1's matrix sends to channel \"L\""), "{e}");
        // fx.1 is routed on desk.
        let e = d
            .apply(&field(Part::Output, "fx", &["channels"], Some("[A]")))
            .unwrap_err();
        assert!(e.0.contains("routes channel \"1\" of \"fx\""), "{e}");
        let e = d
            .apply(&field(
                Part::Device,
                "lobby",
                &["routes", "nowhere"],
                Some("1"),
            ))
            .unwrap_err();
        assert!(e.0.contains("routes audio output \"nowhere\""), "{e}");
        // More channels is fine.
        d.apply(&field(Part::Output, "fx", &["channels"], Some("2")))
            .unwrap();
        assert_eq!(d.show().audio.outputs[1].channels, ["1", "2"]);
    }

    #[test]
    fn a_show_with_no_audio_section_gets_one() {
        let mut d = Document::parse("cute: 1\ncue_lists: [{id: main, cues: []}]\n").unwrap();
        d.apply(&Edit::AddPart {
            part: Part::Output,
            item: yaml("{id: mains, channels: 2}"),
        })
        .unwrap();
        assert_eq!(d.show().audio.outputs[0].channels, ["1", "2"]);
    }

    const VIDEO: &str = "cute: 1
video:
  stages:
    - {id: main, width: 1920, height: 1080}
    - {id: cyc, name: Cyc, width: 4000, height: 1000}
  displays:
    - {id: left, name: DISPLAY2, stage: cyc, region: {x: 0, width: 2000, height: 1000}}
    - {id: front, stage: main}
cue_lists:
  - id: main
    cues:
      - {type: image, id: i, number: 1, file: a.png, stage: cyc}
      - {type: image, id: j, number: 2, file: b.png}
";

    #[test]
    fn renaming_a_stage_carries_cues_and_displays_along() {
        let mut d = Document::parse(VIDEO).unwrap();
        d.apply(&field(Part::Stage, "cyc", &["id"], Some("wall")))
            .unwrap();
        let show = d.show();
        assert_eq!(show.video.stages[1].id, "wall");
        assert_eq!(show.video.displays[0].stage, "wall");
        assert_eq!(
            show.find("i").unwrap().visual().unwrap().stage.as_deref(),
            Some("wall")
        );
        // The cue on the first stage by default names none still.
        assert_eq!(show.find("j").unwrap().visual().unwrap().stage, None);
    }

    #[test]
    fn a_stage_in_use_isnt_deleted_and_regions_stay_inside() {
        let mut d = Document::parse(VIDEO).unwrap();
        let e = d
            .apply(&Edit::DeletePart {
                part: Part::Stage,
                id: "cyc".into(),
            })
            .unwrap_err();
        assert!(e.0.contains("cue 1, display \"left\" are on it"), "{e}");
        // Too small for the region a display shows.
        let e = d
            .apply(&field(Part::Stage, "cyc", &["width"], Some("1000")))
            .unwrap_err();
        assert!(e.0.contains("region goes outside stage"), "{e}");
        // A display on a stage the show doesn't have.
        let e = d
            .apply(&field(Part::Display, "front", &["stage"], Some("nope")))
            .unwrap_err();
        assert!(e.0.contains("unknown stage"), "{e}");
        let e = d
            .apply(&Edit::AddPart {
                part: Part::Stage,
                item: yaml("{id: main, width: 10, height: 10}"),
            })
            .unwrap_err();
        assert!(e.0.contains("already has a stage \"main\""), "{e}");
        // Unused: fine.
        d.apply(&Edit::AddPart {
            part: Part::Stage,
            item: yaml("{id: spare, width: 800, height: 600}"),
        })
        .unwrap();
        d.apply(&field(Part::Display, "front", &["stage"], Some("spare")))
            .unwrap();
        d.apply(&field(
            Part::Display,
            "front",
            &["region"],
            Some("{x: 0, y: 0, width: 400, height: 600}"),
        ))
        .unwrap();
        d.apply(&Edit::DeletePart {
            part: Part::Display,
            id: "left".into(),
        })
        .unwrap();
        d.apply(&Edit::DeletePart {
            part: Part::Stage,
            id: "cyc".into(),
        })
        .unwrap_err(); // cue 1 is still on it
        let show = d.show();
        assert_eq!(show.video.displays.len(), 1);
        assert_eq!(show.video.displays[0].region.unwrap().width, 400);
    }
}
