//! Alarm mails, the deciding side (ARCHITECTURE 6.7): which events from
//! the event log go out, when, and in how many mails.
//!
//! **Never in the way of the control.** The web interface hands every new
//! event to this thread through a channel (`Web::subscribe`), which never
//! waits; the thread collects, waits, composes and sends (with
//! `costos_web::mail::send`). A slow or dead mail server only delays the
//! mails.
//!
//! **What goes out** ([`wanted`]): alarms and warnings of the kinds the
//! settings switch on (alarms and sensor faults, safety interventions,
//! CoSTOS itself), and, if `cleared` is on, the matching "it's over"
//! events (cleared, ended, solved, reads again, the inhibit released, an
//! acknowledgement). Never the pump going on and off, shadow differences,
//! settings changes or users, and not the store maximum (a full store on a
//! sunny day is normal, not an alarm).
//!
//! **No floods** ([`Batch`]): the first wanted event opens a batch; it is
//! sent [`COLLECT`] later (so what happens together comes in one mail),
//! and never sooner than `gap_min` after the previous mail. Everything in
//! between joins the batch. A flapping sensor therefore gives one mail per
//! gap, listing what happened. A mail that can't be sent stays and is
//! tried again every [`RETRY`]; after [`GIVE_UP`] of failures the batch is
//! dropped with a log line.
//!
//! **Settings apply live**: a new revision's mail section reaches the
//! thread with [`Mailer::configure`]; switched off, pending events are
//! dropped.

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use costos_config::mail::Mail;
use costos_web::events::{Event, Kind, Level};
use costos_web::snapshot::Snapshot;

/// Events that arrive together are collected this long before the mail.
pub const COLLECT: Duration = Duration::from_secs(30);
/// After a failed send, the next try.
pub const RETRY: Duration = Duration::from_secs(300);
/// A batch that couldn't be sent for this long is dropped.
pub const GIVE_UP: Duration = Duration::from_secs(6 * 3600);
/// At most this many events in one mail (the newest are kept).
pub const MAX_EVENTS: usize = 100;

/// Whether `e` goes out with the settings `m` (module docs).
#[must_use]
pub fn wanted(e: &Event, m: &Mail) -> bool {
    let kind_on = match e.kind {
        Kind::Alarm | Kind::Sensor => m.alarms,
        Kind::Safety => m.safety,
        Kind::System => m.system,
        Kind::Pump | Kind::Shadow | Kind::Settings | Kind::Users => false,
    };
    if !m.enabled || !kind_on {
        return false;
    }
    match e.level {
        Level::Alarm | Level::Warning => true,
        Level::Info => m.cleared && is_clear(&e.text),
    }
}

/// An event that says something reported is over.
fn is_clear(text: &str) -> bool {
    text.starts_with("Cleared:") && text != "Cleared: store maximum reached"
        || text.starts_with("Safety ended:")
        || text.starts_with("Solved:")
        || text.contains("reads again")
        || text.starts_with("The pump inhibit is released")
        || text.starts_with("Alarms acknowledged")
}

/// The batch waiting to be sent, and when the last mail went (module
/// docs). Pure: time comes in as an argument, so the tests can run it.
#[derive(Debug, Default)]
pub struct Batch {
    pending: Vec<Event>,
    opened: Option<Instant>,
    last_sent: Option<Instant>,
    failing_since: Option<Instant>,
    next_try: Option<Instant>,
}

impl Batch {
    /// Adds a wanted event.
    pub fn add(&mut self, e: Event, now: Instant) {
        if self.pending.is_empty() {
            self.opened = Some(now);
        }
        self.pending.push(e);
        if self.pending.len() > MAX_EVENTS {
            self.pending.remove(0);
        }
    }

    /// Drops everything waiting (mails switched off).
    pub fn clear(&mut self) {
        self.pending.clear();
        self.opened = None;
        self.failing_since = None;
        self.next_try = None;
    }

