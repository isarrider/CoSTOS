//! Fuzzing the web side's inputs (`costos-fuzz`): files in the state
//! directory that a power cut may leave damaged (`history.bin`,
//! `events.jsonl`, `users.json`, `tokens.json`), an uploaded backup file,
//! and pages drawn from any valid settings. Each must end in a value, an
//! error or a fresh start, never a panic or a hang; the daemon keeps
//! controlling either way (ARCHITECTURE 6.1, 6.3).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::arithmetic_side_effects
)]

use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;

use costos_web::auth::Auth;
use costos_web::events::{EventLog, Kind, Level};
use costos_web::history::{Sample, Window};
use costos_web::tokens::Tokens;
use costos_web::{History, Snapshot, backup, diagram};

/// A fresh directory per target (the tests run in parallel).
fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("costos-fuzz-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// `history.bin`: read back, then queried over everything it holds (a
/// query decodes every block, so damage inside a block is reached too).
#[test]
fn fuzz_history_file() {
    let mut h = History::new(86_400);
    let snap = Snapshot::example();
    for k in 0..3_000_i64 {
        h.push(Sample::from_snapshot(&snap, 1_765_000_000_000 + k * 1000));
    }
    let seed = h.to_bytes();
    costos_fuzz::run("history_file", &[&seed], 1500, |b| {
        let Ok(h) = History::from_bytes(86_400, b) else {
            return false;
        };
        let s = h.query(Window {
            from_ms: None,
            to_ms: None,
            points: 500,
        });
        assert_eq!(s.t.len(), s.speed.len());
        true
    });
}

/// `events.jsonl`: the log reads what it can, line by line, and keeps
/// working (a push after the damage must still be possible).
#[test]
fn fuzz_events_file() {
    let d = dir("events");
    let (mut log, _) = EventLog::open(&d);
    for k in 0..50 {
        log.push(k * 1000, Kind::Pump, Level::Info, format!("pump on {k}"))
            .unwrap();
    }
    drop(log);
    let file = d.join("events.jsonl");
    let seed = std::fs::read(&file).unwrap();
    costos_fuzz::run("events_file", &[&seed], 1500, |b| {
        std::fs::write(&file, b).unwrap();
        let (mut log, _note) = EventLog::open(&d);
        let n = log.len();
        log.push(1, Kind::System, Level::Warning, "after the damage")
            .unwrap();
        assert_eq!(log.len(), n + 1);
        n > 0
    });
    let _ = std::fs::remove_dir_all(&d);
}

/// `users.json`: a damaged file is moved aside and a new first user can be
/// made; an accepted one must survive a login attempt, whatever its
/// password hash says (a hash with absurd parameters must fail, not take
/// minutes or gigabytes).
#[test]
fn fuzz_users_file() {
    let d = dir("users");
    let (a, _) = Auth::open(&d).unwrap();
    let code = a.setup_code().unwrap();
    a.setup(&code, "alex", "correct horse battery").unwrap();
    a.add_user("bea", "another long password").unwrap();
    drop(a);
    let file = d.join("users.json");
    let seed = std::fs::read(&file).unwrap();
    let ip = IpAddr::V4(Ipv4Addr::LOCALHOST);
    costos_fuzz::run("users_file", &[&seed], 400, |b| {
        let _ = std::fs::remove_file(d.join("users.json.damaged"));
        std::fs::write(&file, b).unwrap();
        let Ok((a, _note)) = Auth::open(&d) else {
            return false;
        };
        let names = a.user_names();
        if let Some(n) = names.first() {
            let _ = a.login(ip, n, "correct horse battery");
        }
        !names.is_empty()
    });
    let _ = std::fs::remove_dir_all(&d);
}

/// `tokens.json`: read or refused; a check against whatever was read
/// must not panic.
#[test]
fn fuzz_tokens_file() {
    let d = dir("tokens");
    let t = Tokens::open(&d).unwrap();
    let tok = t.create("grafana", "alex", 1).unwrap();
    t.create("script", "alex", 2).unwrap();
    drop(t);
    let file = d.join("tokens.json");
    let seed = std::fs::read(&file).unwrap();
    costos_fuzz::run("tokens_file", &[&seed], 1500, |b| {
        std::fs::write(&file, b).unwrap();
        let Ok(t) = Tokens::open(&d) else {
            return false;
        };
        let _ = t.check(&tok, 3);
        !t.list().is_empty()
    });
    let _ = std::fs::remove_dir_all(&d);
}

/// An uploaded backup file (Settings -> Backup -> Restore): anyone logged
/// in can upload anything.
#[test]
fn fuzz_backup_file() {
    let d = dir("backup");
    let b = backup::make(
        &d,
        7,
        costos_config::Settings::reference(),
        false,
        "alex",
        1,
    )
    .unwrap();
    let seed = serde_json::to_vec(&b).unwrap();
    costos_fuzz::run("backup_file", &[&seed], 3000, |bytes| {
        backup::parse(bytes).is_ok()
    });
    let _ = std::fs::remove_dir_all(&d);
}

/// The overview's drawing from any store shape the settings accept: the
/// fuzzed document goes through the same validation as a saved revision,
/// and every accepted one must draw (sizes of 0, coils at the top, huge
/// numbers: the drawing scales them, it must not divide by zero or panic).
#[test]
fn fuzz_store_drawing() {
    let seed = include_bytes!("../../costos-config/reference.json");
    costos_fuzz::run("store_drawing", &[seed], 3000, |bytes| {
        let Ok(text) = std::str::from_utf8(bytes) else {
            return false;
        };
        let Ok(s) = costos_config::Settings::from_json(text) else {
            return false;
        };
        if s.to_cycle_config().is_err() {
            return false;
        }
        let mut snap = Snapshot::example();
        snap.store = s.store.clone();
        let svg = diagram::render(&snap).into_string();
        assert!(svg.contains("<svg"));
        assert!(
            !svg.contains("NaN") && !svg.contains("inf"),
            "a number broke the drawing"
        );
        true
    });
}
