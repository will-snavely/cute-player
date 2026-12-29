//! `run`, `render` and `devices`: playing shows out loud.

use crate::patching;
use cute_audio::output::{self, Output};
use cute_audio::patch::{self, Follower};
use cute_audio::render::{Action, Interface, render_patched};
use cute_audio::{
    LoadedMedia, Loading, MediaFiles, engine_for, load_more_media, show_time, write_wav,
};
use cute_engine::Runner;
use cute_engine::show::Show;
use cute_engine::{Event, EventKind};
use std::collections::HashMap;
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// `--name value` options; repeated names keep every value.
pub fn options(args: &[&str]) -> Result<HashMap<String, Vec<String>>, String> {
    let mut found: HashMap<String, Vec<String>> = HashMap::new();
    let mut i = 0;
    while i < args.len() {
        let Some(name) = args[i].strip_prefix("--") else {
            return Err(format!("unexpected {:?}", args[i]));
        };
        let value = args
            .get(i + 1)
            .ok_or_else(|| format!("--{name} needs a value"))?;
        found
            .entry(name.to_string())
            .or_default()
            .push(value.to_string());
        i += 2;
    }
    Ok(found)
}

/// `--stream-over`: seconds, or `never` (default [`cute_audio::decode::STREAM_OVER`]).
fn stream_over(opts: &HashMap<String, Vec<String>>) -> Result<f64, String> {
    match opts.get("stream-over").and_then(|v| v.last()) {
        None => Ok(cute_audio::decode::STREAM_OVER),
        Some(v) if v == "never" => Ok(f64::INFINITY),
        Some(v) => v
            .parse::<f64>()
            .ok()
            .filter(|s| *s >= 0.0)
            .ok_or_else(|| format!("--stream-over: {v:?} isn't a number of seconds or never")),
    }
}

fn number(opts: &HashMap<String, Vec<String>>, name: &str) -> Result<Option<f64>, String> {
    opts.get(name)
        .and_then(|v| v.last())
        .map(|v| {
            v.parse::<f64>()
                .map_err(|_| format!("--{name}: {v:?} isn't a number"))
        })
        .transpose()
}

fn fail(message: impl std::fmt::Display) -> ExitCode {
    eprintln!("error: {message}");
    ExitCode::FAILURE
}

/// Where the show's media is: beside it, or in the `--media` folder.
pub fn media_files(show: &Show, path: &Path, args: &[&str]) -> Result<MediaFiles, String> {
    let opts = options(args)?;
    let folder = opts.get("media").and_then(|v| v.last()).map(PathBuf::from);
    if let Some(f) = &folder
        && !f.is_dir()
    {
        return Err(format!("--media: {} isn't a folder", f.display()));
    }
    Ok(MediaFiles::new(show, path).with_folder(folder))
}

/// Load a show and decode its sounds (or, with `Loading::Stream`, start on
/// the long ones), saying how long it took.
fn load(path: &Path, args: &[&str], loading: Loading) -> Result<(Show, LoadedMedia), String> {
    let show = cute_engine::load_file(path).map_err(|e| e.to_string())?;
    let started = Instant::now();
    let files = media_files(&show, path, args)?;
    let media = load_more_media(&show, &files, &LoadedMedia::default(), loading)
        .map_err(|errors| errors.join("\n       "))?;
    if !media.clips.is_empty() {
        let seconds: f64 = media.clips.values().map(|c| c.length()).sum();
        println!(
            "Loaded {} sound(s), {seconds:.1} s of audio, in {:.1} s.",
            media.clips.len(),
            started.elapsed().as_secs_f64()
        );
    }
    for w in &media.warnings {
        println!("  warning: {w}");
    }
    Ok((show, media))
}

fn label(show: &Show, id: &str) -> String {
    show.find(id).map_or_else(|| id.to_string(), |c| c.label())
}

fn describe(show: &Show, event: &Event) -> Option<String> {
    let cue = event.cue.as_deref().map(|id| label(show, id));
    let text = match &event.kind {
        EventKind::Start => format!("start    {}", cue?),
        EventKind::End => format!("end      {}", cue?),
        EventKind::Stopped => format!("stopped  {}", cue?),
        EventKind::Paused => format!("paused   {}", cue?),
        EventKind::Resumed => format!("resumed  {}", cue?),
        EventKind::Playhead => {
            format!("standby  {}", cue.unwrap_or_else(|| "(end of list)".into()))
        }
        EventKind::Log(text) => format!("log      {}: {text}", cue?),
        // The message names the cue and line.
        EventKind::Error(message) => format!("ERROR    {message}"),
        EventKind::Action | EventKind::Values(_) | EventKind::Look(_) => return None,
    };
    Some(format!("{:>9.3}  {text}", event.at))
}

pub fn devices() -> ExitCode {
    match output::devices() {
        Ok(list) if list.is_empty() => fail("no sound outputs found"),
        Ok(list) => {
            for d in list {
                println!(
                    "{} {}  ({} ch, {} Hz)",
                    if d.default { "*" } else { " " },
                    d.name,
                    d.channels,
                    d.rate
                );
            }
            ExitCode::SUCCESS
        }
        Err(e) => fail(e),
    }
}

