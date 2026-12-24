//! The device patch: where a show's audio devices play on this computer.
//!
//! A show names its audio devices (cute's `audio.devices`) after the
//! interfaces it was made on. A [`Patch`] says, for this computer, which
//! interface is the main one (its clock is the show's), and for each of the
//! show's devices whether it plays, on which interface, and where its lowest
//! channel lands. [`auto_patch`] makes one by matching names; [`open`]
//! opens the interfaces a patch needs and works out each one's routing.
//! Interfaces beyond the main one are [`Follower`]s, kept in time with it
//! by [`steer`].

use crate::Clip;
use crate::mixer::{self, mixer};
use crate::output::{self, DeviceInfo, Output};
use crate::player::{AudioOutput, Routing, SlotRoute, slots};
use crate::sync::{ClockSync, Steer};
use cute_engine::show::Show;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

/// Where the show's audio devices (slots) play on this computer.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Deserialize, serde::Serialize))]
pub struct Patch {
    /// The main interface's name; None: the system default.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub device: Option<String>,
    /// Slot id ("" for a show without audio devices) -> how it plays. Slots
    /// not here keep the default: the first plays on the main interface
    /// where the show puts it, others don't.
    #[cfg_attr(feature = "serde", serde(default))]
    pub slots: BTreeMap<String, SlotPatch>,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Deserialize, serde::Serialize))]
pub struct SlotPatch {
    /// Whether it plays (in a patch file, left out: it does).
    #[cfg_attr(feature = "serde", serde(default = "plays"))]
    pub play: bool,
    /// The interface channel the slot's lowest routed channel lands on;
    /// None: where the show puts it.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub first_channel: Option<u32>,
    /// Another interface to play on; None: the main one.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub device: Option<String>,
}

#[cfg(feature = "serde")]
fn plays() -> bool {
    true
}

/// Where a show's patch came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum PatchHow {
    /// Chosen for this show (saved, or given on the command line).
    Saved,
    /// A device named in the show is connected.
    Matched,
    /// Nothing saved or matched: the usual device.
    Default,
}

/// The connected device a name means: the one named exactly, else the first
/// whose name contains it (ignoring case).
pub fn find_device(connected: &[DeviceInfo], wanted: &str) -> Option<String> {
    let wanted = wanted.trim().to_lowercase();
    if wanted.is_empty() {
        return None;
    }
    connected
        .iter()
        .find(|c| c.name.to_lowercase() == wanted)
        .or_else(|| {
            connected
                .iter()
                .find(|c| c.name.to_lowercase().contains(&wanted))
        })
        .map(|c| c.name.clone())
}

/// A patch for a show with none chosen: each of the show's audio devices
/// whose name matches a `connected` device (exactly, else in part) plays on
/// it, the first of them being the main interface; the others are silent.
/// If none match, the first plays on `fallback`.
pub fn auto_patch(
    show: &Show,
    connected: &[DeviceInfo],
    fallback: Option<String>,
) -> (Patch, PatchHow) {
    let mut main: Option<String> = None;
    let mut slots = BTreeMap::new();
    for d in &show.audio.devices {
        let found = find_device(connected, &d.name);
        if main.is_none() {
            main = found.clone();
        }
        slots.insert(
            d.id.clone(),
            SlotPatch {
                play: found.is_some(),
                first_channel: None,
                device: found.filter(|f| Some(f) != main.as_ref()),
            },
        );
    }
    match main {
        Some(main) => (
            Patch {
                device: Some(main),
                slots,
            },
            PatchHow::Matched,
        ),
        None => (
            Patch {
                device: fallback,
                slots: BTreeMap::new(),
            },
            PatchHow::Default,
        ),
    }
}

/// A mixer's queues: commands in, what it's done with out.
pub type MixerQueues = (
    rtrb::Producer<mixer::Command>,
    rtrb::Consumer<mixer::Garbage>,
);

/// A mixer playing on the device named like `name` (None: the default).
pub fn open_output(name: Option<&str>) -> Result<(Output, MixerQueues), String> {
    let (dev, rate, channels) = output::open_device(name)?;
    let (mix, commands, garbage) = mixer(rate, channels);
    let out = output::start(dev, mix)?;
    Ok((out, (commands, garbage)))
}

/// Another interface, kept in time with the main one.
pub struct Follower {
    pub output: Output,
    pub sync: ClockSync,
}

/// The interfaces a show plays on, open and routed.
pub struct Interfaces {
    /// The main interface: its clock is the show's.
    pub main: Output,
    queues: MixerQueues,
    /// The others, in the order the show's devices first ask for them.
    pub others: Vec<(Output, MixerQueues)>,
    /// How each slot the patch names plays.
    pub routes: HashMap<String, SlotRoute>,
    routing: Routing,
    lanes: Vec<Routing>,
    /// What won't play as written (missing interfaces, channels past the end...).
    pub warnings: Vec<String>,
}

impl Interfaces {
    /// Every interface, the main one first.
    pub fn all(&self) -> impl Iterator<Item = &Output> {
        std::iter::once(&self.main).chain(self.others.iter().map(|(o, _)| o))
    }

