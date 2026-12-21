//! The event log (ARCHITECTURE 7.4, overview slice 2): what happened and
//! when, for the page `/events` and `GET /api/events`.
//!
//! **What is an event.** Something a person would want to find later
//! without reading the daemon's log:
//!
//! | Kind | Examples | Where it comes from |
//! |---|---|---|
//! | `pump` | pump on (with its speed and ΔT), pump off (with why) | [`changes`]: two snapshots compared |
//! | `alarm` | an alarm raised or cleared (sensor fault, no circulation, ΔT too high, night circulation, store maximum), the inhibit, an acknowledgement | [`changes`]; acknowledgements from `costosd` |
//! | `safety` | a supervisor intervention starting or ending (emergency stop, …) | [`changes`] |
//! | `sensor` | a measured-only sensor (S6–S10) failing or back | [`changes`] |
//! | `shadow` | a difference to the BX starting or ending | `costosd` (`shadow.rs`) |
//! | `settings` | a revision in use (with its note and author), a restart for new installation values | [`changes`]; `costosd` |
//! | `system` | CoSTOS started or stopped, the clock, the daemon's own problems (watchdog, metrics unreachable) | `costosd`; [`changes`] |
//! | `users` | a user added or removed, a password changed | the web side ([`crate::auth`] pages) |
//!
//! Deriving most of them from two consecutive snapshots ([`changes`])
//! means the words are the overview's own, and nothing needs a hook in the
//! control code: what the page shows changing is what the log records.
//!
//! **Kept** in memory (the newest [`CAPACITY`]) and in the file
//! `events.jsonl` in the state directory, one JSON object per line,
//! appended as they happen. Events are rare (a few dozen on a sunny day),
//! so appending each costs no noticeable SD wear, and a power cut loses at
//! most the line being written; a damaged line is skipped at the next
//! start. When the file holds twice [`CAPACITY`] lines it is rewritten
//! with the newest [`CAPACITY`] (atomically: temporary file, rename), so
//! it never grows beyond about 1–2 MB.
//!
//! **Time** is Unix milliseconds, the same stamp as the history: real time
//! with the HAT and in shadow mode, the simulator's own seconds when it
//! runs accelerated. The page shows it in the browser's local time.

use std::collections::VecDeque;
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead as _, BufReader, Write as _};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::snapshot::{Sensor, Snapshot};

/// Events kept in memory, and in the file after a rewrite.
pub const CAPACITY: usize = 5000;

/// The file in the state directory.
pub const FILE: &str = "events.jsonl";

/// What an event is about (the page's filter).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// The pump started or stopped.
    Pump,
    /// An alarm, the inhibit, an acknowledgement.
    Alarm,
    /// A supervisor intervention.
    Safety,
    /// A measured-only sensor.
    Sensor,
    /// A difference to the BX (shadow mode).
    Shadow,
    /// Settings revisions, restarts for them.
    Settings,
    /// The daemon itself: start, stop, clock, its problems.
    System,
    /// Users and passwords.
    Users,
}

impl Kind {
    /// Every kind, in the page's order.
    pub const ALL: [Self; 8] = [
        Self::Pump,
        Self::Alarm,
        Self::Safety,
        Self::Sensor,
        Self::Shadow,
        Self::Settings,
        Self::System,
        Self::Users,
    ];

    /// The name in URLs and JSON (`pump`, `alarm`, …).
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Pump => "pump",
            Self::Alarm => "alarm",
            Self::Safety => "safety",
            Self::Sensor => "sensor",
            Self::Shadow => "shadow",
            Self::Settings => "settings",
            Self::System => "system",
            Self::Users => "users",
        }
    }

    /// The kind with this name.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.name() == name)
    }
}

/// How much it matters (the page's colour; the text says it too).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    /// Normal operation: the pump, a cleared alarm, a settings change.
    Info,
    /// Worth a look: a safety intervention, the daemon's own problems.
    Warning,
    /// Needs a person: an alarm, the inhibit.
    Alarm,
}

/// One event.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Event {
    /// Increasing number, also across restarts (`?before=` on the page,
    /// `?since=` in the API).
    pub seq: u64,
    /// When, Unix ms.
    pub t_ms: i64,
    /// What it is about.
    pub kind: Kind,
    /// How much it matters.
    pub level: Level,
    /// What happened, in words.
    pub text: String,
}

/// The log: the newest [`CAPACITY`] events, and the file they are kept in.
#[derive(Debug)]
pub struct EventLog {
    events: VecDeque<Event>,
    next_seq: u64,
    /// `None`: memory only (tests, no state directory).
    file: Option<PathBuf>,
    /// Lines in the file, for the rewrite.
    file_lines: usize,
    capacity: usize,
}

