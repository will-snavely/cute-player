//! Editing cues from the window: edits as it sends them, and a cue's fields
//! as the inspector shows them (from the document as edited).

use cute_audio::LoadedMedia;
use cute_engine::edit::{self, Document, Edit, Part, SendEdit};
use cute_engine::show::{self, ContinueMode, CueKind};
use serde::{Deserialize, Serialize, Serializer};

/// One cue's value in a `FieldEach` edit (none removes the field).
#[derive(Deserialize)]
pub struct CueValue {
    cue: String,
    value: Option<serde_json::Value>,
}

/// An edit as the window sends it.
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EditRequest {
    /// Set (or, with no value, remove) a field of a cue.
    Field {
        cue: String,
        path: Vec<String>,
        value: Option<serde_json::Value>,
    },
    /// The same, on several cues at once (one undo).
    FieldAll {
        cues: Vec<String>,
        path: Vec<String>,
        value: Option<serde_json::Value>,
    },
    /// Set the same field of several cues, each to its own value (one undo).
    FieldEach {
        path: Vec<String>,
        values: Vec<CueValue>,
    },
    /// Set (or, with none, remove) one of a cue's sends.
    Send {
        cue: String,
        output: String,
        send: Option<SendRequest>,
    },
    /// Set all of a cue's sends, in order (none: the show's first output).
    Sends { cue: String, sends: Vec<NamedSend> },
    /// Set (or, with none, remove) a cue's keyboard shortcut.
    Hotkey { cue: String, key: Option<String> },
}

#[derive(Deserialize)]
pub struct SendRequest {
    level: Level,
    matrix: Option<MatrixRequest>,
}

#[derive(Deserialize)]
pub struct NamedSend {
    output: String,
    #[serde(flatten)]
    send: SendRequest,
}

/// Output channel -> [(file channel from 1, level)].
type MatrixRequest = Vec<(String, Vec<(u32, Level)>)>;

/// dB, or "-inf" for silence (JSON has no infinity).
#[derive(Deserialize, Clone, Copy)]
#[serde(untagged)]
enum Level {
    Db(f64),
    Text(SilentText),
}

#[derive(Deserialize, Clone, Copy)]
enum SilentText {
    #[serde(rename = "-inf")]
    Silent,
}

impl Level {
    fn db(self) -> f64 {
        match self {
            Level::Db(db) => db,
            Level::Text(SilentText::Silent) => f64::NEG_INFINITY,
        }
    }
}

impl From<SendRequest> for SendEdit {
    fn from(s: SendRequest) -> SendEdit {
        SendEdit {
            level: s.level.db(),
            matrix: s.matrix.map(|m| {
                m.into_iter()
                    .map(|(out, ins)| (out, ins.into_iter().map(|(ch, l)| (ch, l.db())).collect()))
                    .collect()
            }),
        }
    }
}

impl From<EditRequest> for Edit {
    fn from(request: EditRequest) -> Edit {
        match request {
            EditRequest::Field { cue, path, value } => Edit::Field {
                cue,
                path,
                value: value.as_ref().map(edit::from_json),
            },
            EditRequest::FieldAll { cues, path, value } => Edit::FieldAll {
                cues,
                path,
                value: value.as_ref().map(edit::from_json),
            },
            EditRequest::FieldEach { path, values } => Edit::FieldEach {
                path,
                values: values
                    .into_iter()
                    .map(|v| (v.cue, v.value.as_ref().map(edit::from_json)))
                    .collect(),
            },
            EditRequest::Send { cue, output, send } => Edit::Send {
                cue,
                output,
                send: send.map(SendEdit::from),
            },
            EditRequest::Hotkey { cue, key } => Edit::Hotkey { cue, key },
            EditRequest::Sends { cue, sends } => Edit::Sends {
                cue,
                sends: sends
                    .into_iter()
                    .map(|s| (s.output, s.send.into()))
                    .collect(),
            },
        }
    }
}