    /// The audio output feeding every interface's mixer, the main
    /// interface, and the followers to [`steer`].
    pub fn play(self, clips: HashMap<String, Arc<Clip>>) -> (AudioOutput, Output, Vec<Follower>) {
        let (commands, garbage) = self.queues;
        let mut audio = AudioOutput::new(clips, self.routing, self.main.rate, commands, garbage);
        let mut followers = Vec::new();
        for ((o, (commands, garbage)), r) in self.others.into_iter().zip(self.lanes) {
            audio = audio.with_mixer(r, o.rate, commands, garbage);
            followers.push(Follower {
                sync: ClockSync::new(o.rate),
                output: o,
            });
        }
        (audio, self.main, followers)
    }
}

/// The interfaces a patch plays on, by name, and how each slot plays: what
/// [`open`] opens, and what a render renders.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    /// The interfaces beyond the main one, in the order the show's devices
    /// first ask for them. A slot's [`SlotRoute::interface`] is 0 for the
    /// main one, else 1 + its place here.
    pub others: Vec<String>,
    /// How each slot the patch names plays.
    pub routes: HashMap<String, SlotRoute>,
    /// Slots asked to play on interfaces that aren't connected (silent).
    pub warnings: Vec<String>,
}

/// Which interface each playing slot of `patch` asks for, given that the
/// main interface is `main` (its name as connected). A slot whose interface
/// isn't in `connected` is silent, with a warning.
pub fn plan(show: &Show, patch: &Patch, connected: &[DeviceInfo], main: &str) -> Plan {
    let mut others: Vec<String> = Vec::new();
    let mut routes: HashMap<String, SlotRoute> = HashMap::new();
    let mut warnings = Vec::new();
    for slot in slots(show) {
        let Some(s) = patch.slots.get(&slot.id) else {
            continue;
        };
        let interface = match &s.device {
            None => Some(0),
            Some(_) if !s.play => Some(0),
            Some(wanted) => match find_device(connected, wanted) {
                Some(name) if name == main => Some(0),
                Some(name) => Some(match others.iter().position(|o| *o == name) {
                    Some(i) => i + 1,
                    None => {
                        others.push(name);
                        others.len()
                    }
                }),
                None => {
                    let label = if slot.id.is_empty() {
                        "The show's outputs".to_string()
                    } else {
                        format!("Device {:?}", slot.id)
                    };
                    warnings.push(format!(
                        "{label} plays on {wanted:?}, which isn't connected: it won't be heard"
                    ));
                    None
                }
            },
        };
        routes.insert(
            slot.id.clone(),
            SlotRoute {
                play: s.play && interface.is_some(),
                first_channel: s.first_channel,
                interface: interface.unwrap_or(0),
            },
        );
    }
    Plan {
        others,
        routes,
        warnings,
    }
}

/// Each interface's routing (the main one first) for `channels` (each
/// interface's channel count, the main one first), with what won't play as
/// written. `names` label the warnings when there are several interfaces.
pub fn routings(
    show: &Show,
    routes: &HashMap<String, SlotRoute>,
    channels: &[usize],
    names: &[&str],
) -> (Vec<Routing>, Vec<String>) {
    let mut warnings = Vec::new();
    let mut all = Vec::new();
    for (i, &n) in channels.iter().enumerate() {
        let (routing, w) = Routing::patched_on(show, n, routes, i);
        if channels.len() > 1 {
            let name = names.get(i).copied().unwrap_or("?");
            warnings.extend(w.into_iter().map(|w| format!("{name}: {w}")));
        } else {
            warnings.extend(w);
        }
        all.push(routing);
    }
    (all, warnings)
}

/// Open the interfaces `patch` needs for `show`: the main one (the default
/// device, with a warning, if it can't be opened), then each other one a
/// playing slot asks for. A slot whose interface isn't connected or won't
/// open is silent, with a warning. `connected`: the devices here now.
pub fn open(show: &Show, patch: &Patch, connected: &[DeviceInfo]) -> Result<Interfaces, String> {
    let mut warnings = Vec::new();
    let (main, queues) = match open_output(patch.device.as_deref()) {
        Ok(opened) => opened,
        Err(e) if patch.device.is_some() => {
            let opened = open_output(None)?;
            warnings.push(format!(
                "Couldn't play on {:?} ({e}): using the default device, {}.",
                patch.device.as_deref().unwrap_or_default(),
                opened.0.name
            ));
            opened
        }
        Err(e) => return Err(e),
    };
    let Plan {
        others: wanted,
        mut routes,
        warnings: plan_warnings,
    } = plan(show, patch, connected, &main.name);
    warnings.extend(plan_warnings);
    // Open each other interface; slots on one that won't open are silent.
    let mut others: Vec<(Output, MixerQueues)> = Vec::new();
    let mut opened_as: Vec<Option<usize>> = vec![Some(0)];
    for name in &wanted {
        match open_output(Some(name)) {
            Ok(opened) => {
                others.push(opened);
                opened_as.push(Some(others.len()));
            }
            Err(e) => {
                warnings.push(format!("Couldn't play on {name:?}: {e}"));
                opened_as.push(None);
            }
        }
    }
    for route in routes.values_mut() {
        match opened_as.get(route.interface).copied().flatten() {
            Some(i) => route.interface = i,
            None => {
                route.play = false;
                route.interface = 0;
            }
        }
    }
    let channels: Vec<usize> = std::iter::once(main.channels)
        .chain(others.iter().map(|(o, _)| o.channels))
        .collect();
    let names: Vec<&str> = std::iter::once(main.name.as_str())
        .chain(others.iter().map(|(o, _)| o.name.as_str()))
        .collect();
    let (mut all, route_warnings) = routings(show, &routes, &channels, &names);
    warnings.extend(route_warnings);
    let lanes = all.split_off(1);
    let routing = all.pop().expect("the main interface's routing");
    Ok(Interfaces {
        main,
        queues,
        others,
        routes,
        routing,
        lanes,
        warnings,
    })
}