impl EventLog {
    /// A log in memory only.
    #[must_use]
    pub fn memory(capacity: usize) -> Self {
        Self {
            events: VecDeque::new(),
            next_seq: 1,
            file: None,
            file_lines: 0,
            capacity: capacity.max(1),
        }
    }

    /// The log kept in [`FILE`] in `state_dir`: the newest events read
    /// back. Returns a warning to log when lines were skipped (a damaged
    /// line, e.g. the one a power cut interrupted) or the file can't be
    /// read; the log then starts with what it could read.
    #[must_use]
    pub fn open(state_dir: &Path) -> (Self, Option<String>) {
        let path = state_dir.join(FILE);
        let mut log = Self::memory(CAPACITY);
        let mut warning = None;
        match File::open(&path) {
            Ok(f) => {
                let mut skipped = 0_usize;
                for line in BufReader::new(f).lines() {
                    let Ok(line) = line else {
                        skipped = skipped.saturating_add(1);
                        continue;
                    };
                    log.file_lines = log.file_lines.saturating_add(1);
                    match serde_json::from_str::<Event>(&line) {
                        Ok(e) => {
                            log.next_seq = log.next_seq.max(e.seq.saturating_add(1));
                            log.events.push_back(e);
                            if log.events.len() > log.capacity {
                                log.events.pop_front();
                            }
                        }
                        Err(_) => skipped = skipped.saturating_add(1),
                    }
                }
                if skipped > 0 {
                    warning = Some(format!(
                        "{}: {skipped} damaged line(s) skipped",
                        path.display()
                    ));
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => warning = Some(format!("{}: {e}; starting empty", path.display())),
        }
        log.file = Some(path);
        (log, warning)
    }

    /// Adds an event at `t_ms` and keeps it in the file. A file that can't
    /// be written is reported once per call as `Err` (the event stays in
    /// memory): the caller logs it.
    ///
    /// # Errors
    ///
    /// The file couldn't be appended to or rewritten.
    pub fn push(
        &mut self,
        t_ms: i64,
        kind: Kind,
        level: Level,
        text: impl Into<String>,
    ) -> Result<(), String> {
        let e = Event {
            seq: self.next_seq,
            t_ms,
            kind,
            level,
            text: text.into(),
        };
        self.next_seq = self.next_seq.saturating_add(1);
        let line = serde_json::to_string(&e).map_err(|err| err.to_string());
        self.events.push_back(e);
        if self.events.len() > self.capacity {
            self.events.pop_front();
        }
        let Some(path) = self.file.clone() else {
            return Ok(());
        };
        let line = line?;
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .and_then(|mut f| writeln!(f, "{line}"))
            .map_err(|err| format!("{}: {err}", path.display()))?;
        self.file_lines = self.file_lines.saturating_add(1);
        if self.file_lines >= self.capacity.saturating_mul(2) {
            self.rewrite(&path)?;
        }
        Ok(())
    }

    /// The file with only what is in memory: a temporary file, synced,
    /// renamed over the old one.
    fn rewrite(&mut self, path: &Path) -> Result<(), String> {
        let tmp = path.with_extension("jsonl.tmp");
        let err = |e: std::io::Error| format!("{}: {e}", tmp.display());
        let mut f = File::create(&tmp).map_err(err)?;
        for e in &self.events {
            let line = serde_json::to_string(e).map_err(|e| e.to_string())?;
            writeln!(f, "{line}").map_err(err)?;
        }
        f.sync_all().map_err(err)?;
        fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))?;
        self.file_lines = self.events.len();
        Ok(())
    }

    /// Newest first: at most `limit` events, only of `kind` if given, only
    /// older than `before` (a `seq`) if given.
    #[must_use]
    pub fn page(&self, kind: Option<Kind>, before: Option<u64>, limit: usize) -> Vec<Event> {
        self.events
            .iter()
            .rev()
            .filter(|e| before.is_none_or(|b| e.seq < b))
            .filter(|e| kind.is_none_or(|k| e.kind == k))
            .take(limit)
            .cloned()
            .collect()
    }

    /// Oldest first: the events after `since` (a `seq`; 0 = from the
    /// oldest kept), at most `limit` (for the API: poll with the last
    /// `seq` seen).
    #[must_use]
    pub fn since(&self, since: u64, limit: usize) -> Vec<Event> {
        self.events
            .iter()
            .filter(|e| e.seq > since)
            .take(limit)
            .cloned()
            .collect()
    }

    /// Events kept in memory.
    #[must_use]
    pub fn len(&self) -> usize {
        self.events.len()
    }

    /// No events yet.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }
}

/// One change found by [`changes`].
pub type Change = (Kind, Level, String);