/// A change to the show's setup, as the window sends it.
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SetupRequest {
    /// Set (or, with no value, remove) the show's `title` or `media_dir`.
    Setting {
        name: String,
        value: Option<serde_json::Value>,
    },
    /// Add an output or device (its mapping, id included), last.
    Add {
        part: PartName,
        item: serde_json::Value,
    },
    /// Set (or remove) a field of one; `["id"]` renames it.
    Field {
        part: PartName,
        id: String,
        path: Vec<String>,
        value: Option<serde_json::Value>,
    },
    Delete {
        part: PartName,
        id: String,
    },
    Move {
        part: PartName,
        id: String,
        up: bool,
    },
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum PartName {
    Output,
    Device,
    Stage,
    Display,
}

impl From<PartName> for Part {
    fn from(p: PartName) -> Part {
        match p {
            PartName::Output => Part::Output,
            PartName::Device => Part::Device,
            PartName::Stage => Part::Stage,
            PartName::Display => Part::Display,
        }
    }
}

impl From<SetupRequest> for Edit {
    fn from(request: SetupRequest) -> Edit {
        let json = |v: Option<serde_json::Value>| v.as_ref().map(edit::from_json);
        match request {
            SetupRequest::Setting { name, value } => Edit::Setting {
                name,
                value: json(value),
            },
            SetupRequest::Add { part, item } => Edit::AddPart {
                part: part.into(),
                item: edit::from_json(&item),
            },
            SetupRequest::Field {
                part,
                id,
                path,
                value,
            } => Edit::PartField {
                part: part.into(),
                id,
                path,
                value: json(value),
            },
            SetupRequest::Delete { part, id } => Edit::DeletePart {
                part: part.into(),
                id,
            },
            SetupRequest::Move { part, id, up } => Edit::MovePart {
                part: part.into(),
                id,
                up,
            },
        }
    }
}

/// The show's setup, as the Show Setup window shows and edits it.
#[derive(Serialize)]
pub struct SetupDetail {
    pub title: String,
    /// As written; None: the default (beside the show).
    pub media_dir: Option<String>,
    pub outputs: Vec<OutputSetup>,
    pub devices: Vec<DeviceSetup>,
    pub stages: Vec<StageSetup>,
    pub displays: Vec<DisplaySetup>,
}

#[derive(Serialize)]
pub struct StageSetup {
    pub id: String,
    pub name: String,
    pub width: u32,
    pub height: u32,
    /// The cues on it by name, and the displays that show it.
    pub users: Vec<String>,
}

#[derive(Serialize)]
pub struct DisplaySetup {
    pub id: String,
    /// The monitor it was made for.
    pub name: String,
    pub stage: String,
    /// [x, y, width, height]; None: the whole stage.
    pub region: Option<[u32; 4]>,
}

#[derive(Serialize)]
pub struct OutputSetup {
    pub id: String,
    pub name: String,
    pub channels: Vec<String>,
    /// Its channels are written as names (else as a count: 1, 2, ...).
    pub named: bool,
    /// The cues that send to it.
    pub senders: Vec<String>,
}

#[derive(Serialize)]
pub struct DeviceSetup {
    pub id: String,
    pub name: String,
    /// Output (`mains`) or output channel (`mains.L`) -> device channels, from 1.
    pub routes: Vec<(String, Vec<u32>)>,
}

pub fn setup_detail(doc: &Document) -> SetupDetail {
    let show = doc.show();
    let value = doc.value();
    let at = |keys: &[&str]| -> Option<&serde_yaml_ng::Value> {
        keys.iter().try_fold(value, |v, k| v.get(*k))
    };
    SetupDetail {
        title: show.title.clone(),
        media_dir: at(&["media_dir"])
            .and_then(|v| v.as_str())
            .map(String::from),
        outputs: show
            .audio
            .outputs
            .iter()
            .enumerate()
            .map(|(i, o)| OutputSetup {
                id: o.id.clone(),
                name: o.name.clone(),
                channels: o.channels.clone(),
                named: at(&["audio", "outputs"])
                    .and_then(|l| l.get(i))
                    .and_then(|v| v.get("channels"))
                    .is_some_and(|c| c.is_sequence()),
                senders: cute_engine::setup::senders(show, &o.id),
            })
            .collect(),
        devices: show
            .audio
            .devices
            .iter()
            .map(|d| DeviceSetup {
                id: d.id.clone(),
                name: d.name.clone(),
                routes: d.routes.clone(),
            })
            .collect(),
        stages: show
            .video
            .stages
            .iter()
            .map(|s| StageSetup {
                id: s.id.clone(),
                name: s.name.clone(),
                width: s.width,
                height: s.height,
                users: cute_engine::setup::stage_users(show, &s.id),
            })
            .collect(),
        displays: show
            .video
            .displays
            .iter()
            .map(|d| DisplaySetup {
                id: d.id.clone(),
                name: d.name.clone(),
                stage: d.stage.clone(),
                region: d.region.map(|r| [r.x, r.y, r.width, r.height]),
            })
            .collect(),
    }
}

/// dB as JSON can carry it: a number, or "-inf" for silence.
#[derive(Clone, Copy)]
pub struct Db(pub f64);

impl Serialize for Db {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        if self.0.is_finite() {
            s.serialize_f64(self.0)
        } else if self.0 < 0.0 {
            s.serialize_str("-inf")
        } else {
            s.serialize_str("inf")
        }
    }
}