    /// The events to send now, if it is time (`gap`: the settings' minimum
    /// time between mails). Left in the batch until [`Batch::sent`] or
    /// [`Batch::failed`].
    #[must_use]
    pub fn due(&self, now: Instant, gap: Duration) -> Option<&[Event]> {
        let opened = self.opened?;
        let collected = now.saturating_duration_since(opened) >= COLLECT;
        let gap_over = self
            .last_sent
            .is_none_or(|t| now.saturating_duration_since(t) >= gap);
        let retry_ok = self.next_try.is_none_or(|t| now >= t);
        (collected && gap_over && retry_ok && !self.pending.is_empty())
            .then_some(self.pending.as_slice())
    }

    /// The mail went out.
    pub fn sent(&mut self, now: Instant) {
        self.pending.clear();
        self.opened = None;
        self.last_sent = Some(now);
        self.failing_since = None;
        self.next_try = None;
    }

    /// It didn't. Returns true when the batch was given up.
    pub fn failed(&mut self, now: Instant) -> bool {
        let since = *self.failing_since.get_or_insert(now);
        if now.saturating_duration_since(since) >= GIVE_UP {
            self.clear();
            return true;
        }
        self.next_try = Some(now.checked_add(RETRY).unwrap_or(now));
        false
    }

    /// When the thread should look again (for its wait).
    #[must_use]
    pub fn wake(&self, now: Instant, gap: Duration) -> Duration {
        let Some(opened) = self.opened else {
            return Duration::from_secs(3600);
        };
        let mut at = opened.checked_add(COLLECT).unwrap_or(opened);
        if let Some(t) = self.last_sent {
            at = at.max(t.checked_add(gap).unwrap_or(t));
        }
        if let Some(t) = self.next_try {
            at = at.max(t);
        }
        at.saturating_duration_since(now)
            .max(Duration::from_secs(1))
    }
}

/// An event's Unix ms in the display settings' zone, with its
/// abbreviation (`2026-12-22 01:14:05 CET`): a mail has no browser to
/// convert it, and the abbreviation says which zone it is.
fn local_time(t_ms: i64, zone: &jiff::tz::TimeZone) -> String {
    jiff::Timestamp::from_millisecond(t_ms).map_or_else(
        |_| "????-??-?? ??:??:??".to_owned(),
        |ts| {
            ts.to_zoned_datetime(zone.clone())
                .strftime("%Y-%m-%d %H:%M:%S %Z")
                .to_string()
        },
    )
}

/// Subject and text of one mail for `events` (oldest first), with the
/// current values from `now` and the link.
#[must_use]
pub fn compose(
    events: &[Event],
    now: Option<&Snapshot>,
    link: &str,
    zone: &jiff::tz::TimeZone,
) -> (String, String) {
    // The subject: the first thing that needs a person, else the first.
    let first = events
        .iter()
        .find(|e| e.level > Level::Info)
        .or_else(|| events.first());
    let all_clear = events.iter().all(|e| e.level == Level::Info);
    let mut subject = match first {
        Some(e) if all_clear => format!("CoSTOS: over again: {}", e.text),
        Some(e) => format!("CoSTOS: {}", e.text),
        None => "CoSTOS".to_owned(),
    };
    if events.len() > 1 {
        subject.push_str(&format!(" (+{} more)", events.len().saturating_sub(1)));
    }
    let mut body = String::from("What happened:\n\n");
    for e in events {
        let mark = match e.level {
            Level::Alarm => "ALARM  ",
            Level::Warning => "WARNING",
            Level::Info => "over   ",
        };
        body.push_str(&format!(
            "{}  {mark}  {}\n",
            local_time(e.t_ms, zone),
            e.text
        ));
    }
    if let Some(s) = now {
        body.push_str(&format!("\nNow ({}):\n\n", local_time(s.t_ms, zone)));
        for x in s
            .sensors
            .iter()
            .chain(s.extra.iter())
            .filter(|x| x.configured)
        {
            body.push_str(&format!(
                "  {:<4} {:<13} {}\n",
                x.label,
                x.role,
                costos_web::diagram::value_text(x)
            ));
        }
        body.push_str(&format!(
            "  pump {}\n",
            if s.pump.percent > 0 {
                format!("on, {} %", s.pump.percent)
            } else {
                "off".to_owned()
            }
        ));
        if s.inhibit {
            body.push_str("  the pump is INHIBITED until the alarms are acknowledged\n");
        }
        for a in &s.alarms {
            body.push_str(&format!("  alarm: {a}\n"));
        }
        for p in &s.problems {
            body.push_str(&format!("  problem: {p}\n"));
        }
    }
    if !link.is_empty() {
        body.push_str(&format!(
            "\nWeb interface: {link}\nEvents: {}events\n",
            if link.ends_with('/') {
                link.to_owned()
            } else {
                format!("{link}/")
            }
        ));
    }
    body.push_str("\nSent by CoSTOS. What to mail and how often: Settings -> Integrations.\n");
    (subject, body)
}

