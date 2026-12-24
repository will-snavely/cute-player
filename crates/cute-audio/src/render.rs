//! Rendering a show to samples without a sound device: for tests, and to hear a show anywhere.

use crate::mixer::mixer;
use crate::patch::routings;
use crate::player::{AudioOutput, LOOKAHEAD, LoadedMedia, SlotRoute, engine_for, show_time};
use cute_engine::show::Show;
use cute_engine::{EngineError, Event, Runner};
use std::collections::HashMap;

/// What the operator does, and when (show seconds).
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Go(String),
    Start(String),
    Stop(String),
    Pause(String),
    Resume(String),
    StopAll,
}

/// The main interface's sound (`rate`, `channels`, `samples`), and the
/// others' in `others`.
pub struct Rendered {
    pub rate: u32,
    pub channels: usize,
    pub samples: Vec<f32>,
    /// Interfaces beyond the main one, in the order they were given.
    pub others: Vec<RenderedInterface>,
    pub events: Vec<Event>,
    pub warnings: Vec<String>,
}

/// One interface's sound.
pub struct RenderedInterface {
    pub name: String,
    pub channels: usize,
    pub samples: Vec<f32>,
}

/// An interface to render: its name (for warnings) and channel count.
#[derive(Debug, Clone, PartialEq)]
pub struct Interface {
    pub name: String,
    pub channels: usize,
}

const BLOCK: usize = 256;

/// Play `script` against the show for `length` seconds (or until everything
/// ends, if None), on one interface of `channels` routed as the show's first
/// audio device is.
pub fn render(
    show: Show,
    media: LoadedMedia,
    script: &[(f64, Action)],
    rate: u32,
    channels: usize,
    length: Option<f64>,
) -> Result<Rendered, EngineError> {
    let main = Interface {
        name: String::new(),
        channels,
    };
    render_patched(show, media, script, rate, &[main], &HashMap::new(), length)
}

/// [`render`], on several interfaces (the main one first) patched by
/// `routes` (see [`crate::patch::plan`]): each slot plays on its route's
/// interface. Every interface runs at `rate`, in step.
pub fn render_patched(
    show: Show,
    media: LoadedMedia,
    script: &[(f64, Action)],
    rate: u32,
    interfaces: &[Interface],
    routes: &HashMap<String, SlotRoute>,
    length: Option<f64>,
) -> Result<Rendered, EngineError> {
    let channels: Vec<usize> = interfaces.iter().map(|i| i.channels).collect();
    let names: Vec<&str> = interfaces.iter().map(|i| i.name.as_str()).collect();
    let (routing, mut warnings) = routings(&show, routes, &channels, &names);
    warnings.extend(media.warnings.iter().cloned());
    let engine = engine_for(show, &media)?;
    let mut mixers = Vec::new();
    let mut audio: Option<AudioOutput> = None;
    for (interface, r) in interfaces.iter().zip(routing) {
        let (m, commands, garbage) = mixer(rate, interface.channels);
        mixers.push(m);
        audio = Some(match audio {
            None => AudioOutput::new(media.clips.clone(), r, rate, commands, garbage),
            Some(a) => a.with_mixer(r, rate, commands, garbage),
        });
    }
    let audio = audio.expect("at least one interface to render");
    let mut runner = Runner::new(engine).with(Box::new(audio));
    warnings.extend(runner.unplayed());
    let lookahead = LOOKAHEAD;
    let mut script: Vec<(f64, Action)> = script.to_vec();
    script.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut script = script.into_iter().peekable();

    let mut samples: Vec<Vec<f32>> = vec![Vec::new(); interfaces.len()];
    let most = interfaces.iter().map(|i| i.channels).max().unwrap_or(1);
    let mut block = vec![0.0f32; BLOCK * most];
    let limit = length.unwrap_or(24.0 * 3600.0);
    loop {
        let frame = mixers[0].frame;
        let heard = frame as f64 / f64::from(rate);
        if heard >= limit {
            break;
        }
        // Actions due by the time the engine reaches (heard + lookahead).
        let horizon = heard + lookahead;
        while let Some((t, _)) = script.peek() {
            if *t > horizon {
                break;
            }
            let (t, action) = script.next().expect("peeked");
            runner.advance(t)?;
            let engine = &mut runner.engine;
            match &action {
                Action::Go(list) => engine.go(list)?,
                Action::Start(id) => engine.start(id)?,
                Action::Stop(id) => engine.stop(id)?,
                Action::Pause(id) => engine.pause(id)?,
                Action::Resume(id) => engine.resume(id)?,
                Action::StopAll => engine.stop_all(),
            }
            runner.sync();
        }
        runner.advance(show_time(frame, rate, lookahead))?;
        if length.is_none()
            && script.peek().is_none()
            && !runner.busy()
            && mixers.iter().all(|m| m.playing() == 0)
            && heard > 0.0
        {
            break;
        }
        // Never render past what the engine has decided: at most the lookahead.
        let ahead = (lookahead * f64::from(rate)).floor().max(1.0) as usize;
        let frames = BLOCK
            .min(ahead)
            .min(((limit - heard) * f64::from(rate)).ceil().max(1.0) as usize);
        for ((m, interface), out) in mixers.iter_mut().zip(interfaces).zip(&mut samples) {
            let part = &mut block[..frames * interface.channels];
            m.render(part);
            out.extend_from_slice(part);
        }
    }
    warnings.extend(runner.take_notes());
    let mut samples = samples.into_iter();
    let main = samples.next().unwrap_or_default();
    let others = interfaces[1..]
        .iter()
        .zip(samples)
        .map(|(i, samples)| RenderedInterface {
            name: i.name.clone(),
            channels: i.channels,
            samples,
        })
        .collect();
    Ok(Rendered {
        rate,
        channels: interfaces[0].channels,
        samples: main,
        others,
        warnings,
        events: runner.engine.events,
    })
}
