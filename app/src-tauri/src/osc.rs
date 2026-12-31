//! Remote control over OSC (UDP): QLab-style addresses, so controllers set
//! up for QLab (Companion, TouchOSC, show-control desks) mostly work as
//! they are. Show control only: GO, stops, pauses, the standby, starting
//! and stopping cues by number, and questions about them. Nothing here
//! edits the show. Off until turned on; with a passcode, only senders that
//! `/connect` with it are obeyed. Every message is answered with
//! `/reply/<address>` and a JSON string, as QLab answers.

use crate::control::Command;
use cute_engine::Engine;
use cute_engine::show::{Cue, Show};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;
use tauri::{AppHandle, Emitter};

/// The workspace id replies carry (QLab's have one per open workspace).
const WORKSPACE: &str = "cute-player";

// --- OSC 1.0 on the wire

/// A message argument.
#[derive(Debug, Clone, PartialEq)]
pub enum Arg {
    Int(i64),
    Float(f64),
    Str(String),
    Blob(Vec<u8>),
    Bool(bool),
    Nil,
}

impl Arg {
    /// As text, for a passcode or a cue number sent as an argument.
    fn text(&self) -> Option<String> {
        match self {
            Arg::Str(s) => Some(s.clone()),
            Arg::Int(n) => Some(n.to_string()),
            Arg::Float(f) => Some(f.to_string()),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    pub address: String,
    pub args: Vec<Arg>,
}

fn take<'a>(buf: &'a [u8], at: &mut usize, n: usize) -> Result<&'a [u8], String> {
    let end = at
        .checked_add(n)
        .filter(|&e| e <= buf.len())
        .ok_or("cut short")?;
    let bytes = &buf[*at..end];
    *at = end;
    Ok(bytes)
}

/// A string: its bytes, a nul, padded to four bytes.
fn read_str(buf: &[u8], at: &mut usize) -> Result<String, String> {
    let rest = buf.get(*at..).ok_or("cut short")?;
    let len = rest
        .iter()
        .position(|&b| b == 0)
        .ok_or("a string with no end")?;
    let s = std::str::from_utf8(&rest[..len]).map_err(|_| "a string that isn't UTF-8")?;
    *at += (len + 4) & !3;
    Ok(s.to_string())
}

