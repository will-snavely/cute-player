//! The device patch from the command line: `--device` and `--patch`, and
//! saying where each of the show's audio devices will play.

use cute_audio::output::DeviceInfo;
use cute_audio::patch::{Patch, PatchHow, SlotPatch, auto_patch, find_device};
use cute_audio::slots;
use cute_engine::show::Show;
use std::collections::HashMap;

pub const HELP: &str = "  By default each of the show's audio devices plays on the interface of the
  same name (or one whose name contains it), the first found being the main
  interface; devices not connected are silent.
    --device NAME                  the main interface (its clock is the show's)
    --patch DEVICE=INTERFACE       play the show's DEVICE on INTERFACE (or main)
    --patch DEVICE=INTERFACE@CH    ... with its lowest channel on channel CH
    --patch DEVICE=@CH             ... on the main interface, from channel CH
    --patch DEVICE=off             don't play it
  For a show that names no devices, leave out DEVICE=: --patch @3.";

/// The patch the options ask for: matched by name, then `--device`, then
/// each `--patch`.
pub fn from_options(
    show: &Show,
    opts: &HashMap<String, Vec<String>>,
    connected: &[DeviceInfo],
) -> Result<(Patch, PatchHow), String> {
    let device = opts.get("device").and_then(|v| v.last()).cloned();
    let (mut patch, mut how) = auto_patch(show, connected, device.clone());
    if let Some(d) = &device
        && how == PatchHow::Matched
    {
        // Devices matched by name stay where they were found.
        let matched = patch.device.clone();
        for s in patch.slots.values_mut() {
            if s.play && s.device.is_none() {
                s.device = matched.clone();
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
                Some(find_device(connected, interface).ok_or_else(|| {
                    format!(
                        "--patch {spec:?}: no interface like {interface:?} is connected \
                         (see `cute-player devices`)"
                    )
                })?)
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
    Ok((patch, how))
}

/// Where each of the show's audio devices plays by `patch`, a line each,
/// with what's wrong (not connected, too few channels).
pub fn describe(
    show: &Show,
    patch: &Patch,
    how: PatchHow,
    connected: &[DeviceInfo],
) -> Vec<String> {
    let info = |name: &str| -> Option<&DeviceInfo> {
        let found = find_device(connected, name)?;
        connected.iter().find(|d| d.name == found)
    };
    let main = match &patch.device {
        Some(name) => info(name),
        None => connected.iter().find(|d| d.default),
    };
    let mut lines = Vec::new();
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

    #[test]
    fn devices_match_by_name_and_patches_move_them() {
        let show = cute_engine::load_str(SHOW).unwrap();
        let here = [
            device("Speakers", 2, true),
            device("Focusrite USB", 8, false),
            device("MOTU M4", 4, false),
        ];
        let (patch, how) = from_options(&show, &opts(&[]), &here).unwrap();
        assert_eq!(
            (patch.device.as_deref(), how),
            (Some("Focusrite USB"), PatchHow::Matched)
        );
        assert!(patch.slots["desk"].play && !patch.slots["booth"].play);
        let lines = describe(&show, &patch, how, &here).join("\n");
        assert!(
            lines.contains("Device \"desk\" (Focusrite): channels 1-2 on Focusrite USB"),
            "{lines}"
        );
        assert!(
            lines.contains("Device \"booth\" (Realtek): silent"),
            "{lines}"
        );

        let o = opts(&[("device", "Speakers"), ("patch", "booth=motu@1")]);
        let (patch, how) = from_options(&show, &o, &here).unwrap();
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
        let lines = describe(&show, &patch, how, &here).join("\n");
        assert!(lines.contains("Main interface: Speakers"), "{lines}");
        assert!(lines.contains("channels 1-2 on MOTU M4"), "{lines}");

        let o = opts(&[("patch", "desk=@2"), ("patch", "booth=off")]);
        let (patch, _) = from_options(&show, &o, &[device("Speakers", 2, true)]).unwrap();
        let lines = describe(
            &show,
            &patch,
            PatchHow::Saved,
            &[device("Speakers", 2, true)],
        )
        .join("\n");
        assert!(
            lines.contains("channels 2-3 on Speakers, which has 2: PAST THE END"),
            "{lines}"
        );
    }

    #[test]
    fn bad_patches_say_why() {
        let show = cute_engine::load_str(SHOW).unwrap();
        let here = [device("Speakers", 2, true)];
        let err = |spec: &str| from_options(&show, &opts(&[("patch", spec)]), &here).unwrap_err();
        assert!(err("@3").contains("which device? DEVICE=INTERFACE (the show's: desk, booth)"));
        assert!(err("stage=main").contains("no audio device \"stage\""));
        assert!(err("desk=Focusrite").contains("no interface like \"Focusrite\" is connected"));
        assert!(err("desk=main@0").contains("isn't a channel"));

        let plain = cute_engine::load_str(
            "cute: 1\naudio: {outputs: [{id: m, channels: 2}]}\ncue_lists: [{id: main, cues: []}]",
        )
        .unwrap();
        let (patch, _) = from_options(&plain, &opts(&[("patch", "@3")]), &here).unwrap();
        assert_eq!(patch.slots[""].first_channel, Some(3));
    }
}
