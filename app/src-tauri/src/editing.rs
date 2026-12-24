//! Editing cues from the window: edits as it sends them, and a cue's fields
//! as the inspector shows them (from the document as edited).

use cute_audio::LoadedMedia;
use cute_engine::edit::{self, Document, Edit, SendEdit};
use cute_engine::show::{self, ContinueMode, CueKind};
use serde::{Deserialize, Serialize, Serializer};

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
    /// Set (or, with none, remove) one of a cue's sends.
    Send {
        cue: String,
        output: String,
        send: Option<SendRequest>,
    },
    /// Set all of a cue's sends, in order (none: the show's first output).
    Sends { cue: String, sends: Vec<NamedSend> },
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
            EditRequest::Send { cue, output, send } => Edit::Send {
                cue,
                output,
                send: send.map(SendEdit::from),
            },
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
    /// For cues with sound (audio, video).
    pub sound: Option<SoundDetail>,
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
    let sound = cue.playback().map(|p| {
        let file_channels = media
            .clips
            .get(&cue.id)
            .map(|c| c.channels)
            .or(p.file_channels);
        SoundDetail {
            level: Db(p.level),
            file_channels,
            sends: p
                .outputs
                .iter()
                .map(|(output, send)| SendDetail {
                    output: output.clone(),
                    level: Db(send.level.unwrap_or(0.0)),
                    matrix: send.matrix.as_ref().map(matrix_view),
                })
                .collect(),
            outputs: show
                .audio
                .outputs
                .iter()
                .map(|o| OutputDetail {
                    id: o.id.clone(),
                    name: o.name.clone(),
                    channels: o.channels.clone(),
                    default_matrix: file_channels
                        .map(|n| matrix_view(&show::default_matrix(n, &o.channels))),
                })
                .collect(),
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
        sound,
    })
}