/// Another interface's WAV beside `out`: `out-NAME.wav` (characters files
/// can't have become `_`).
fn named_after(out: &Path, name: &str) -> PathBuf {
    let stem = out
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "out".into());
    let ext = out
        .extension()
        .map(|e| e.to_string_lossy().into_owned())
        .unwrap_or_else(|| "wav".into());
    let safe: String = name
        .chars()
        .map(|c| {
            if c.is_control() || "<>:\"/\\|?*".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    out.with_file_name(format!("{stem}-{}.{ext}", safe.trim()))
}

pub fn render(path: &Path, out: &Path, args: &[&str]) -> ExitCode {
    let result = (|| -> Result<(), String> {
        let opts = options(args)?;
        let (show, media) = load(path, args, Loading::Whole)?;
        let mut script = Vec::new();
        for step in opts.get("do").into_iter().flatten() {
            let words: Vec<&str> = step.split_whitespace().collect();
            let t: f64 = words
                .first()
                .and_then(|w| w.parse().ok())
                .ok_or_else(|| format!("--do {step:?}: start with a time"))?;
            let id = || {
                words
                    .get(2)
                    .map(|s| s.to_string())
                    .ok_or_else(|| format!("--do {step:?}: which cue?"))
            };
            let action = match words.get(1).copied() {
                Some("go") => Action::Go(id()?),
                Some("start") => Action::Start(id()?),
                Some("stop") => Action::Stop(id()?),
                Some("pause") => Action::Pause(id()?),
                Some("resume") => Action::Resume(id()?),
                Some("stop_all") => Action::StopAll,
                _ => return Err(format!("--do {step:?}: unknown action")),
            };
            script.push((t, action));
        }
        if script.is_empty() {
            let list = show.cue_lists.first().ok_or("the show has no cue lists")?;
            script.push((0.0, Action::Go(list.id.clone())));
        }
        let rate = number(&opts, "rate")?.unwrap_or(48000.0) as u32;
        let channels = number(&opts, "channels")?
            .map(|c| {
                (c >= 1.0 && c <= f64::from(u16::MAX) && c.fract() == 0.0)
                    .then_some(c as u16)
                    .ok_or_else(|| format!("--channels: {c} isn't a channel count"))
            })
            .transpose()?;
        let length = number(&opts, "length")?;

        // The patch, as `run` would play it here; interfaces it names that
        // aren't connected are rendered too.
        let real = output::devices().unwrap_or_default();
        let chosen = patching::from_options(&show, path, &opts, &real, true)?;
        let (here, main) = patching::offline(&show, &chosen.patch, &real, channels);
        for line in patching::describe(&show, &chosen, &here) {
            println!("{line}");
        }
        let plan = patch::plan(&show, &chosen.patch, &here, &main);
        for w in &plan.warnings {
            println!("  warning: {w}");
        }
        let interface = |name: &str| Interface {
            name: name.to_string(),
            channels: here
                .iter()
                .find(|d| d.name == name)
                .map_or(2, |d| usize::from(d.channels)),
        };
        let interfaces: Vec<Interface> = std::iter::once(main.as_str())
            .chain(plan.others.iter().map(String::as_str))
            .map(interface)
            .collect();

        let shown = show.clone();
        let rendered = render_patched(
            show,
            media,
            &script,
            rate,
            &interfaces,
            &plan.routes,
            length,
        )
        .map_err(|e| e.to_string())?;
        for w in &rendered.warnings {
            println!("  warning: {w}");
        }
        for event in &rendered.events {
            if let Some(line) = describe(&shown, event) {
                println!("{line}");
            }
        }
        let several = !rendered.others.is_empty();
        let mut files = vec![(
            out.to_path_buf(),
            main.as_str(),
            rendered.channels,
            &rendered.samples,
        )];
        for other in &rendered.others {
            files.push((
                named_after(out, &other.name),
                other.name.as_str(),
                other.channels,
                &other.samples,
            ));
        }
        for (file, name, channels, samples) in files {
            write_wav(&file, rate, channels as u16, samples)?;
            let seconds = samples.len() as f64 / channels as f64 / f64::from(rate);
            if several {
                println!(
                    "Wrote {seconds:.2} s to {} ({name}, {channels} ch).",
                    file.display()
                );
            } else {
                println!("Wrote {seconds:.2} s to {}.", file.display());
            }
        }
        Ok(())
    })();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => fail(e),
    }
}

const HELP: &str = "  Enter / go [list]   GO (on the first list, or the one named)
  start <cue>         start a cue directly
  stop <cue|list>     stop it         stop       stop all (twice: at once)
  pause <cue|list>    pause it        resume <cue|list>
  standby <cue>       put the playhead on a cue
  status              what's running, and how the interfaces keep time
  q                   quit";