/// Keep the followers in time with the main interface: call every few
/// milliseconds while the show runs.
pub fn steer(main: &Output, followers: &mut [Follower]) {
    let Some(main) = main.heard_offset() else {
        return;
    };
    let now = output::steady_now();
    for f in followers {
        let Some(offset) = f.output.heard_offset() else {
            continue;
        };
        // Heard clock = now - offset, so the follower is ahead by main - offset.
        match f.sync.update(now, main - offset) {
            Steer::Jump(frames) => f.output.control.jump(frames),
            Steer::Speed(speed) => f.output.control.set_speed(speed),
            Steer::Nothing => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(name: &str) -> DeviceInfo {
        DeviceInfo {
            name: name.into(),
            channels: 8,
            rate: 48000,
            default: false,
        }
    }

    #[test]
    fn names_match_exactly_then_in_part() {
        let here = [device("Speakers (USB Audio)"), device("USB")];
        assert_eq!(find_device(&here, "usb").as_deref(), Some("USB"));
        assert_eq!(
            find_device(&here, "speakers").as_deref(),
            Some("Speakers (USB Audio)")
        );
        assert_eq!(find_device(&here, "Focusrite"), None);
        assert_eq!(find_device(&here, "  "), None);
    }

    #[test]
    fn auto_patch_plays_each_device_found() {
        let show = cute_engine::load_str(
            "cute: 1
audio:
  outputs: [{id: mains, channels: [L, R]}, {id: fx, channels: [L, R]}]
  devices:
    - {id: a, name: Gone, routes: {mains: [1, 2]}}
    - {id: b, name: Focusrite, routes: {fx: [1, 2]}}
    - {id: c, name: MOTU, routes: {fx: [3, 4]}}
cue_lists: [{id: main, cues: []}]",
        )
        .unwrap();
        let here = [device("Focusrite USB"), device("MOTU M4")];
        let (patch, how) = auto_patch(&show, &here, Some("Fallback".into()));
        assert_eq!(how, PatchHow::Matched);
        assert_eq!(patch.device.as_deref(), Some("Focusrite USB"));
        assert!(!patch.slots["a"].play, "not connected: silent");
        assert_eq!(
            (patch.slots["b"].play, &patch.slots["b"].device),
            (true, &None)
        );
        assert_eq!(patch.slots["c"].device.as_deref(), Some("MOTU M4"));

        // b plays on the main interface, c on MOTU (interface 1), a nowhere.
        let plan = plan(&show, &patch, &here, "Focusrite USB");
        assert_eq!(plan.others, ["MOTU M4"]);
        assert_eq!(
            (plan.routes["b"].play, plan.routes["b"].interface),
            (true, 0)
        );
        assert_eq!(
            (plan.routes["c"].play, plan.routes["c"].interface),
            (true, 1)
        );
        assert!(!plan.routes["a"].play);
        assert!(plan.warnings.is_empty());

        let (patch, how) = auto_patch(&show, &[], Some("Fallback".into()));
        assert_eq!(how, PatchHow::Default);
        assert_eq!(patch.device.as_deref(), Some("Fallback"));
        assert!(patch.slots.is_empty());
    }

    #[test]
    fn a_slot_on_an_interface_not_here_is_silent() {
        let show = cute_engine::load_str(
            "cute: 1
audio:
  outputs: [{id: mains, channels: [L, R]}]
  devices: [{id: a, routes: {mains: [1, 2]}}]
cue_lists: [{id: main, cues: []}]",
        )
        .unwrap();
        let mut patch = Patch::default();
        patch.slots.insert(
            "a".into(),
            SlotPatch {
                play: true,
                first_channel: None,
                device: Some("Gone".into()),
            },
        );
        let plan = plan(&show, &patch, &[device("Speakers")], "Speakers");
        assert!(!plan.routes["a"].play);
        assert!(plan.others.is_empty());
        assert!(plan.warnings[0].contains("\"Gone\", which isn't connected"));
    }
}