fn read_u32(buf: &[u8], at: &mut usize) -> Result<u32, String> {
    let b = take(buf, at, 4)?;
    Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

fn read_u64(buf: &[u8], at: &mut usize) -> Result<u64, String> {
    let b = take(buf, at, 8)?;
    let mut a = [0u8; 8];
    a.copy_from_slice(b);
    Ok(u64::from_be_bytes(a))
}

/// The messages in a packet: one, or a bundle's (bundles in bundles too).
pub fn decode(packet: &[u8]) -> Result<Vec<Message>, String> {
    decode_at(packet, 0)
}

fn decode_at(packet: &[u8], depth: usize) -> Result<Vec<Message>, String> {
    if depth > 8 {
        return Err("bundles nested too deep".into());
    }
    if packet.starts_with(b"#bundle\0") {
        let mut at = 16; // "#bundle\0" and the time tag (ignored: everything now)
        let mut out = Vec::new();
        while at < packet.len() {
            let size = read_u32(packet, &mut at)? as usize;
            let element = take(packet, &mut at, size)?;
            out.extend(decode_at(element, depth + 1)?);
        }
        return Ok(out);
    }
    let mut at = 0;
    let address = read_str(packet, &mut at)?;
    if !address.starts_with('/') {
        return Err(format!("{address:?} isn't an OSC address"));
    }
    let mut args = Vec::new();
    if at < packet.len() {
        let tags = read_str(packet, &mut at)?;
        let Some(tags) = tags.strip_prefix(',') else {
            return Err("no type tags".into());
        };
        for tag in tags.chars() {
            args.push(match tag {
                'i' => Arg::Int(read_u32(packet, &mut at)? as i32 as i64),
                'h' => Arg::Int(read_u64(packet, &mut at)? as i64),
                'f' => Arg::Float(f32::from_bits(read_u32(packet, &mut at)?) as f64),
                'd' => Arg::Float(f64::from_bits(read_u64(packet, &mut at)?)),
                's' | 'S' => Arg::Str(read_str(packet, &mut at)?),
                'b' => {
                    let len = read_u32(packet, &mut at)? as usize;
                    let blob = take(packet, &mut at, len)?.to_vec();
                    at = (at + 3) & !3;
                    Arg::Blob(blob)
                }
                'T' => Arg::Bool(true),
                'F' => Arg::Bool(false),
                'N' | 'I' => Arg::Nil,
                't' => {
                    read_u64(packet, &mut at)?;
                    Arg::Nil
                }
                'c' | 'r' | 'm' => Arg::Int(read_u32(packet, &mut at)? as i64),
                other => return Err(format!("an argument of type {other:?}")),
            });
        }
    }
    Ok(vec![Message { address, args }])
}

fn write_str(out: &mut Vec<u8>, s: &str) {
    out.extend_from_slice(s.as_bytes());
    out.push(0);
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
}

/// A message as sent: string, int and float arguments.
pub fn encode(message: &Message) -> Vec<u8> {
    let mut out = Vec::new();
    write_str(&mut out, &message.address);
    let mut tags = String::from(",");
    let mut data = Vec::new();
    for arg in &message.args {
        match arg {
            Arg::Str(s) => {
                tags.push('s');
                write_str(&mut data, s);
            }
            Arg::Int(n) => {
                tags.push('i');
                data.extend_from_slice(&(*n as i32).to_be_bytes());
            }
            Arg::Float(f) => {
                tags.push('f');
                data.extend_from_slice(&(*f as f32).to_bits().to_be_bytes());
            }
            Arg::Bool(b) => tags.push(if *b { 'T' } else { 'F' }),
            Arg::Nil | Arg::Blob(_) => tags.push('N'),
        }
    }
    write_str(&mut out, &tags);
    out.extend(data);
    out
}

// --- What a message asks

/// A cue named in an address: by number, by id, or the one standing by.
#[derive(Debug, Clone, PartialEq)]
pub enum CueRef {
    Number(String),
    Id(String),
    Standby,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Start,
    Stop,
    Pause,
    Resume,
    Name,
    Number,
    Id,
    Type,
    IsRunning,
}

/// What the player is asked to do or tell (show control only).
#[derive(Debug, Clone, PartialEq)]
pub enum Call {
    Go,
    /// Stop all (fading out where cues fade), as Esc does; again: at once.
    StopAll,
    /// Stop everything at once.
    HardStop,
    PauseAll,
    ResumeAll,
    /// Move the standby down (or up) the list shown.
    Next,
    Previous,
    /// Stand a cue by.
    Select(CueRef),
    Cue(CueRef, Action),
    RunningCues,
    Workspaces,
}

/// What an address asks, if it's one the player answers. A QLab-style
/// `/workspace/{id}` in front is allowed (and ignored).
pub fn parse(address: &str) -> Option<Call> {
    let mut parts: Vec<&str> = address.trim_end_matches('/').split('/').skip(1).collect();
    if parts.first() == Some(&"workspace") && parts.len() >= 2 {
        parts.drain(..2);
    }
    let cue = |kind: &str, id: &str| -> CueRef {
        if kind == "cue_id" {
            CueRef::Id(id.to_string())
        } else if id == "playhead" || id == "selected" {
            CueRef::Standby
        } else {
            CueRef::Number(id.to_string())
        }
    };
    Some(match parts.as_slice() {
        ["go"] => Call::Go,
        ["stop"] | ["panic"] => Call::StopAll,
        ["hardStop"] => Call::HardStop,
        ["pause"] => Call::PauseAll,
        ["resume"] => Call::ResumeAll,
        ["playhead", "next"] | ["select", "next"] => Call::Next,
        ["playhead", "previous"] | ["select", "previous"] => Call::Previous,
        ["select", n] => Call::Select(cue("cue", n)),
        ["select_id", id] => Call::Select(cue("cue_id", id)),
        ["runningCues"] | ["runningOrPausedCues"] => Call::RunningCues,
        ["workspaces"] => Call::Workspaces,
        [kind @ ("cue" | "cue_id"), id, action] => {
            let action = match *action {
                "start" | "go" => Action::Start,
                "stop" | "hardStop" | "panic" => Action::Stop,
                "pause" => Action::Pause,
                "resume" => Action::Resume,
                "name" | "displayName" => Action::Name,
                "number" => Action::Number,
                "uniqueID" => Action::Id,
                "type" => Action::Type,
                "isRunning" => Action::IsRunning,
                _ => return None,
            };
            Call::Cue(cue(kind, id), action)
        }
        _ => return None,
    })
}

// --- Answering, on the control thread

/// A list's cues in order, groups' cues after their group (as the window lists them).
fn list_cues<'a>(show: &'a Show, list: &str) -> Vec<&'a Cue> {
    fn add<'a>(cues: &'a [Cue], out: &mut Vec<&'a Cue>) {
        for cue in cues {
            out.push(cue);
            add(cue.children(), out);
        }
    }
    let mut out = Vec::new();
    if let Some(l) = show.cue_lists.iter().find(|l| l.id == list) {
        add(&l.cues, &mut out);
    }
    out
}