enum Msg {
    Config(Mail),
    /// The display settings' zone, for the times in the mails.
    Zone(jiff::tz::TimeZone),
    Stop,
}

/// The running mail thread.
pub struct Mailer {
    tx: Sender<Msg>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Mailer {
    /// Starts the thread: `events` from `Web::subscribe`, `latest` the
    /// current snapshot, the password read from the state directory at
    /// each send (so setting it on the web needs no restart).
    #[must_use]
    pub fn start(
        cfg: Mail,
        events: Receiver<Event>,
        latest: impl Fn() -> Option<Arc<Snapshot>> + Send + 'static,
        state_dir: std::path::PathBuf,
        zone: jiff::tz::TimeZone,
    ) -> Self {
        let (tx, rx) = mpsc::channel::<Msg>();
        let thread = std::thread::Builder::new()
            .name("costos-mail".into())
            .spawn(move || {
                let mut cfg = cfg;
                let mut zone = zone;
                let mut batch = Batch::default();
                loop {
                    let now = Instant::now();
                    let gap = Duration::from_secs(u64::from(cfg.gap_min).saturating_mul(60));
                    // Control messages first, then events, then the clock.
                    match rx.try_recv() {
                        Ok(Msg::Config(c)) => {
                            if !c.enabled && !batch.pending.is_empty() {
                                eprintln!(
                                    "mail: switched off, {} event(s) not sent",
                                    batch.pending.len()
                                );
                            }
                            if !c.enabled {
                                batch.clear();
                            }
                            cfg = c;
                            continue;
                        }
                        Ok(Msg::Zone(z)) => {
                            zone = z;
                            continue;
                        }
                        Ok(Msg::Stop) | Err(mpsc::TryRecvError::Disconnected) => return,
                        Err(mpsc::TryRecvError::Empty) => {}
                    }
                    if let Some(due) = batch.due(now, gap) {
                        let (subject, body) = compose(due, latest().as_deref(), &cfg.link, &zone);
                        let pw = costos_config::installation::read_secret(
                            &state_dir,
                            costos_config::mail::PASSWORD_FILE,
                        )
                        .ok()
                        .flatten();
                        match costos_web::mail::send(&cfg, pw.as_deref(), &subject, &body) {
                            Ok(()) => {
                                eprintln!("mail: sent \"{subject}\" to {}", cfg.to.join(", "));
                                batch.sent(Instant::now());
                            }
                            Err(e) => {
                                if batch.failed(Instant::now()) {
                                    log_warn!("mail: not sent for 6 h, dropped: {e}");
                                } else {
                                    log_warn!("mail: not sent, trying again in 5 min: {e}");
                                }
                            }
                        }
                        continue;
                    }
                    // Wait for an event, at most until the batch is due
                    // (and at least every second for the control messages).
                    let wait = batch.wake(now, gap).min(Duration::from_secs(1));
                    match events.recv_timeout(wait) {
                        Ok(e) => {
                            if wanted(&e, &cfg) {
                                batch.add(e, Instant::now());
                            }
                        }
                        Err(RecvTimeoutError::Timeout) => {}
                        // The web interface is gone (stopping): keep
                        // running for what is pending, then the Stop.
                        Err(RecvTimeoutError::Disconnected) => {
                            std::thread::sleep(wait);
                        }
                    }
                }
            })
            .ok();
        Self { tx, thread }
    }

    /// A new revision's mail section, from the next second on.
    pub fn configure(&self, cfg: Mail) {
        let _ = self.tx.send(Msg::Config(cfg));
    }

    /// A new revision's display zone (the times in the mails).
    pub fn set_zone(&self, zone: jiff::tz::TimeZone) {
        let _ = self.tx.send(Msg::Zone(zone));
    }

    /// Ends the thread (what is pending isn't sent: a stop shouldn't wait
    /// for a mail server).
    pub fn stop(mut self) {
        let _ = self.tx.send(Msg::Stop);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]
mod tests {
    use super::*;

    fn ev(seq: u64, kind: Kind, level: Level, text: &str) -> Event {
        Event {
            seq,
            t_ms: 1_765_699_200_000 + i64::try_from(seq).unwrap() * 1000,
            kind,
            level,
            text: text.into(),
        }
    }

    fn on() -> Mail {
        Mail {
            enabled: true,
            ..Mail::default()
        }
    }

    #[test]
    fn what_goes_out() {
        let m = on();
        assert!(wanted(
            &ev(1, Kind::Alarm, Level::Alarm, "Alarm: no circulation"),
            &m
        ));
        assert!(wanted(
            &ev(1, Kind::Alarm, Level::Info, "Cleared: no circulation"),
            &m
        ));
        assert!(wanted(
            &ev(1, Kind::Safety, Level::Warning, "Safety: x"),
            &m
        ));
        assert!(wanted(
            &ev(1, Kind::System, Level::Warning, "Watchdog …"),
            &m
        ));
        assert!(wanted(
            &ev(1, Kind::Sensor, Level::Info, "S6 (to store) reads again"),
            &m
        ));
        assert!(wanted(
            &ev(1, Kind::Alarm, Level::Info, "Alarms acknowledged by alex"),
            &m
        ));
        // Normal operation and notices: never.
        assert!(!wanted(
            &ev(1, Kind::Pump, Level::Info, "Pump on at 42 %"),
            &m
        ));
        assert!(!wanted(
            &ev(1, Kind::Alarm, Level::Info, "Alarm: store maximum reached"),
            &m
        ));
        assert!(!wanted(
            &ev(
                1,
                Kind::Alarm,
                Level::Info,
                "Cleared: store maximum reached"
            ),
            &m
        ));
        assert!(!wanted(
            &ev(1, Kind::System, Level::Info, "CoSTOS stopped"),
            &m
        ));
        assert!(!wanted(
            &ev(1, Kind::Settings, Level::Info, "Settings: revision 2"),
            &m
        ));
        // The switches.
        let mut m2 = on();
        m2.cleared = false;
        assert!(!wanted(
            &ev(1, Kind::Alarm, Level::Info, "Cleared: no circulation"),
            &m2
        ));
        m2.safety = false;
        assert!(!wanted(
            &ev(1, Kind::Safety, Level::Warning, "Safety: x"),
            &m2
        ));
        assert!(!wanted(
            &ev(1, Kind::Alarm, Level::Alarm, "Alarm: x"),
            &Mail::default()
        ));
    }

    /// Collected for 30 s, then at most one mail per gap; what comes in
    /// between joins the next one; a failure waits 5 min, then retries,
    /// and is given up after 6 h.
    #[test]
    fn batching() {
        let t0 = Instant::now();
        let s = |n: u64| t0 + Duration::from_secs(n);
        let gap = Duration::from_secs(15 * 60);
        let mut b = Batch::default();
        assert!(b.due(t0, gap).is_none());
        b.add(ev(1, Kind::Alarm, Level::Alarm, "a"), s(0));
        b.add(ev(2, Kind::Alarm, Level::Alarm, "b"), s(10));
        assert!(b.due(s(29), gap).is_none(), "still collecting");
        assert_eq!(b.due(s(30), gap).unwrap().len(), 2);
        b.sent(s(30));
        // A flapping sensor: ten raises and clears within the gap.
        for k in 0..20 {
            b.add(ev(3 + k, Kind::Alarm, Level::Alarm, "x"), s(60 + k * 30));
        }
        assert!(b.due(s(60 + 15 * 60 - 31), gap).is_none(), "the gap holds");
        assert_eq!(b.due(s(30 + 15 * 60), gap).unwrap().len(), 20, "one mail");
        assert!(!b.failed(s(930)));
        assert!(b.due(s(931), gap).is_none(), "waits 5 min");
        assert!(b.due(s(930 + 300), gap).is_some());
        assert!(b.failed(s(930 + 6 * 3600)), "given up");
        assert!(b.due(s(930 + 6 * 3600 + 3600), gap).is_none());
    }

    #[test]
    fn mail_text() {
        let zone = jiff::tz::TimeZone::get("Europe/Berlin").unwrap();
        let events = [
            ev(1, Kind::Alarm, Level::Alarm, "Alarm: no circulation"),
            ev(
                2,
                Kind::Alarm,
                Level::Alarm,
                "The pump is inhibited by the plausibility checks until acknowledged",
            ),
        ];
        let mut snap = Snapshot::example();
        snap.inhibit = true;
        let (subject, body) = compose(&events, Some(&snap), "http://costos.local:8080", &zone);
        assert_eq!(subject, "CoSTOS: Alarm: no circulation (+1 more)");
        assert!(
            body.contains("2025-12-14 09:00:01 CET  ALARM    Alarm: no circulation"),
            "{body}"
        );
        assert!(body.contains("S1   collector"));
        assert!(body.contains("INHIBITED"));
        assert!(body.contains("http://costos.local:8080/events"));
        let (subject, _) = compose(
            &[ev(3, Kind::Alarm, Level::Info, "Cleared: no circulation")],
            None,
            "",
            &zone,
        );
        assert_eq!(subject, "CoSTOS: over again: Cleared: no circulation");
    }

    /// The thread end to end, against a local SMTP server: two events
    /// within the collection time arrive as one mail.
    #[test]
    fn thread_sends_one_mail() {
        let (port, got) = costos_web::mail::fake_smtp::start();
        let cfg = Mail {
            enabled: true,
            server: "127.0.0.1".into(),
            port,
            security: costos_config::mail::Security::None,
            from: "costos@example.com".into(),
            to: vec!["alex@example.com".into()],
            ..Mail::default()
        };
        let (tx, rx) = mpsc::channel();
        let dir = std::env::temp_dir();
        let m = Mailer::start(cfg, rx, || None, dir, jiff::tz::TimeZone::UTC);
        tx.send(ev(1, Kind::Alarm, Level::Alarm, "Alarm: ΔT too high"))
            .unwrap();
        tx.send(ev(2, Kind::Pump, Level::Info, "Pump off")).unwrap();
        tx.send(ev(
            3,
            Kind::Safety,
            Level::Warning,
            "Safety: collector emergency",
        ))
        .unwrap();
        let (_, data) = got.recv_timeout(COLLECT + Duration::from_secs(10)).unwrap();
        assert!(data.contains("too high") && data.contains("collector emergency"));
        assert!(!data.contains("Pump off"));
        m.stop();
    }
}
