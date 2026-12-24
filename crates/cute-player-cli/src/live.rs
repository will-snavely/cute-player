//! `run`, `render` and `devices`: playing shows out loud.

use cute_audio::mixer::mixer;
use cute_audio::output;
use cute_audio::render::{Action, render as render_show};
use cute_audio::{
    AudioOutput, LoadedMedia, MediaFiles, Routing, engine_for, load_media, show_time, write_wav,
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
fn options(args: &[&str]) -> Result<HashMap<String, Vec<String>>, String> {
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

/// Load a show and decode its sounds, saying how long it took.
fn load(path: &Path, args: &[&str]) -> Result<(Show, LoadedMedia), String> {
    let show = cute_engine::load_file(path).map_err(|e| e.to_string())?;
    let started = Instant::now();
    let files = media_files(&show, path, args)?;
    let media = load_media(&show, &files).map_err(|errors| errors.join("\n       "))?;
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

pub fn render(path: &Path, out: &Path, args: &[&str]) -> ExitCode {
    let result = (|| -> Result<(), String> {
        let opts = options(args)?;
        let (show, media) = load(path, args)?;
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
        let channels = number(&opts, "channels")?.unwrap_or(2.0) as usize;
        let length = number(&opts, "length")?;
        let shown = show.clone();
        let rendered =
            render_show(show, media, &script, rate, channels, length).map_err(|e| e.to_string())?;
        for w in &rendered.warnings {
            println!("  warning: {w}");
        }
        for event in &rendered.events {
            if let Some(line) = describe(&shown, event) {
                println!("{line}");
            }
        }
        write_wav(out, rate, channels as u16, &rendered.samples)?;
        let seconds = rendered.samples.len() as f64 / channels as f64 / f64::from(rate);
        println!("Wrote {seconds:.2} s to {}.", out.display());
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
  q                   quit";

pub fn run(path: &Path, args: &[&str]) -> ExitCode {
    let result = (|| -> Result<(), String> {
        let opts = options(args)?;
        let (show, media) = load(path, args)?;
        let first_list = show
            .cue_lists
            .first()
            .map(|l| l.id.clone())
            .ok_or("the show has no cue lists")?;
        let (device, rate, channels) = output::open_device(
            opts.get("device")
                .and_then(|v| v.last())
                .map(String::as_str),
        )
        .map_err(|e| format!("{e} (see `cute-player devices`)"))?;
        let (routing, warnings) = Routing::for_show(&show, channels);
        for w in &warnings {
            println!("  warning: {w}");
        }
        let shown = show.clone();
        let engine = engine_for(show, &media).map_err(|e| e.to_string())?;
        let (mix, commands, garbage) = mixer(rate, channels);
        let mut runner = Runner::new(engine).with(Box::new(AudioOutput::new(
            media.clips,
            routing,
            rate,
            commands,
            garbage,
        )));
        for line in runner.unplayed() {
            println!("  note: {line}");
        }
        let lookahead = number(&opts, "lookahead")?.unwrap_or(0.05);
        let out = output::start(device, mix)?;
        println!(
            "Playing on {} ({} ch, {} Hz). Type 'help' for commands.",
            out.name, out.channels, out.rate
        );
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
