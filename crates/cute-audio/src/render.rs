//! Rendering a show to samples without a sound device: for tests, and to hear a show anywhere.

use crate::mixer::mixer;
use crate::player::{AudioOutput, LOOKAHEAD, LoadedMedia, Routing, engine_for, show_time};
use cute_engine::show::Show;
use cute_engine::{EngineError, Event, Runner};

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

pub struct Rendered {
    pub rate: u32,
    pub channels: usize,
    pub samples: Vec<f32>,
    pub events: Vec<Event>,
    pub warnings: Vec<String>,
}

const BLOCK: usize = 256;

/// Play `script` against the show for `length` seconds (or until everything ends, if None).
pub fn render(
    show: Show,
    media: LoadedMedia,
    script: &[(f64, Action)],
    rate: u32,
    channels: usize,
    length: Option<f64>,
) -> Result<Rendered, EngineError> {
    let (routing, mut warnings) = Routing::for_show(&show, channels);
    warnings.extend(media.warnings.iter().cloned());
    let engine = engine_for(show, &media)?;
    let (mut mixer, commands, garbage) = mixer(rate, channels);
    let mut runner = Runner::new(engine).with(Box::new(AudioOutput::new(
        media.clips,
        routing,
        rate,
        commands,
        garbage,
    )));
    warnings.extend(runner.unplayed());
    let lookahead = LOOKAHEAD;
    let mut script: Vec<(f64, Action)> = script.to_vec();
    script.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut script = script.into_iter().peekable();

    let mut samples = Vec::new();
    let mut block = vec![0.0f32; BLOCK * channels];
    let limit = length.unwrap_or(24.0 * 3600.0);
    loop {
        let heard = mixer.frame as f64 / f64::from(rate);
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
        runner.advance(show_time(mixer.frame, rate, lookahead))?;
        if length.is_none()
            && script.peek().is_none()
            && !runner.busy()
            && mixer.playing() == 0
            && heard > 0.0
        {
            break;
        }
        // Never render past what the engine has decided: at most the lookahead.
        let ahead = (lookahead * f64::from(rate)).floor().max(1.0) as usize;
        let frames = BLOCK
            .min(ahead)
            .min(((limit - heard) * f64::from(rate)).ceil().max(1.0) as usize);
        let out = &mut block[..frames * channels];
        mixer.render(out);
        samples.extend_from_slice(out);
    }
    Ok(Rendered {
        rate,
        channels,
        samples,
        warnings: {
            warnings.extend(runner.take_notes());
            warnings
        },
        events: runner.engine.events,
    })
}