fn info(cue: &Cue) -> Value {
    json!({ "uniqueID": cue.id, "number": cue.number, "name": cue.name, "type": cue.kind.type_name() })
}

fn standby(engine: &Engine, list: &str) -> Option<String> {
    engine.playhead(list).map(str::to_string)
}

fn resolve(engine: &Engine, list: &str, cue: &CueRef) -> Result<String, String> {
    match cue {
        CueRef::Standby => standby(engine, list).ok_or_else(|| "no cue is standing by".to_string()),
        CueRef::Id(id) => engine
            .show
            .find(id)
            .map(|c| c.id.clone())
            .ok_or_else(|| format!("no cue with id {id:?}")),
        CueRef::Number(n) => engine
            .show
            .walk()
            .into_iter()
            .find(|c| c.number.trim() == n)
            .map(|c| c.id.clone())
            .ok_or_else(|| format!("no cue numbered {n:?}")),
    }
}

/// Do (or answer) a call; `list` is the cue list shown in the window. The
/// data a question asks for, if any.
pub fn answer(engine: &mut Engine, list: &str, call: &Call) -> Result<Option<Value>, String> {
    let err = |e: cute_engine::EngineError| e.to_string();
    match call {
        Call::Go => engine.go(list).map_err(err)?,
        Call::StopAll => engine.stop_all(),
        Call::HardStop => {
            // A second stop all stops at once.
            engine.stop_all();
            engine.stop_all();
        }
        Call::PauseAll | Call::ResumeAll => {
            for id in engine.active() {
                // A cue in a running group may already follow its group: not a problem.
                let _ = if *call == Call::PauseAll {
                    engine.pause(&id)
                } else {
                    engine.resume(&id)
                };
            }
        }
        Call::Next | Call::Previous => {
            let order: Vec<String> = list_cues(&engine.show, list)
                .iter()
                .map(|c| c.id.clone())
                .collect();
            if order.is_empty() {
                return Err("the list has no cues".into());
            }
            let at = standby(engine, list).and_then(|id| order.iter().position(|c| *c == id));
            let next = match (at, *call == Call::Next) {
                (None, true) => 0,
                (None, false) => order.len() - 1,
                (Some(i), true) => (i + 1).min(order.len() - 1),
                (Some(i), false) => i.saturating_sub(1),
            };
            engine.set_playhead(list, Some(&order[next])).map_err(err)?;
        }
        Call::Select(cue) => {
            let id = resolve(engine, list, cue)?;
            let home = engine
                .show
                .cue_lists
                .iter()
                .find(|l| list_cues(&engine.show, &l.id).iter().any(|c| c.id == id))
                .map(|l| l.id.clone())
                .ok_or("the cue isn't in a list")?;
            engine.set_playhead(&home, Some(&id)).map_err(err)?;
        }
        Call::Cue(cue, action) => {
            let id = resolve(engine, list, cue)?;
            let found = engine.show.find(&id).ok_or("the cue is gone")?;
            let data = match action {
                Action::Name => Some(json!(found.name)),
                Action::Number => Some(json!(found.number)),
                Action::Id => Some(json!(found.id)),
                Action::Type => Some(json!(found.kind.type_name())),
                Action::IsRunning => Some(json!(engine.active().contains(&id))),
                Action::Start | Action::Stop | Action::Pause | Action::Resume => None,
            };
            if data.is_some() {
                return Ok(data);
            }
            match action {
                Action::Start => engine.start(&id),
                Action::Stop => engine.stop(&id),
                Action::Pause => engine.pause(&id),
                _ => engine.resume(&id),
            }
            .map_err(err)?;
        }
        Call::RunningCues => {
            let running: Vec<Value> = engine
                .active()
                .iter()
                .filter_map(|id| engine.show.find(id).map(info))
                .collect();
            return Ok(Some(json!(running)));
        }
        Call::Workspaces => {
            return Ok(Some(
                json!([{ "uniqueID": WORKSPACE, "displayName": engine.show.title }]),
            ));
        }
    }
    Ok(None)
}