/// `ΔT 6.2 K`, or nothing without a value.
fn delta_t(s: &Snapshot) -> String {
    s.control
        .delta_t
        .map_or_else(String::new, |d| format!("ΔT {d:.1} K"))
}

/// What appeared in `now` that wasn't in `prev`, and what went.
fn added_and_gone<'a>(prev: &'a [String], now: &'a [String]) -> (Vec<&'a str>, Vec<&'a str>) {
    let added = now
        .iter()
        .filter(|t| !prev.contains(t))
        .map(String::as_str)
        .collect();
    let gone = prev
        .iter()
        .filter(|t| !now.contains(t))
        .map(String::as_str)
        .collect();
    (added, gone)
}

/// A sensor's fault in words, `None` while it reads (or isn't configured).
fn fault(s: &Sensor) -> Option<String> {
    (s.configured && s.celsius.is_none())
        .then(|| s.fault.clone().unwrap_or_else(|| "no value".into()))
}

/// What changed from one control second to the next, as events
/// (module docs). The first second after a start has no `prev`: nothing.
#[must_use]
pub fn changes(prev: &Snapshot, now: &Snapshot) -> Vec<Change> {
    let mut out: Vec<Change> = Vec::new();
    // The pump: on with its speed and why, off with why.
    let (was, is) = (prev.pump.percent > 0, now.pump.percent > 0);
    if !was && is {
        let why = match now.control.anti_seize.as_str() {
            _ if now.manual.is_some() => "manual mode".to_owned(),
            "AntiSeize" => "anti-seize run".to_owned(),
            "Purge" => "purge at full speed".to_owned(),
            _ => delta_t(now),
        };
        out.push((
            Kind::Pump,
            Level::Info,
            format!("Pump on at {} % ({why})", now.pump.percent),
        ));
    } else if was && !is {
        let why = if now.inhibit {
            "inhibited".to_owned()
        } else if now.manual.is_some() {
            // Set to 0 % by hand.
            "manual mode".to_owned()
        } else if prev.manual.is_some() {
            // Manual mode ended and automatic doesn't want the pump.
            "manual mode ended".to_owned()
        } else if now.control.store_max_reached {
            "store maximum reached".to_owned()
        } else if !now.interventions.is_empty() {
            format!("supervisor: {}", now.interventions.join(", "))
        } else {
            delta_t(now)
        };
        out.push((Kind::Pump, Level::Info, format!("Pump off ({why})")));
    }
    // Alarms raised and cleared (sensor faults of S1–S5 and the store
    // maximum are among them, in the overview's words).
    let (raised, cleared) = added_and_gone(&prev.alarms, &now.alarms);
    for a in raised {
        let level = if a == "store maximum reached" {
            Level::Info
        } else {
            Level::Alarm
        };
        out.push((Kind::Alarm, level, format!("Alarm: {a}")));
    }
    for a in cleared {
        out.push((Kind::Alarm, Level::Info, format!("Cleared: {a}")));
    }
    if !prev.inhibit && now.inhibit {
        out.push((
            Kind::Alarm,
            Level::Alarm,
            "The pump is inhibited by the plausibility checks until acknowledged".into(),
        ));
    } else if prev.inhibit && !now.inhibit {
        out.push((
            Kind::Alarm,
            Level::Info,
            "The pump inhibit is released".into(),
        ));
    }
    // Supervisor interventions.
    let (started, ended) = added_and_gone(&prev.interventions, &now.interventions);
    for i in started {
        out.push((Kind::Safety, Level::Warning, format!("Safety: {i}")));
    }
    for i in ended {
        out.push((Kind::Safety, Level::Info, format!("Safety ended: {i}")));
    }
    // The measured-only sensors (S1–S5 come with the alarms).
    for (p, n) in prev.extra.iter().zip(&now.extra) {
        match (fault(p), fault(n)) {
            (None, Some(f)) => out.push((
                Kind::Sensor,
                Level::Warning,
                format!("{} ({}): {f}", n.label, n.role),
            )),
            (Some(_), None) if n.configured => out.push((
                Kind::Sensor,
                Level::Info,
                format!("{} ({}) reads again", n.label, n.role),
            )),
            _ => {}
        }
    }
    // The daemon's own problems (watchdog, clock, metrics).
    let (new, solved) = added_and_gone(&prev.problems, &now.problems);
    for p in new {
        out.push((Kind::System, Level::Warning, p.to_owned()));
    }
    for p in solved {
        out.push((Kind::System, Level::Info, format!("Solved: {p}")));
    }
    // A new settings revision in use.
    if prev.settings != now.settings {
        out.push((
            Kind::Settings,
            Level::Info,
            format!("Settings: {} in use", now.settings),
        ));
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("costos-events-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    /// Kept in the file and read back after a restart, numbering on; a
    /// damaged line is skipped and said.
    #[test]
    fn kept_across_a_restart() {
        let d = dir("file");
        let (mut log, w) = EventLog::open(&d);
        assert!(w.is_none() && log.is_empty());
        log.push(1000, Kind::Pump, Level::Info, "Pump on").unwrap();
        log.push(2000, Kind::Alarm, Level::Alarm, "Alarm: x")
            .unwrap();
        // A power cut in the middle of a line.
        let mut f = OpenOptions::new().append(true).open(d.join(FILE)).unwrap();
        write!(f, "{{\"seq\":3,\"t_").unwrap();
        drop(f);
        let (mut back, w) = EventLog::open(&d);
        assert!(w.unwrap().contains("1 damaged"));
        assert_eq!(back.len(), 2);
        back.push(3000, Kind::System, Level::Info, "started")
            .unwrap();
        let p = back.page(None, None, 10);
        assert_eq!(p[0].seq, 3, "numbering goes on");
        assert_eq!(p[2].text, "Pump on");
        fs::remove_dir_all(&d).unwrap();
    }

    /// The file is rewritten with the newest events at twice the capacity.
    #[test]
    fn the_file_stays_bounded() {
        let d = dir("bound");
        let (mut log, _) = EventLog::open(&d);
        log.capacity = 10;
        for i in 0..25 {
            log.push(i, Kind::Pump, Level::Info, format!("e{i}"))
                .unwrap();
        }
        let lines = fs::read_to_string(d.join(FILE)).unwrap().lines().count();
        assert!(lines < 20, "{lines}");
        assert_eq!(log.len(), 10);
        assert_eq!(log.page(None, None, 1)[0].text, "e24");
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn pages_filters_and_since() {
        let mut log = EventLog::memory(100);
        for i in 0..10 {
            let kind = if i % 2 == 0 { Kind::Pump } else { Kind::Alarm };
            log.push(i, kind, Level::Info, format!("e{i}")).unwrap();
        }
        let p = log.page(Some(Kind::Alarm), None, 3);
        assert_eq!(
            p.iter().map(|e| e.text.as_str()).collect::<Vec<_>>(),
            ["e9", "e7", "e5"]
        );
        let older = log.page(Some(Kind::Alarm), Some(p[2].seq), 10);
        assert_eq!(older.len(), 2);
        let s = log.since(8, 10);
        assert_eq!(s.iter().map(|e| e.seq).collect::<Vec<_>>(), [9, 10]);
        assert_eq!(Kind::from_name("shadow"), Some(Kind::Shadow));
        assert_eq!(Kind::from_name("x"), None);
    }

    /// The pump starting and stopping, an alarm raised and cleared, an
    /// intervention, a measured-only sensor, a new revision.
    #[test]
    fn changes_between_seconds() {
        let mut a = Snapshot::example();
        a.pump.percent = 0;
        a.alarms.clear();
        a.interventions.clear();
        let mut b = a.clone();
        assert!(changes(&a, &b).is_empty(), "nothing changed");
        b.pump.percent = 42;
        let c = changes(&a, &b);
        assert_eq!(c.len(), 1);
        assert!(c[0].2.starts_with("Pump on at 42 % (ΔT"), "{c:?}");

        let mut off = b.clone();
        off.pump.percent = 0;
        off.control.store_max_reached = true;
        off.alarms.push("store maximum reached".into());
        let c = changes(&b, &off);
        assert_eq!(c[0].2, "Pump off (store maximum reached)");
        assert_eq!(
            c[1],
            (
                Kind::Alarm,
                Level::Info,
                "Alarm: store maximum reached".into()
            )
        );

        let mut bad = a.clone();
        bad.alarms.push("no circulation".into());
        bad.inhibit = true;
        bad.interventions.push("collector emergency".into());
        bad.extra[0].celsius = None;
        bad.extra[0].fault = Some("Stale".into());
        bad.settings = "revision 2 (x, alex)".into();
        let c = changes(&a, &bad);
        let kinds: Vec<Kind> = c.iter().map(|x| x.0).collect();
        assert_eq!(
            kinds,
            [
                Kind::Alarm,
                Kind::Alarm,
                Kind::Safety,
                Kind::Sensor,
                Kind::Settings
            ]
        );
        assert_eq!(c[0].1, Level::Alarm);
        assert!(c[3].2.contains("S6") && c[3].2.contains("Stale"));
        let back = changes(&bad, &a);
        assert!(back.iter().any(|x| x.2 == "Cleared: no circulation"));
        assert!(back.iter().any(|x| x.2 == "The pump inhibit is released"));
        assert!(
            back.iter()
                .any(|x| x.2.starts_with("S6 (to store) reads again"))
        );
    }
}