/// What's running, and each other interface's timing against the main one.
fn print_status(show: &Show, runner: &Runner, out: &Output, followers: &[Follower]) {
    let status = runner.engine.status();
    if status.is_empty() {
        println!("  nothing running");
    }
    for s in status {
        let length = s.duration.map_or(String::new(), |d| format!(" of {d:.1}"));
        let state = if s.paused {
            " (paused)"
        } else if !s.acting {
            " (waiting)"
        } else {
            ""
        };
        println!(
            "  {:>7.1}{length} s  {}{state}",
            s.elapsed,
            label(show, &s.cue)
        );
    }
    println!("  main interface: {}", out.name);
    for f in followers {
        match f.sync.gap() {
            Some(gap) => println!(
                "  {}: {:+.2} ms from the main interface, trimmed {:+.0} ppm, {} jump(s)",
                f.output.name,
                gap * 1000.0,
                (f.sync.speed() - 1.0) * 1e6,
                f.sync.jumps()
            ),
            None => println!("  {}: measuring...", f.output.name),
        }
    }
}

pub fn run(path: &Path, args: &[&str]) -> ExitCode {
    let result = (|| -> Result<(), String> {
        let opts = options(args)?;
        let (show, media) = load(path, args, Loading::Stream(stream_over(&opts)?))?;
        let first_list = show
            .cue_lists
            .first()
            .map(|l| l.id.clone())
            .ok_or("the show has no cue lists")?;
        let connected = output::devices().unwrap_or_default();
        let chosen = patching::from_options(&show, path, &opts, &connected, false)?;
        for line in patching::describe(&show, &chosen, &connected) {
            println!("{line}");
        }
        let interfaces = patch::open(&show, &chosen.patch, &connected)
            .map_err(|e| format!("{e} (see `cute-player devices`)"))?;
        for w in &interfaces.warnings {
            println!("  warning: {w}");
        }
        let shown = show.clone();
        let engine = engine_for(show, &media).map_err(|e| e.to_string())?;
        let (audio, out, mut followers) = interfaces.play(media.clips);
        let mut runner = Runner::new(engine).with(Box::new(audio));
        for line in runner.unplayed().into_iter().chain(shown.script_note()) {
            println!("  note: {line}");
        }
        let lookahead = number(&opts, "lookahead")?.unwrap_or(0.05);
        println!(
            "Playing on {} ({} ch, {} Hz).",
            out.name, out.channels, out.rate
        );
        for f in &followers {
            println!(
                "  and on {} ({} ch, {} Hz), kept in time with it.",
                f.output.name, f.output.channels, f.output.rate
            );
        }
        println!("Type 'help' for commands.");
        let standby = runner
            .engine
            .playhead(&first_list)
            .map_or("(end of list)".to_string(), |c| label(&shown, c));
        println!("standby  {standby}");

        let (tx, rx) = mpsc::channel::<Option<String>>();
        std::thread::spawn(move || {
            for line in std::io::stdin().lock().lines() {
                if tx.send(line.ok()).is_err() {
                    return;
                }
            }
            let _ = tx.send(None);
        });

        let mut input_open = true;
        loop {
            patch::steer(&out, &mut followers);
            let now = show_time(out.frame(), out.rate, lookahead);
            for event in runner.advance(now).map_err(|e| e.to_string())? {
                if let Some(line) = describe(&shown, &event) {
                    println!("{line}");
                }
            }
            for note in runner.take_notes() {
                println!("  note: {note}");
            }
            match rx.try_recv() {
                Ok(Some(line)) => {
                    let words: Vec<&str> = line.split_whitespace().collect();
                    let engine = &mut runner.engine;
                    let done = match words.as_slice() {
                        [] | ["go"] => engine.go(&first_list),
                        ["go", list] => engine.go(list),
                        ["start", id] => engine.start(id),
                        ["stop"] => {
                            engine.stop_all();
                            Ok(())
                        }
                        ["stop", id] => engine.stop(id),
                        ["pause", id] => engine.pause(id),
                        ["resume", id] => engine.resume(id),
                        ["standby", id] => engine.set_playhead(&first_list, Some(id)),
                        ["status"] => {
                            print_status(&shown, &runner, &out, &followers);
                            Ok(())
                        }
                        ["q"] | ["quit"] => return Ok(()),
                        ["help"] => {
                            println!("{HELP}");
                            Ok(())
                        }
                        _ => {
                            println!("? type 'help'");
                            Ok(())
                        }
                    };
                    if let Err(e) = done {
                        println!("  {e}");
                    }
                    for event in runner.sync() {
                        if let Some(line) = describe(&shown, &event) {
                            println!("{line}");
                        }
                    }
                }
                Ok(None) | Err(mpsc::TryRecvError::Disconnected) => input_open = false,
                Err(mpsc::TryRecvError::Empty) => {}
            }
            // With input closed (a script piped in), finish what's playing, then stop.
            if !input_open && !runner.busy() {
                std::thread::sleep(Duration::from_millis(200));
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    })();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => fail(e),
    }
}