type MatrixView = Vec<(String, Vec<(u32, Db)>)>;

fn matrix_view(m: &show::Matrix) -> MatrixView {
    m.iter()
        .map(|(out, ins)| {
            (
                out.clone(),
                ins.iter().map(|&(ch, db)| (ch, Db(db))).collect(),
            )
        })
        .collect()
}

/// A cue's fields, as the inspector shows and edits them.
#[derive(Serialize)]
pub struct CueDetail {
    pub id: String,
    pub kind: &'static str,
    pub number: String,
    pub name: String,
    /// The cue's notes (the player doesn't read them; they're kept).
    pub notes: String,
    pub armed: bool,
    pub pre_wait: f64,
    pub post_wait: f64,
    #[serde(rename = "continue")]
    pub continue_mode: &'static str,
    /// The cue it acts on (fades, starts, stops, pauses).
    pub target: Option<String>,
    /// Its keyboard shortcuts (hotkey triggers), normalized; the inspector edits the first.
    pub hotkeys: Vec<String>,
    /// For cues with sound (audio, video).
    pub sound: Option<SoundDetail>,
    pub fade: Option<FadeDetail>,
    /// A script cue's code, shown read-only (scripts are edited in cute's editor).
    pub code: Option<String>,
    /// A wait cue's duration.
    pub wait: Option<f64>,
    /// A group's mode ("timeline", "start_first", ...).
    pub group_mode: Option<&'static str>,
    /// Cues with a media file (audio, video, image).
    pub media: Option<MediaDetail>,
    /// How audio and video cues play their file.
    pub playback: Option<PlaybackDetail>,
    /// How video and image cues look.
    pub picture: Option<PictureDetail>,
}

#[derive(Serialize)]
pub struct MediaDetail {
    /// The file as written (None: from a source, such as a Drive file).
    pub file: Option<String>,
    /// Seconds it comes up from nothing, and goes down to nothing at the end.
    pub fade_in: f64,
    pub fade_out: f64,
}

#[derive(Serialize)]
pub struct PlaybackDetail {
    /// Seconds into the file it starts at, and ends at (None: the file's end).
    pub start: f64,
    pub end: Option<f64>,
    pub play_count: u32,
    #[serde(rename = "loop")]
    pub looped: bool,
    pub rate: f64,
    pub preserve_pitch: bool,
    /// The file's length in seconds, when it's loaded.
    pub length: Option<f64>,
}

#[derive(Serialize)]
pub struct PictureDetail {
    /// The stage it plays on (None: the first).
    pub stage: Option<String>,
    /// The show's stages, to choose from.
    pub stages: Vec<StageDetail>,
    /// Stacking order 0-1000 (None: the player's choice).
    pub layer: Option<u32>,
    pub opacity: f64,
    /// "fit", "fill", "stretch" or "none".
    pub fit: &'static str,
    pub position: (f64, f64),
    pub scale: (f64, f64),
    pub rotation: f64,
    /// A video's: keep its last frame up when it ends.
    pub hold_last_frame: bool,
    /// An image's: how long it shows (None: until stopped).
    pub duration: Option<f64>,
}

#[derive(Serialize)]
pub struct StageDetail {
    pub id: String,
    pub name: String,
}

