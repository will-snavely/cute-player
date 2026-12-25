//! Script cues (cute's RUNTIME.md §4.4), run in a Luau sandbox.
//!
//! - A new Lua state for every run and every compile check, capped at
//!   `MAX_MEMORY`: nothing carries over between runs or scripts.
//! - The script's environment is a new table holding only the allowlist of
//!   §4.4 and the `show` table; the state's own globals (`os`, `debug`,
//!   `loadstring`, `getfenv`, ...) are never reachable from it.
//! - `show` functions are Lua closures over one Rust callback that checks its
//!   arguments, never raises, and returns only strings, numbers and new
//!   tables of strings, so nothing of the player reaches the script.
//! - Luau's interrupt (at loop back-edges, function calls and string
//!   matching) counts the work. Past `MAX_WORK`, or `MAX_TIME` as a backstop,
//!   every interrupt fails, so `pcall` can't outlast it.

use mlua::{Function, Lua, LuaOptions, MultiValue, StdLib, Table, Value, Variadic, VmState};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Interrupts a run may take: about 10 ms of work (§4.4), measured as a
/// tight loop in a release build (`work_limit_timing` in tests/script.rs).
/// Counting rather than timing keeps a run the same on every machine.
pub const MAX_WORK: u64 = 200_000;
/// A backstop for work the interrupt can't see: a run's wall-clock limit,
/// whatever its count. Generous, so a busy machine doesn't cut a script short.
pub const MAX_TIME: Duration = Duration::from_millis(250);
/// Bytes a run's Lua state may hold (§4.4).
pub const MAX_MEMORY: usize = 16 << 20;

/// What a script can do to the show. Each method's `Err` is the message the
/// script's error gets (after `show.<fn>: `).
pub trait Host {
    fn go(&mut self, list: &str) -> Result<(), String>;
    fn start(&mut self, id: &str) -> Result<(), String>;
    fn stop(&mut self, id: &str) -> Result<(), String>;
    fn pause(&mut self, id: &str) -> Result<(), String>;
    fn resume(&mut self, id: &str) -> Result<(), String>;
    fn standby(&mut self, list: &str, cue: Option<&str>) -> Result<(), String>;
    fn state(&mut self, id: &str) -> Result<&'static str, String>;
    fn cues(&mut self, id: &str) -> Result<Vec<String>, String>;
    fn log(&mut self, text: &str);
    /// A number in [0, 1).
    fn random(&mut self) -> f64;
}

/// The compile error in a script (naming `name` and the line), if any.
pub fn check(code: &str, name: &str) -> Result<(), String> {
    let lua = state().map_err(|e| e.to_string())?;
    lua.load(code)
        .set_name(format!("={name}"))
        .into_function()
        .map(|_| ())
        .map_err(|e| message(&e))
}

/// Run a script to its end. `Err` if it failed or reached a limit; what it
/// did before stands.
pub fn run(code: &str, name: &str, host: &mut dyn Host) -> Result<(), String> {
    let lua = state().map_err(|e| format!("{name}: {e}"))?;
    let limited = Rc::new(Cell::new(false));
    let work = Rc::new(Cell::new(0u64));
    let started = Instant::now();
    {
        let (limited, work) = (Rc::clone(&limited), Rc::clone(&work));
        lua.set_interrupt(move |_| {
            work.set(work.get() + 1);
            if limited.get() || work.get() > MAX_WORK || started.elapsed() > MAX_TIME {
                limited.set(true);
                return Err(mlua::Error::runtime("the script ran too long"));
            }
            Ok(VmState::Continue)
        });
    }
    let host = RefCell::new(host);
    let result = lua.scope(|scope| {
        let callback =
            scope.create_function(|lua, (fn_name, args): (String, Variadic<Value>)| {
                let mut host = host.borrow_mut();
                Ok(match call(lua, &mut **host, &fn_name, &args) {
                    Ok(value) => (true, value),
                    Err(e) => (
                        false,
                        Value::String(lua.create_string(format!("show.{fn_name}: {e}"))?),
                    ),
                })
            })?;
        let env: Table = lua.load(SETUP).set_name("=setup").call(callback)?;
        let script: Function = lua
            .load(code)
            .set_name(format!("={name}"))
            .set_environment(env)
            .into_function()?;
        script.call::<MultiValue>(()).map(|_| ())
    });
    if limited.get() {
        return Err(format!("{name}: the script ran too long"));
    }
    result.map_err(|e| match e {
        mlua::Error::MemoryError(_) => format!("{name}: the script used too much memory"),
        e => message(&e),
    })
}