// --- The listener

/// The OSC settings, kept per computer by the window.
#[derive(Deserialize, Clone, Debug)]
pub struct Settings {
    pub enabled: bool,
    pub port: u16,
    /// Blank: no passcode.
    pub passcode: String,
}

/// Whether it listens, for the window.
#[derive(Serialize, Clone, Debug)]
pub struct Status {
    pub listening: bool,
    pub port: u16,
    /// Why it couldn't listen (the port in use...).
    pub error: Option<String>,
    /// This computer's address on the network, for the controller to send to.
    pub address: Option<String>,
}

/// This computer's address on its main network: the one a route out would
/// leave from. A UDP socket's connect sends nothing; it only picks the route.
fn local_address() -> Option<String> {
    let socket = UdpSocket::bind(("0.0.0.0", 0)).ok()?;
    socket.connect(("192.0.2.1", 9)).ok()?;
    let ip = socket.local_addr().ok()?.ip();
    (!ip.is_unspecified()).then(|| ip.to_string())
}

struct Listening {
    stop: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

/// The listener, started and stopped as the settings change.
#[derive(Default)]
pub struct Osc(Mutex<Option<Listening>>);

impl Osc {
    pub fn set(&self, app: AppHandle, control: Sender<Command>, settings: Settings) -> Status {
        let mut current = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(old) = current.take() {
            old.stop.store(true, Ordering::Relaxed);
            let _ = old.thread.join();
        }
        let port = settings.port;
        let off = |error: Option<String>| Status {
            listening: false,
            port,
            error,
            address: None,
        };
        if !settings.enabled {
            return off(None);
        }
        let socket = match UdpSocket::bind(("0.0.0.0", settings.port)) {
            Ok(s) => s,
            Err(e) => return off(Some(format!("can't listen on port {}: {e}", settings.port))),
        };
        if let Err(e) = socket.set_read_timeout(Some(Duration::from_millis(200))) {
            return off(Some(e.to_string()));
        }
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let thread = std::thread::Builder::new()
            .name("cute-osc".into())
            .spawn(move || listen(app, control, socket, settings, flag));
        match thread {
            Ok(thread) => {
                *current = Some(Listening { stop, thread });
                Status {
                    listening: true,
                    port,
                    error: None,
                    address: local_address(),
                }
            }
            Err(e) => off(Some(e.to_string())),
        }
    }
}

fn listen(
    app: AppHandle,
    control: Sender<Command>,
    socket: UdpSocket,
    settings: Settings,
    stop: Arc<AtomicBool>,
) {
    let mut allowed: HashSet<IpAddr> = HashSet::new();
    let mut buf = vec![0u8; 65536];
    while !stop.load(Ordering::Relaxed) {
        let (n, from) = match socket.recv_from(&mut buf) {
            Ok(got) => got,
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                continue;
            }
            // Windows reports an earlier reply that couldn't be delivered here: not a problem.
            Err(_) => continue,
        };
        let messages = match decode(&buf[..n]) {
            Ok(m) => m,
            Err(e) => {
                let _ = app.emit("osc", format!("{}: not OSC ({e})", from.ip()));
                continue;
            }
        };
        for message in messages {
            let reply = respond(&app, &control, &settings, &mut allowed, from, &message);
            let _ = socket.send_to(&encode(&reply), from);
        }
    }
}

/// The reply QLab would send: `/reply` + the address, with a JSON string.
fn reply(address: &str, status: &str, data: Option<Value>) -> Message {
    let mut body = json!({ "workspace_id": WORKSPACE, "address": address, "status": status });
    if let Some(data) = data {
        body["data"] = data;
    }
    Message {
        address: format!("/reply{address}"),
        args: vec![Arg::Str(body.to_string())],
    }
}