/// A fade cue's fields: how it moves, and what it moves its target to
/// (None: that isn't faded).
#[derive(Serialize)]
pub struct FadeDetail {
    pub duration: f64,
    /// "s_curve" or "linear".
    pub curve: &'static str,
    /// To these values (false), or by them (true: levels added, scale multiplied).
    pub relative: bool,
    pub level: Option<Db>,
    pub rate: Option<f64>,
    pub opacity: Option<f64>,
    pub position: Option<(f64, f64)>,
    pub scale: Option<(f64, f64)>,
    pub rotation: Option<f64>,
    pub stop_target_when_done: bool,
    /// The sends it fades, in order.
    pub sends: Vec<SendDetail>,
    /// Every output of the show (default matrices for the target's file).
    pub outputs: Vec<OutputDetail>,
    /// The target's file channels, when it's a sound cue and they're known.
    pub file_channels: Option<u32>,
    /// What the target has: sound (audio, video, a group), pictures (video,
    /// image, a group).
    pub target_sound: bool,
    pub target_picture: bool,
}

#[derive(Serialize)]
pub struct SoundDetail {
    pub level: Db,
    /// The file's channels, when known (decoded, or the show says).
    pub file_channels: Option<u32>,
    /// The sends as written, in order. Empty: the show's first output, at
    /// 0 dB, with the default matrix.
    pub sends: Vec<SendDetail>,
    /// Every output of the show.
    pub outputs: Vec<OutputDetail>,
}

#[derive(Serialize)]
pub struct SendDetail {
    pub output: String,
    pub level: Db,
    /// None: the default matrix.
    pub matrix: Option<MatrixView>,
}

#[derive(Serialize)]
pub struct OutputDetail {
    pub id: String,
    pub name: String,
    pub channels: Vec<String>,
    /// What a send with no matrix does with this file (when its channels
    /// are known): a custom matrix starts from it.
    pub default_matrix: Option<MatrixView>,
}

fn text_of(value: Option<&serde_yaml_ng::Value>) -> String {
    match value {
        Some(serde_yaml_ng::Value::String(s)) => s.clone(),
        Some(serde_yaml_ng::Value::Null) | None => String::new(),
        Some(other) => serde_yaml_ng::to_string(other)
            .unwrap_or_default()
            .trim_end()
            .to_string(),
    }
}

