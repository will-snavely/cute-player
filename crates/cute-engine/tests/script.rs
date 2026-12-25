//! The script sandbox (cute's RUNTIME.md §4.4). Mirrors cute's tests/test_script.py.
#![cfg(feature = "scripts")]

use cute_engine::script::{self, Host};
use cute_engine::{Engine, EventKind, Show};
use std::time::{Duration, Instant};

#[derive(Default)]
struct Rec {
    calls: Vec<String>,
    logs: Vec<String>,
    randoms: Vec<f64>,
}

impl Host for Rec {
    fn go(&mut self, list: &str) -> Result<(), String> {
        self.calls.push(format!("go {list}"));
        Ok(())
    }
    fn start(&mut self, id: &str) -> Result<(), String> {
        self.calls.push(format!("start {id}"));
        Ok(())
    }
    fn stop(&mut self, id: &str) -> Result<(), String> {
        self.calls.push(format!("stop {id}"));
        Ok(())
    }
    fn pause(&mut self, id: &str) -> Result<(), String> {
        self.calls.push(format!("pause {id}"));
        Ok(())
    }
    fn resume(&mut self, id: &str) -> Result<(), String> {
        self.calls.push(format!("resume {id}"));
        Ok(())
    }
    fn standby(&mut self, list: &str, cue: Option<&str>) -> Result<(), String> {
        self.calls.push(format!("standby {list} {cue:?}"));
        Ok(())
    }
    fn state(&mut self, _: &str) -> Result<&'static str, String> {
        Ok("idle")
    }
    fn cues(&mut self, _: &str) -> Result<Vec<String>, String> {
        Ok(vec!["a".into(), "b".into()])
    }
    fn log(&mut self, text: &str) {
        self.logs.push(text.to_string());
    }
    fn random(&mut self) -> f64 {
        if self.randoms.is_empty() {
            0.5
        } else {
            self.randoms.remove(0)
        }
    }
}

fn logs(code: &str) -> Vec<String> {
    let mut host = Rec::default();
    script::run(code, "cue 1", &mut host).expect("the script runs");
    host.logs
}

fn fails(code: &str) -> String {
    script::run(code, "cue 1", &mut Rec::default()).expect_err("the script fails")
}

#[test]
fn a_script_sees_none_of_the_dangerous_globals() {
    for name in [
        "os",
        "io",
        "require",
        "load",
        "loadstring",
        "dofile",
        "loadfile",
        "debug",
        "getfenv",
        "setfenv",
        "collectgarbage",
        "module",
        "package",
        "coroutine",
        "newproxy",
        "gcinfo",
        "buffer",
        "vector",
        "_G",
        "_VERSION",
        "task",
        "game",
        "script",
    ] {
        assert_eq!(logs(&format!("show.log(type({name}))")), ["nil"], "{name}");
    }
    assert_eq!(
        logs("show.log(type(math.randomseed), type(string.dump))"),
        ["nil\tnil"]
    );
}

#[test]
fn show_functions_are_plain_lua_functions() {
    assert_eq!(
        logs("show.log(type(show.start), type(show.state), type(print))"),
        ["function\tfunction\tfunction"]
    );
}

#[test]
fn calls_reach_the_host_with_their_arguments() {
    let mut host = Rec::default();
    script::run(
        r#"show.go("main") show.start("a") show.standby("main", nil) show.standby("main", "b")"#,
        "cue 1",
        &mut host,
    )
    .unwrap();
    assert_eq!(
        host.calls,
        [
            "go main",
            "start a",
            "standby main None",
            "standby main Some(\"b\")"
        ]
    );
}