fn respond(
    app: &AppHandle,
    control: &Sender<Command>,
    settings: &Settings,
    allowed: &mut HashSet<IpAddr>,
    from: SocketAddr,
    message: &Message,
) -> Message {
    let address = message.address.as_str();
    let log = |what: &str| {
        let _ = app.emit(
            "osc",
            format!("{}: {address} {what}", from.ip())
                .trim_end()
                .to_string(),
        );
    };
    let passcode = settings.passcode.trim();
    let open = passcode.is_empty() || allowed.contains(&from.ip());
    let bare = address.trim_end_matches('/');
    let bare = match bare.split('/').collect::<Vec<_>>().as_slice() {
        ["", "workspace", _, rest @ ..] => format!("/{}", rest.join("/")),
        _ => bare.to_string(),
    };
    match bare.as_str() {
        "/connect" => {
            let given = message.args.first().and_then(Arg::text).unwrap_or_default();
            if passcode.is_empty() || given.trim() == passcode {
                allowed.insert(from.ip());
                log("(connected)");
                return reply(address, "ok", Some(json!("ok")));
            }
            log("(wrong passcode)");
            return reply(address, "ok", Some(json!("badpass")));
        }
        "/version" => return reply(address, "ok", Some(json!(env!("CARGO_PKG_VERSION")))),
        "/alwaysReply" | "/udpKeepAlive" | "/thump" => return reply(address, "ok", None),
        _ => {}
    }
    let Some(call) = parse(address) else {
        log("(not a command the player knows)");
        return reply(
            address,
            "error",
            Some(json!("not a command the player knows")),
        );
    };
    // Which show is open is no secret; everything else waits for the passcode.
    if !open && call != Call::Workspaces {
        log("(refused: no passcode given)");
        return reply(address, "denied", None);
    }
    let (tx, rx) = mpsc::channel();
    if control
        .send(Command::Osc {
            call: call.clone(),
            reply: tx,
        })
        .is_err()
    {
        return reply(address, "error", Some(json!("the player has stopped")));
    }
    match rx.recv_timeout(Duration::from_secs(2)) {
        Ok(Ok(data)) => {
            if !matches!(call, Call::Workspaces | Call::RunningCues) && !is_question(&call) {
                log("");
            }
            let data = match (call, data) {
                (Call::Workspaces, Some(Value::Array(mut all))) => {
                    for w in &mut all {
                        w["hasPasscode"] = json!(!passcode.is_empty());
                        w["version"] = json!(env!("CARGO_PKG_VERSION"));
                    }
                    Some(Value::Array(all))
                }
                (_, data) => data,
            };
            reply(address, "ok", data)
        }
        Ok(Err(e)) => {
            log(&format!("(not done: {e})"));
            reply(address, "error", Some(json!(e)))
        }
        Err(_) => reply(address, "error", Some(json!("no answer from the player"))),
    }
}