/// A fresh state: only the libraries the allowlist draws on, capped in memory.
fn state() -> mlua::Result<Lua> {
    let lua = Lua::new_with(
        StdLib::STRING | StdLib::TABLE | StdLib::MATH | StdLib::UTF8 | StdLib::BIT,
        LuaOptions::default(),
    )?;
    lua.set_memory_limit(MAX_MEMORY)?;
    Ok(lua)
}

/// An error as the operator should read it: the Lua message, without
/// mlua's traceback.
fn message(e: &mlua::Error) -> String {
    let text = match e {
        mlua::Error::SyntaxError { message, .. } => message.clone(),
        mlua::Error::RuntimeError(m) => m.clone(),
        mlua::Error::MemoryError(_) => return "the script used too much memory".into(),
        mlua::Error::CallbackError { cause, .. } => return message(cause),
        other => other.to_string(),
    };
    match text.split_once("\nstack traceback:") {
        Some((head, _)) => head.to_string(),
        None => text,
    }
}

fn ident(args: &[Value], i: usize, what: &str) -> Result<String, String> {
    match args.get(i) {
        Some(Value::String(s)) => Ok(s.to_string_lossy()),
        Some(Value::Integer(_) | Value::Number(_)) => Err(format!("expected {what}, got number")),
        Some(v) => Err(format!("expected {what}, got {}", v.type_name())),
        None => Err(format!("expected {what}, got nil")),
    }
}

fn call(lua: &Lua, host: &mut dyn Host, fn_name: &str, args: &[Value]) -> Result<Value, String> {
    let id = |what| ident(args, 0, what);
    match fn_name {
        "go" => host.go(&id("a cue list id")?)?,
        "start" => host.start(&id("a cue id")?)?,
        "stop" => host.stop(&id("a cue id")?)?,
        "pause" => host.pause(&id("a cue id")?)?,
        "resume" => host.resume(&id("a cue id")?)?,
        "standby" => {
            let list = id("a cue list id")?;
            let cue = match args.get(1) {
                None | Some(Value::Nil) => None,
                Some(_) => Some(ident(args, 1, "a cue id or nil")?),
            };
            host.standby(&list, cue.as_deref())?
        }
        "state" => {
            let state = host.state(&id("a cue id")?)?;
            return lua
                .create_string(state)
                .map(Value::String)
                .map_err(|e| e.to_string());
        }
        "cues" => {
            let ids = host.cues(&id("a group or cue list id")?)?;
            return lua
                .create_sequence_from(ids)
                .map(Value::Table)
                .map_err(|e| e.to_string());
        }
        "log" => host.log(&ident(args, 0, "text")?),
        "random" => return Ok(Value::Number(host.random())),
        other => return Err(format!("no show.{other}")),
    }
    Ok(Value::Nil)
}

// Runs in the state's own globals (only this code sees them) and returns the
// script's environment: the allowlist, copies of the libraries, and `show`.
const SETUP: &str = r##"
local host = ...
local select, tostring, error, floor, concat = select, tostring, error, math.floor, table.concat

local function copy(t)
  local c = {}
  for k, v in pairs(t) do c[k] = v end
  return c
end

local function call(name, ...)
  local ok, value = host(name, ...)
  if not ok then error(value, 3) end
  return value
end
local function action(name) return function(...) call(name, ...) end end

local function log(...)
  local parts = {}
  for i = 1, select("#", ...) do parts[i] = tostring((select(i, ...))) end
  call("log", concat(parts, "\t"))
end

local show = {
  go = action("go"), start = action("start"), stop = action("stop"),
  pause = action("pause"), resume = action("resume"), standby = action("standby"),
  state = function(id) return call("state", id) end,
  cues = function(id) return call("cues", id) end,
  log = log,
}

local m = copy(math)
m.randomseed = nil
function m.random(lo, hi)
  local r = call("random")
  if lo == nil then return r end
  if hi == nil then lo, hi = 1, lo end
  lo, hi = floor(lo), floor(hi)
  if lo > hi then error("bad argument to 'random' (interval is empty)", 2) end
  return lo + floor(r * (hi - lo + 1))
end

return {
  assert = assert, error = error, ipairs = ipairs, next = next, pairs = pairs,
  pcall = pcall, xpcall = xpcall, select = select, tonumber = tonumber,
  tostring = tostring, type = type, unpack = unpack or table.unpack,
  rawequal = rawequal, rawget = rawget, rawset = rawset, rawlen = rawlen,
  getmetatable = getmetatable, setmetatable = setmetatable,
  print = log, show = show,
  string = copy(string), table = copy(table), math = m,
  utf8 = copy(utf8), bit32 = copy(bit32),
}
"##;
