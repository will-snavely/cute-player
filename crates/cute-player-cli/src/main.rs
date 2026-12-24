//! cute-player: command-line player for cute shows.
//!
//!     cute-player check show.yaml        load a show and report what it needs
//!     cute-player run show.yaml          play it live: Enter = GO
//!     cute-player render show.yaml out.wav --do "0 go main" ...  (as patched)
//!     cute-player devices                list sound outputs
//!     cute-player conformance <folder>   run cute's conformance cases

mod live;
mod patching;

use cute_engine::conformance::{case_files, check_file};
use cute_engine::show::{CueKind, Trigger};
use std::path::Path;
use std::process::ExitCode;

const USAGE: &str = "usage:
  cute-player check <show.yaml> [PATCH] [--save-patch FILE]
                                       load a show and report what it needs,
                                       and where its sound will play
  cute-player run <show.yaml> [PATCH] [--lookahead SECONDS]
                                       play it live (Enter = GO; type 'help')
  cute-player render <show.yaml> <out.wav> [PATCH] [--do \"TIME ACTION [ID]\"]...
                    [--rate HZ] [--channels N] [--length SECONDS]
                                       play it into WAV files, one for each
                                       interface the patch plays on (out.wav
                                       for the main one, out-NAME.wav for
                                       others; interfaces needn't be connected).
                                       ACTION is go, start, stop, pause, resume
                                       or stop_all (default: one GO at 0 on the
                                       first list). --channels: the main
                                       interface's (default: its own, or 2)
  cute-player devices                  list sound outputs
  cute-player conformance <folder>     run cute's conformance cases

  check, run and render take --media FOLDER: the folder holding the show's
  media (it stands for the show's media_dir; files not found there are looked
  for beside the show).

  PATCH: where the show's audio devices play (several interfaces play in
  time, following the main one):";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["check", path, options @ ..] => check(Path::new(path), options),
        ["run", path, options @ ..] => live::run(Path::new(path), options),
        ["render", path, out, options @ ..] => {
            live::render(Path::new(path), Path::new(out), options)
        }
        ["devices"] => live::devices(),
        ["conformance", dir] => conformance(Path::new(dir)),
        ["--version"] => {
            println!("cute-player {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("{USAGE}\n{}", patching::HELP);
            ExitCode::from(2)
        }
    }
}

fn check(path: &Path, options: &[&str]) -> ExitCode {
    let show = match cute_engine::load_file(path) {
        Ok(show) => show,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::FAILURE;
        }
    };
    let cues = show.walk();
    let title = if show.title.is_empty() {
        "(untitled)"
    } else {
        &show.title
    };
    println!(
        "{title}: {} cue list(s), {} cue(s)",
        show.cue_lists.len(),
        cues.len()
    );

    let files = match live::media_files(&show, path, options) {
        Ok(files) => files,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(2);
        }
    };
    let mut missing = 0;
    for cue in &cues {
        if let Some(media) = cue.media() {
            let file = show.media_path(media);
            match files.resolve(&file) {
                Ok(found) if files.folder.is_some() => {
                    println!("  ok      {}: {file} ({})", cue.label(), found.display())
                }
                Ok(_) => println!("  ok      {}: {file}", cue.label()),
                Err(_) => {
                    missing += 1;
                    println!("  MISSING {}: {file}", cue.label());
                }
            }
        }
    }

    // Where the sound goes on this computer (§8: every device the show routes to).
    let patched = live::options(options).and_then(|opts| {
        let connected = cute_audio::output::devices().unwrap_or_default();
        let chosen = patching::from_options(&show, path, &opts, &connected, false)?;
        let mut lines = patching::describe(&show, &chosen, &connected);
        if let Some(file) = opts.get("save-patch").and_then(|v| v.last()) {
            patching::save(&show, &chosen, Path::new(file))?;
            lines.push(format!("Saved the patch to {file}."));
        }
        Ok(lines)
    });
    match patched {
        Ok(lines) => {
            for line in lines {
                println!("{line}");
            }
        }
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(2);
        }
    }

    let mut unsupported = Vec::new();
    for cue in &cues {
        match &cue.kind {
            CueKind::Video { .. } | CueKind::Image { .. } => unsupported.push(format!(
                "{}: pictures here (the desktop app shows them; a video's sound plays)",
                cue.label()
            )),
            CueKind::Fade(f) if f.fades_picture() => unsupported.push(format!(
                "{}: picture fades here (the desktop app runs them)",
                cue.label()
            )),
            CueKind::Light { .. } => unsupported.push(format!("{}: lighting", cue.label())),
            _ => {}
        }
        for trigger in &cue.triggers {
            if let Trigger::Other(kind) = trigger {
                unsupported.push(format!("{}: {kind} triggers", cue.label()));
            }
        }
        if cue
            .playback()
            .is_some_and(|p| p.rate != 1.0 && p.preserve_pitch)
        {
            unsupported.push(format!(
                "{}: keeping pitch while changing rate",
                cue.label()
            ));
        }
    }
    if !unsupported.is_empty() {
        println!("Not played yet by this version (timing still runs):");
        for line in &unsupported {
            println!("  {line}");
        }
    }
    if missing > 0 {
        println!(
            "{missing} media file(s) missing: run `cute media fetch` next to the show, \
             or point at the media with --media FOLDER."
        );
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

fn conformance(dir: &Path) -> ExitCode {
    let files = match case_files(dir) {
        Ok(files) if !files.is_empty() => files,
        Ok(_) => {
            eprintln!("error: no cases in {}", dir.display());
            return ExitCode::FAILURE;
        }
        Err(e) => {
            eprintln!("error: {}: {e}", dir.display());
            return ExitCode::FAILURE;
        }
    };
    let mut failed = 0;
    for file in &files {
        let name = file.file_stem().and_then(|s| s.to_str()).unwrap_or("?");
        match check_file(file) {
            Ok(()) => println!("pass  {name}"),
            Err(e) => {
                failed += 1;
                println!("FAIL  {name}\n{e}\n");
            }
        }
    }
    println!("{} of {} cases passed", files.len() - failed, files.len());
    if failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