/// A question (name, running...) rather than a command: not logged, as
/// controllers with displays ask often.
fn is_question(call: &Call) -> bool {
    matches!(
        call,
        Call::Cue(
            _,
            Action::Name | Action::Number | Action::Id | Action::Type | Action::IsRunning
        )
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(address: &str, args: Vec<Arg>) -> Message {
        Message {
            address: address.into(),
            args,
        }
    }

    #[test]
    fn messages_go_out_and_come_back_as_they_were() {
        for m in [
            message("/go", vec![]),
            message("/connect", vec![Arg::Str("1234".into())]),
            message(
                "/cue/12/start",
                vec![Arg::Int(-3), Arg::Float(0.5), Arg::Bool(true)],
            ),
        ] {
            let bytes = encode(&m);
            assert_eq!(bytes.len() % 4, 0);
            assert_eq!(decode(&bytes).unwrap(), vec![m]);
        }
    }

    #[test]
    fn bundles_and_old_messages_without_tags_are_read() {
        let one = encode(&message("/go", vec![]));
        let two = encode(&message("/stop", vec![]));
        let mut bundle = b"#bundle\0".to_vec();
        bundle.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 1]);
        for m in [&one, &two] {
            bundle.extend_from_slice(&(m.len() as u32).to_be_bytes());
            bundle.extend_from_slice(m);
        }
        let got: Vec<String> = decode(&bundle)
            .unwrap()
            .into_iter()
            .map(|m| m.address)
            .collect();
        assert_eq!(got, ["/go", "/stop"]);
        // An address alone, no type tag string (some old senders).
        assert_eq!(decode(b"/go\0").unwrap(), vec![message("/go", vec![])]);
    }

    #[test]
    fn broken_packets_are_refused_not_trusted() {
        assert!(decode(b"go\0\0").is_err());
        assert!(decode(b"/go").is_err()); // no nul
        assert!(decode(b"/go\0,i\0\0\0\0").is_err()); // an int cut short
        assert!(decode(b"/go\0,b\0\0\xff\xff\xff\xff").is_err()); // a blob longer than the packet
        let mut bundle = b"#bundle\0\0\0\0\0\0\0\0\0".to_vec();
        bundle.extend_from_slice(&1000u32.to_be_bytes());
        assert!(decode(&bundle).is_err());
    }

    #[test]
    fn qlab_style_addresses_mean_what_they_do_there() {
        use Action::*;
        assert_eq!(parse("/go"), Some(Call::Go));
        assert_eq!(parse("/workspace/ABC-123/go"), Some(Call::Go));
        assert_eq!(parse("/panic"), Some(Call::StopAll));
        assert_eq!(parse("/stop"), Some(Call::StopAll));
        assert_eq!(parse("/hardStop"), Some(Call::HardStop));
        assert_eq!(parse("/playhead/next"), Some(Call::Next));
        assert_eq!(parse("/select/previous"), Some(Call::Previous));
        assert_eq!(
            parse("/select/12"),
            Some(Call::Select(CueRef::Number("12".into())))
        );
        assert_eq!(
            parse("/cue/12.5/start"),
            Some(Call::Cue(CueRef::Number("12.5".into()), Start))
        );
        assert_eq!(
            parse("/cue/playhead/name"),
            Some(Call::Cue(CueRef::Standby, Name))
        );
        assert_eq!(
            parse("/cue_id/abc/stop"),
            Some(Call::Cue(CueRef::Id("abc".into()), Stop))
        );
        assert_eq!(parse("/runningCues"), Some(Call::RunningCues));
        // Nothing that edits, and nothing unknown.
        assert_eq!(parse("/cue/12/name/set"), None);
        assert_eq!(parse("/cue/12/level"), None);
        assert_eq!(parse("/delete"), None);
    }

    #[test]
    fn a_reply_is_qlab_shaped() {
        let r = reply("/cue/3/name", "ok", Some(json!("Door")));
        assert_eq!(r.address, "/reply/cue/3/name");
        let Arg::Str(body) = &r.args[0] else {
            panic!("a string")
        };
        let v: Value = serde_json::from_str(body).unwrap();
        assert_eq!(v["status"], "ok");
        assert_eq!(v["data"], "Door");
        assert_eq!(v["address"], "/cue/3/name");
    }

    #[test]
    fn calls_drive_the_engine_by_number_and_standby() {
        let show = cute_engine::load_str(
            "cute: 1
cue_lists:
  - {id: main, cues: [
      {type: memo, id: a, number: 1, name: One},
      {type: group, id: g, number: 2, cues: [{type: memo, id: b, number: 2.1, name: Inside}]},
      {type: memo, id: c, number: 3, name: Three}]}
  - {id: other, cues: [{type: memo, id: x, number: 10, name: Ten}]}",
        )
        .unwrap();
        let mut engine = Engine::new(show, |_| None).unwrap();
        let at = |e: &Engine, list: &str| standby(e, list);
        assert_eq!(at(&engine, "main").as_deref(), Some("a"));
        answer(&mut engine, "main", &Call::Next).unwrap();
        assert_eq!(at(&engine, "main").as_deref(), Some("g"));
        answer(&mut engine, "main", &Call::Next).unwrap();
        assert_eq!(at(&engine, "main").as_deref(), Some("b")); // into the group, as the window lists it
        answer(&mut engine, "main", &Call::Previous).unwrap();
        assert_eq!(at(&engine, "main").as_deref(), Some("g"));
        // Selecting a cue in another list stands it by there.
        answer(
            &mut engine,
            "main",
            &Call::Select(CueRef::Number("10".into())),
        )
        .unwrap();
        assert_eq!(at(&engine, "other").as_deref(), Some("x"));
        let name = answer(
            &mut engine,
            "other",
            &Call::Cue(CueRef::Standby, Action::Name),
        )
        .unwrap();
        assert_eq!(name, Some(json!("Ten")));
        let three = answer(
            &mut engine,
            "main",
            &Call::Cue(CueRef::Number("3".into()), Action::Name),
        )
        .unwrap();
        assert_eq!(three, Some(json!("Three")));
        let err = answer(
            &mut engine,
            "main",
            &Call::Cue(CueRef::Number("99".into()), Action::Start),
        )
        .unwrap_err();
        assert!(err.contains("no cue numbered"), "{err}");
    }
}