#[test]
fn cues_and_state_come_back_as_lua_values() {
    assert_eq!(
        logs(r#"local c = show.cues("g") show.log(#c, c[1], c[2], show.state("a"))"#),
        ["2\ta\tb\tidle"]
    );
}

#[test]
fn math_random_uses_the_players_generator() {
    let mut host = Rec {
        randoms: vec![0.0, 0.999, 0.5, 0.25],
        ..Rec::default()
    };
    script::run(
        "show.log(math.random(3), math.random(3), math.random(10, 20), math.random())",
        "cue 1",
        &mut host,
    )
    .unwrap();
    assert_eq!(host.logs, ["1\t3\t15\t0.25"]);
}

#[test]
fn a_wrong_argument_is_an_error_naming_the_line() {
    assert_eq!(
        fails("local x = 1\nshow.start(5)"),
        "cue 1:2: show.start: expected a cue id, got number"
    );
}

#[test]
fn what_a_script_did_before_an_error_stands() {
    let mut host = Rec::default();
    let e = script::run(
        r#"show.start("a") error("boom") show.start("b")"#,
        "cue 1",
        &mut host,
    )
    .unwrap_err();
    assert_eq!(e, "cue 1:1: boom");
    assert_eq!(host.calls, ["start a"]);
}

#[test]
fn a_script_that_runs_forever_is_stopped() {
    for code in [
        "while true do end",
        "while true do pcall(function() while true do end end) end",
        "local function r() pcall(r) r() end r()",
        "error(setmetatable({}, {__tostring = function() while true do end end}))",
    ] {
        let started = Instant::now();
        assert!(fails(code).contains("ran too long"), "{code}");
        assert!(started.elapsed() < Duration::from_secs(1), "{code}");
    }
}

#[test]
fn pattern_matching_that_never_ends_is_stopped() {
    // Backtracking is polynomial in the subject: no interrupt in the
    // matcher would mean minutes here.
    let code = r#"local s = string.rep("a", 5000) local _ = s:find(".-.-.-.-.-b")"#;
    let started = Instant::now();
    let e = fails(code);
    assert!(
        e.contains("ran too long") || e.contains("too complex"),
        "{e}"
    );
    assert!(started.elapsed() < Duration::from_secs(1));
}

#[test]
fn a_script_that_uses_too_much_memory_is_stopped() {
    let e = fails(
        r#"local t = {} local s = string.rep("x", 1024 * 1024) for i = 1, 100 do t[i] = s .. i end"#,
    );
    assert!(e.contains("too much memory"), "{e}");
}

#[test]
fn nothing_carries_over_between_runs() {
    logs("x = 1 string.upper = nil");
    assert_eq!(
        logs("show.log(type(x), type(string.upper))"),
        ["nil\tfunction"]
    );
}

#[test]
fn check_reports_compile_errors_with_the_line() {
    assert_eq!(script::check("show.start('a')", "cue 1"), Ok(()));
    let e = script::check("local x = 1\nshow.start(", "cue 1").unwrap_err();
    assert!(e.starts_with("cue 1:2:"), "{e}");
    // Luau syntax is fine.
    assert_eq!(
        script::check("local n: number = 1\nn += 1", "cue 1"),
        Ok(())
    );
}

fn show(cues: &str) -> Show {
    Show::from_value(
        &serde_yaml_ng::from_str(&format!(
            "cute: 1\ncue_lists:\n  - id: main\n    cues: {cues}"
        ))
        .unwrap(),
    )
    .unwrap()
}

#[test]
fn the_engine_reports_a_script_error_with_the_cue_and_line() {
    let mut engine = Engine::new(
        show(r#"[{type: script, id: s, number: "4", code: "show.log('a')\nshow.go('s')"}]"#),
        |_| None,
    )
    .unwrap();
    engine.go("main").unwrap();
    engine.run_until_idle(10.0).unwrap();
    let errors: Vec<&String> = engine
        .events
        .iter()
        .filter_map(|e| match &e.kind {
            EventKind::Error(m) => Some(m),
            _ => None,
        })
        .collect();
    assert_eq!(errors, [r#"cue 4:2: show.go: no cue list "s""#]);
}

#[test]
fn a_script_that_doesnt_compile_is_refused_before_the_show() {
    let e = Engine::new(
        show(r#"[{type: script, id: s, number: "4", code: "show.go("}]"#),
        |_| None,
    )
    .err()
    .expect("refused");
    assert!(
        e.0.starts_with("cue 4: the script doesn't compile: cue 4:1:"),
        "{}",
        e.0
    );
}

#[test]
fn a_script_longer_than_the_limit_is_refused() {
    let code = "-".repeat(65537);
    let e = Show::from_value(
        &serde_yaml_ng::from_str(&format!(
            "cute: 1\ncue_lists:\n  - id: main\n    cues: [{{type: script, id: s, code: '{code}'}}]"
        ))
        .unwrap(),
    )
    .expect_err("refused");
    assert!(
        e.to_string()
            .contains("code: is longer than 65536 characters"),
        "{e}"
    );
}

/// How long a run that reaches the work limit takes, for calibrating
/// `MAX_WORK` to about 10 ms: `cargo test -p cute-engine --release --test
/// script -- --ignored --nocapture`.
#[test]
#[ignore]
fn work_limit_timing() {
    for code in [
        "while true do end",
        "local t = {} while true do t[#t % 100 + 1] = tostring(#t) end",
        "local function f(x) return x + 1 end local x = 0 while true do x = f(x) end",
    ] {
        let started = Instant::now();
        let _ = fails(code);
        println!(
            "{:>8.2} ms  {code}",
            started.elapsed().as_secs_f64() * 1000.0
        );
    }
}
