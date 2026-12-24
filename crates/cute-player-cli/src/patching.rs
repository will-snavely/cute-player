//! The device patch from the command line: a patch file, `--device` and
//! `--patch`; saying where each of the show's audio devices will play; and
//! saving it all to a patch file.

use cute_audio::output::DeviceInfo;
use cute_audio::patch::{Patch, PatchHow, SlotPatch, auto_patch, find_device};
use cute_audio::patch_file::{self, Kept, PatchFile};
use cute_audio::slots;
use cute_engine::show::Show;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub const HELP: &str = "  By default each of the show's audio devices plays on the interface of the
  same name (or one whose name contains it), the first found being the main
  interface; devices not connected are silent.
    --patch-file FILE              start from a patch file (the app saves them:
                                   Show > Save patch); a file beside the show
                                   named like it (show.patch.yaml) is used
                                   unless this names another
    --device NAME                  the main interface (its clock is the show's)
    --patch DEVICE=INTERFACE       play the show's DEVICE on INTERFACE (or main)
    --patch DEVICE=INTERFACE@CH    ... with its lowest channel on channel CH
    --patch DEVICE=@CH             ... on the main interface, from channel CH
    --patch DEVICE=off             don't play it
  For a show that names no devices, leave out DEVICE=: --patch @3.
  check --save-patch FILE saves the patch it worked out, to use again.";

/// The patch the options chose, and where it came from.
#[derive(Debug, Clone)]
pub struct Chosen {
    pub patch: Patch,
    pub how: PatchHow,
    /// The patch file it started from.
    pub file: Option<PathBuf>,
    /// That file's displays (the app's), kept to save again.
    pub displays: Option<Kept>,
}

/// The patch the options ask for: from `--patch-file` (or the file beside
/// the show), else matched by name; then `--device`, then each `--patch`.
/// `absent_ok`: `--patch` may name interfaces that aren't connected (to
/// render for them).
pub fn from_options(
    show: &Show,
    show_path: &Path,
    opts: &HashMap<String, Vec<String>>,
    connected: &[DeviceInfo],
    absent_ok: bool,
) -> Result<Chosen, String> {
    let device = opts.get("device").and_then(|v| v.last()).cloned();
    let named = opts
        .get("patch-file")
        .and_then(|v| v.last())
        .map(PathBuf::from);
    let beside = patch_file::beside(show_path);
    let file = named.or_else(|| beside.is_file().then_some(beside));
    let read: Option<PatchFile<Kept>> = file
        .as_deref()
        .map(|f| patch_file::read(f).map_err(|e| format!("patch file {e}")))
        .transpose()?;
    let (displays, audio) = match read {
        Some(f) => (f.displays, f.audio),
        None => (None, None),
    };
    let (mut patch, mut how) = match audio {
        Some(p) => (p, PatchHow::Saved),
        None => auto_patch(show, connected, device.clone()),
    };
    if let Some(d) = &device
        && how != PatchHow::Default
    {
        // Devices already placed on the main interface stay on it.
        let main = patch.device.clone();
        for s in patch.slots.values_mut() {
            if s.play && s.device.is_none() {
                s.device = main.clone();
            }
        }
        patch.device = Some(d.clone());
        how = PatchHow::Saved;
    }
    let all = slots(show);
    let ids = || {
        all.iter()
            .map(|s| s.id.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    for spec in opts.get("patch").into_iter().flatten() {
        let (slot, target) = match spec.split_once('=') {
            Some((s, t)) => (s.trim(), t.trim()),
            None => ("", spec.trim()),
        };
        let Some(found) = all.iter().find(|s| s.id == slot) else {
            return Err(if slot.is_empty() {
                format!(
                    "--patch {spec:?}: which device? DEVICE=INTERFACE (the show's: {})",
                    ids()
                )
            } else {
                format!(
                    "--patch {spec:?}: the show has no audio device {slot:?} (it has: {})",
                    ids()
                )
            });
        };
        let entry = if target.eq_ignore_ascii_case("off") {
            SlotPatch {
                play: false,
                first_channel: None,
                device: None,
            }
        } else {
            let (interface, channel) = match target.rsplit_once('@') {
                Some((i, c)) => {
                    let c = c
                        .trim()
                        .parse::<u32>()
                        .ok()
                        .filter(|c| *c >= 1)
                        .ok_or_else(|| {
                            format!("--patch {spec:?}: {c:?} isn't a channel (1 or more)")
                        })?;
                    (i.trim(), Some(c))
                }
                None => (target, None),
            };
            let device = if interface.is_empty() || interface.eq_ignore_ascii_case("main") {
                None
            } else {
                match find_device(connected, interface) {
                    Some(found) => Some(found),
                    None if absent_ok => Some(interface.to_string()),
                    None => {
                        return Err(format!(
                            "--patch {spec:?}: no interface like {interface:?} is connected \
                             (see `cute-player devices`)"
                        ));
                    }
                }
            };
            SlotPatch {
                play: true,
                first_channel: channel,
                device,
            }
        };
        patch.slots.insert(found.id.clone(), entry);
        how = PatchHow::Saved;
    }
    Ok(Chosen {
        patch,
        how,
        file,
        displays,
    })
}

/// Save `chosen` (its patch, and the displays of the file it came from) as
/// a patch file.
pub fn save(show: &Show, chosen: &Chosen, path: &Path) -> Result<(), String> {
    let file = PatchFile::new(
        &show.title,
        Some(chosen.patch.clone()),
        chosen.displays.clone(),
    );
    patch_file::write(path, &file)
}

/// For rendering: the connected interfaces, plus a stand-in for each one
/// `patch` names that isn't connected (with as many channels as the show
/// sends it, at least 2), and the main interface's name. `channels`: the
/// main interface's channel count instead of its own.
pub fn offline(
    show: &Show,
    patch: &Patch,
    connected: &[DeviceInfo],
    channels: Option<u16>,
) -> (Vec<DeviceInfo>, String) {
    let mut here = connected.to_vec();
    // The highest channel each interface (None: the main one) is sent.
    let mut highest: HashMap<Option<String>, u32> = HashMap::new();
    for (index, slot) in slots(show).into_iter().enumerate() {
        let asked = patch.slots.get(&slot.id);
        if !asked.map_or(index == 0, |s| s.play) || slot.needs == 0 {
            continue;
        }
        let first = asked.and_then(|s| s.first_channel).unwrap_or(slot.lowest);
        let on = asked.and_then(|s| s.device.clone());
        let top = highest.entry(on).or_default();
        *top = (*top).max(first + slot.needs - 1);
    }
    let stand_in = |name: &str, on: Option<String>, default: bool| DeviceInfo {
        name: name.to_string(),
        channels: highest.get(&on).copied().unwrap_or(0).max(2) as u16,
        rate: 48000,
        default,
    };
    let main = match &patch.device {
        Some(name) => match find_device(&here, name) {
            Some(found) => found,
            None => {
                here.push(stand_in(name, None, false));
                name.clone()
            }
        },
        None => match here.iter().find(|d| d.default) {
            Some(d) => d.name.clone(),
            None => {
                here.push(stand_in("the default output", None, true));
                "the default output".to_string()
            }
        },
    };
    for s in patch.slots.values() {
        if let Some(name) = s.device.as_deref().filter(|_| s.play)
            && find_device(&here, name).is_none()
        {
            here.push(stand_in(name, Some(name.to_string()), false));
        }
    }
    if let Some(c) = channels
        && let Some(d) = here.iter_mut().find(|d| d.name == main)
    {
        d.channels = c;
    }
    (here, main)
}

/// Where each of the show's audio devices plays by the chosen patch, a line
/// each, with what's wrong (not connected, too few channels).
pub fn describe(show: &Show, chosen: &Chosen, connected: &[DeviceInfo]) -> Vec<String> {
    let (patch, how) = (&chosen.patch, chosen.how);
    let info = |name: &str| -> Option<&DeviceInfo> {
        let found = find_device(connected, name)?;
        connected.iter().find(|d| d.name == found)
    };
    let main = match &patch.device {
        Some(name) => info(name),
        None => connected.iter().find(|d| d.default),
    };
    let mut lines = Vec::new();
    if let Some(f) = &chosen.file {
        lines.push(format!("Patch: from {}", f.display()));
    }
    match (&patch.device, main) {
        (_, Some(m)) => lines.push(format!(
            "Main interface: {} ({} ch, {} Hz){}",
            m.name,
            m.channels,
            m.rate,
            match how {
                PatchHow::Matched => ", matched by the show's device names",
                PatchHow::Default if show.audio.devices.is_empty() => "",
                PatchHow::Default => ": none of the show's devices is connected",
                PatchHow::Saved => "",
            }
        )),
        (Some(name), None) => lines.push(format!(
            "Main interface: {name:?} isn't connected: the default device plays instead"
        )),
        (None, None) => lines.push("Main interface: no sound output found".into()),
    }
    for (index, slot) in slots(show).into_iter().enumerate() {
        let asked = patch.slots.get(&slot.id);
        let play = asked.map_or(index == 0, |s| s.play);
        let what = if slot.id.is_empty() {
            "The show's outputs".to_string()
        } else if slot.name.is_empty() {
            format!("Device {:?}", slot.id)
        } else {
            format!("Device {:?} ({})", slot.id, slot.name)
        };
        if !play {
            lines.push(format!("  {what}: silent"));
            continue;
        }
        let first = asked.and_then(|s| s.first_channel).unwrap_or(slot.lowest);
        if slot.needs == 0 {
            lines.push(if slot.id.is_empty() {
                // No outputs: each sound's channels in order, from `first`.
                format!("  Sounds: from channel {first} of the main interface")
            } else {
                format!("  {what}: routes nothing")
            });
            continue;
        }
        let last = first + slot.needs - 1;
        let span = if slot.needs == 1 {
            format!("channel {first}")
        } else {
            format!("channels {first}-{last}")
        };
        let on = match asked.and_then(|s| s.device.as_deref()) {
            Some(name) => info(name),
            None => main,
        };
        match (on, asked.and_then(|s| s.device.as_deref())) {
            (Some(d), _) if u32::from(d.channels) < last => lines.push(format!(
                "  {what}: {span} on {}, which has {}: PAST THE END, partly unheard",
                d.name, d.channels
            )),
            (Some(d), _) => lines.push(format!("  {what}: {span} on {}", d.name)),
            (None, Some(name)) => lines.push(format!(
                "  {what}: plays on {name:?}, which ISN'T CONNECTED: unheard"
            )),
            (None, None) => lines.push(format!("  {what}: {span} on the main interface")),
        }
    }
    let silent = slots(show)
        .iter()
        .enumerate()
        .any(|(i, s)| !patch.slots.get(&s.id).map_or(i == 0, |p| p.play));
    if silent && how != PatchHow::Saved {
        lines.push("  (play a silent device with --patch DEVICE=INTERFACE)".into());
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHOW: &str = "cute: 1
audio:
  outputs: [{id: mains, channels: [L, R]}, {id: fx, channels: [L, R]}]
  devices:
    - {id: desk, name: Focusrite, routes: {mains: [1, 2]}}
    - {id: booth, name: Realtek, routes: {fx: [3, 4]}}
cue_lists: [{id: main, cues: []}]";

    fn device(name: &str, channels: u16, default: bool) -> DeviceInfo {
        DeviceInfo {
            name: name.into(),
            channels,
            rate: 48000,
            default,
        }
    }

    fn opts(pairs: &[(&str, &str)]) -> HashMap<String, Vec<String>> {
        let mut m: HashMap<String, Vec<String>> = HashMap::new();
        for (k, v) in pairs {
            m.entry(k.to_string()).or_default().push(v.to_string());
        }
        m
    }

    /// A show file's path where nothing is beside it.
    fn nowhere() -> PathBuf {
        std::env::temp_dir().join("cute-player-no-such-folder/show.yaml")
    }

    fn choose(show: &Show, o: &HashMap<String, Vec<String>>, here: &[DeviceInfo]) -> Chosen {
        from_options(show, &nowhere(), o, here, false).unwrap()
    }

    #[test]
    fn devices_match_by_name_and_patches_move_them() {
        let show = cute_engine::load_str(SHOW).unwrap();
        let here = [
            device("Speakers", 2, true),
            device("Focusrite USB", 8, false),
            device("MOTU M4", 4, false),
        ];
        let chosen = choose(&show, &opts(&[]), &here);
        let (patch, how) = (&chosen.patch, chosen.how);
        assert_eq!(
            (patch.device.as_deref(), how),
            (Some("Focusrite USB"), PatchHow::Matched)
        );
        assert!(patch.slots["desk"].play && !patch.slots["booth"].play);
        let lines = describe(&show, &chosen, &here).join("\n");
        assert!(
            lines.contains("Device \"desk\" (Focusrite): channels 1-2 on Focusrite USB"),
            "{lines}"
        );
        assert!(
            lines.contains("Device \"booth\" (Realtek): silent"),
            "{lines}"
        );

        let o = opts(&[("device", "Speakers"), ("patch", "booth=motu@1")]);
        let chosen = choose(&show, &o, &here);
        let (patch, how) = (&chosen.patch, chosen.how);
        assert_eq!(
            (patch.device.as_deref(), how),
            (Some("Speakers"), PatchHow::Saved)
        );
        assert_eq!(
            patch.slots["desk"].device.as_deref(),
            Some("Focusrite USB"),
            "stays where found"
        );
        let booth = &patch.slots["booth"];
        assert_eq!(
            (booth.play, booth.first_channel, booth.device.as_deref()),
            (true, Some(1), Some("MOTU M4"))
        );
        let lines = describe(&show, &chosen, &here).join("\n");
        assert!(lines.contains("Main interface: Speakers"), "{lines}");
        assert!(lines.contains("channels 1-2 on MOTU M4"), "{lines}");

        let o = opts(&[("patch", "desk=@2"), ("patch", "booth=off")]);
        let speakers = [device("Speakers", 2, true)];
        let chosen = choose(&show, &o, &speakers);
        let lines = describe(&show, &chosen, &speakers).join("\n");
        assert!(
            lines.contains("channels 2-3 on Speakers, which has 2: PAST THE END"),
            "{lines}"
        );
    }

    #[test]
    fn a_patch_file_saved_is_used_again_and_beside_the_show_by_itself() {
        let show = cute_engine::load_str(SHOW).unwrap();
        let dir = std::env::temp_dir().join(format!("cute-player-patch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let show_path = dir.join("hamlet.yaml");
        let here = [device("Speakers", 2, true), device("MOTU M4", 4, false)];

        // Worked out from options, then saved beside the show.
        let o = opts(&[("patch", "desk=main"), ("patch", "booth=motu@3")]);
        let chosen = from_options(&show, &show_path, &o, &here, false).unwrap();
        assert_eq!(chosen.file, None);
        let saved = patch_file::beside(&show_path);
        save(&show, &chosen, &saved).unwrap();

        // Found by itself next time, and nothing else needed.
        let again = from_options(&show, &show_path, &opts(&[]), &here, false).unwrap();
        assert_eq!(again.file.as_deref(), Some(saved.as_path()));
        assert_eq!(again.patch, chosen.patch);
        assert_eq!(again.how, PatchHow::Saved);
        let lines = describe(&show, &again, &here).join("\n");
        assert!(lines.starts_with("Patch: from "), "{lines}");
        assert!(lines.contains("channels 3-4 on MOTU M4"), "{lines}");

        // --device moves the main interface. desk was on the main one with
        // no interface named (the system default), so it moves with it;
        // booth stays on the MOTU.
        let moved = from_options(
            &show,
            &show_path,
            &opts(&[("device", "MOTU")]),
            &here,
            false,
        )
        .unwrap();
        assert_eq!(moved.patch.device.as_deref(), Some("MOTU"));
        assert_eq!(moved.patch.slots["desk"].device, None);
        assert_eq!(
            moved.patch.slots["booth"].device.as_deref(),
            Some("MOTU M4")
        );

        // A broken file says so rather than being passed over.
        std::fs::write(&saved, "cute: 1").unwrap();
        let err = from_options(&show, &show_path, &opts(&[]), &here, false).unwrap_err();
        assert!(err.contains("not a cute-player patch file"), "{err}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn rendering_stands_in_for_interfaces_not_here() {
        let show = cute_engine::load_str(SHOW).unwrap();
        let o = opts(&[
            ("device", "Focusrite"),
            ("patch", "desk=main"),
            ("patch", "booth=MOTU@5"),
        ]);
        let chosen = from_options(&show, &nowhere(), &o, &[], true).unwrap();
        let (here, main) = offline(&show, &chosen.patch, &[], None);
        assert_eq!(main, "Focusrite");
        let channels = |name: &str| here.iter().find(|d| d.name == name).unwrap().channels;
        assert_eq!(channels("Focusrite"), 2, "desk: channels 1-2");
        assert_eq!(channels("MOTU"), 6, "booth: channels 5-6");
        let lines = describe(&show, &chosen, &here).join("\n");
        assert!(lines.contains("channels 5-6 on MOTU"), "{lines}");

        // Nothing at all connected: the default output, as many channels as asked.
        let chosen = from_options(&show, &nowhere(), &opts(&[]), &[], true).unwrap();
        let (here, main) = offline(&show, &chosen.patch, &[], Some(4));
        assert_eq!(main, "the default output");
        assert_eq!(here[0].channels, 4);
    }

    #[test]
    fn bad_patches_say_why() {
        let show = cute_engine::load_str(SHOW).unwrap();
        let here = [device("Speakers", 2, true)];
        let err = |spec: &str| {
            from_options(&show, &nowhere(), &opts(&[("patch", spec)]), &here, false).unwrap_err()
        };
        assert!(err("@3").contains("which device? DEVICE=INTERFACE (the show's: desk, booth)"));
        assert!(err("stage=main").contains("no audio device \"stage\""));
        assert!(err("desk=Focusrite").contains("no interface like \"Focusrite\" is connected"));
        assert!(err("desk=main@0").contains("isn't a channel"));

        let plain = cute_engine::load_str(
            "cute: 1\naudio: {outputs: [{id: m, channels: 2}]}\ncue_lists: [{id: main, cues: []}]",
        )
        .unwrap();
        let chosen = choose(&plain, &opts(&[("patch", "@3")]), &here);
        assert_eq!(chosen.patch.slots[""].first_channel, Some(3));
        let err = from_options(
            &show,
            &nowhere(),
            &opts(&[("patch-file", "/no/such/file.yaml")]),
            &here,
            false,
        )
        .unwrap_err();
        assert!(err.starts_with("patch file "), "{err}");
    }
}