pub fn detail(doc: &Document, media: &LoadedMedia, id: &str) -> Result<CueDetail, String> {
    let show = doc.show();
    let cue = show.find(id).ok_or_else(|| format!("no cue {id:?}"))?;
    let target = match &cue.kind {
        CueKind::Fade(f) => Some(f.target.clone()),
        CueKind::Start { target } | CueKind::Stop { target } | CueKind::Pause { target } => {
            Some(target.clone())
        }
        _ => None,
    };
    let channels_of = |c: &show::Cue| {
        let p = c.playback()?;
        media
            .clips
            .get(&c.id)
            .map(|clip| clip.channels)
            .or(p.file_channels)
    };
    let outputs_for = |file_channels: Option<u32>| -> Vec<OutputDetail> {
        show.audio
            .outputs
            .iter()
            .map(|o| OutputDetail {
                id: o.id.clone(),
                name: o.name.clone(),
                channels: o.channels.clone(),
                default_matrix: file_channels
                    .map(|n| matrix_view(&show::default_matrix(n, &o.channels))),
            })
            .collect()
    };
    let sends_view = |sends: &[(String, show::Send)]| -> Vec<SendDetail> {
        sends
            .iter()
            .map(|(output, send)| SendDetail {
                output: output.clone(),
                level: Db(send.level.unwrap_or(0.0)),
                matrix: send.matrix.as_ref().map(matrix_view),
            })
            .collect()
    };
    let fade = match &cue.kind {
        CueKind::Fade(f) => {
            let target = show.find(&f.target);
            let file_channels = target.and_then(channels_of);
            let is_group = matches!(target.map(|t| &t.kind), Some(CueKind::Group { .. }));
            let has =
                |want: fn(&CueKind) -> bool| target.is_some_and(|t| is_group || want(&t.kind));
            Some(FadeDetail {
                duration: f.duration,
                curve: match f.curve {
                    show::FadeCurve::SCurve => "s_curve",
                    show::FadeCurve::Linear => "linear",
                },
                relative: f.relative,
                level: f.level.map(Db),
                rate: f.rate,
                opacity: f.opacity,
                position: f.position,
                scale: f.scale,
                rotation: f.rotation,
                stop_target_when_done: f.stop_target_when_done,
                sends: sends_view(&f.outputs),
                outputs: outputs_for(file_channels),
                file_channels,
                target_sound: has(|k| matches!(k, CueKind::Audio(_) | CueKind::Video { .. })),
                target_picture: has(|k| matches!(k, CueKind::Video { .. } | CueKind::Image { .. })),
            })
        }
        _ => None,
    };
    let sound = cue.playback().map(|p| {
        let file_channels = channels_of(cue);
        SoundDetail {
            level: Db(p.level),
            file_channels,
            sends: sends_view(&p.outputs),
            outputs: outputs_for(file_channels),
        }
    });
    Ok(CueDetail {
        id: cue.id.clone(),
        kind: cue.kind.type_name(),
        number: cue.number.clone(),
        name: cue.name.clone(),
        notes: text_of(doc.cue_field(id, "notes")),
        armed: cue.armed,
        pre_wait: cue.pre_wait,
        post_wait: cue.post_wait,
        continue_mode: match cue.continue_mode {
            ContinueMode::None => "none",
            ContinueMode::AutoContinue => "auto_continue",
            ContinueMode::AutoFollow => "auto_follow",
        },
        target,
        hotkeys: cue
            .triggers
            .iter()
            .filter_map(|t| match t {
                cute_engine::show::Trigger::Hotkey(key) => Some(key.clone()),
                _ => None,
            })
            .collect(),
        sound,
        fade,
        code: match &cue.kind {
            CueKind::Script { code } => Some(code.clone()),
            _ => None,
        },
        wait: match cue.kind {
            CueKind::Wait { duration } => Some(duration),
            _ => None,
        },
        group_mode: match cue.kind {
            CueKind::Group { mode, .. } => Some(match mode {
                show::GroupMode::Timeline => "timeline",
                show::GroupMode::StartFirst => "start_first",
                show::GroupMode::StartFirstAndEnter => "start_first_and_enter",
                show::GroupMode::StartRandom => "start_random",
                show::GroupMode::Playlist => "playlist",
            }),
            _ => None,
        },
        media: media_of(&cue.kind).map(|m| MediaDetail {
            file: m.file.clone(),
            fade_in: m.fade_in,
            fade_out: m.fade_out,
        }),
        playback: cue.playback().map(|p| PlaybackDetail {
            start: p.start,
            end: p.end,
            play_count: p.play_count,
            looped: p.looped,
            rate: p.rate,
            preserve_pitch: p.preserve_pitch,
            length: media
                .lengths
                .get(&cue.id)
                .copied()
                .or_else(|| media.clips.get(&cue.id).map(|c| c.length())),
        }),
        picture: picture_of(&cue.kind).map(|(visual, hold_last_frame, duration)| PictureDetail {
            stage: visual.stage.clone(),
            stages: show
                .video
                .stages
                .iter()
                .map(|s| StageDetail {
                    id: s.id.clone(),
                    name: s.name.clone(),
                })
                .collect(),
            layer: visual.layer,
            opacity: visual.opacity,
            fit: visual.fit.name(),
            position: visual.position,
            scale: visual.scale,
            rotation: visual.rotation,
            hold_last_frame,
            duration,
        }),
    })
}

fn media_of(kind: &CueKind) -> Option<&show::Media> {
    match kind {
        CueKind::Audio(p) | CueKind::Video { playback: p, .. } => Some(&p.media),
        CueKind::Image { media, .. } => Some(media),
        _ => None,
    }
}

/// A picture's look, a video's hold_last_frame, an image's duration.
fn picture_of(kind: &CueKind) -> Option<(&show::Visual, bool, Option<f64>)> {
    match kind {
        CueKind::Video {
            visual,
            hold_last_frame,
            ..
        } => Some((visual, *hold_last_frame, None)),
        CueKind::Image {
            visual, duration, ..
        } => Some((visual, false, *duration)),
        _ => None,
    }
}
