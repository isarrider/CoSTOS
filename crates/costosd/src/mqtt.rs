//! MQTT: CoSTOS's values on a broker, with Home Assistant discovery
//! (ARCHITECTURE 6.4; the settings `costos_config::mqtt`, the messages
//! `costos_web::mqtt`).
//!
//! **Off until switched on.** The thread starts with the daemon, but it
//! connects to nothing while the settings' `mqtt.enabled` is false (the
//! default). A new revision is taken from the next second: switched on, it
//! connects; changed, it disconnects and connects with the new values;
//! switched off, it says `offline` and disconnects.
//!
//! **Never in the control loop's way.** A thread of its own, reading the
//! web interface's latest snapshot once a second; the connection lives in
//! a second thread (rumqttc's event loop), so a slow or absent broker only
//! ever delays MQTT. Nothing is queued while the broker is away: the state
//! is a current value, and the next one replaces it.
//!
//! | When | What is published (all retained) |
//! |---|---|
//! | connected | `<t>/status` = `online`; the discovery configs (if on) |
//! | every `every_s` seconds | `<t>/state` |
//! | the pump starts or stops, an alarm, the inhibit or an intervention changes | `<t>/state` at once |
//! | the set of configured sensors changes | the discovery configs again |
//! | switched off, changed, or a clean stop | `<t>/status` = `offline`, then disconnect |
//! | CoSTOS dies, the network breaks | the broker sends the last will, `<t>/status` = `offline` |
//!
//! Logged: connecting, connected, refused (with the broker's reason in
//! words), lost (once per outage, not every retry). Retries: 1 s doubling
//! to 60 s.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use costos_config::mqtt::Mqtt as Cfg;
use costos_web::Snapshot;
use costos_web::mqtt as msg;
use rumqttc::{
    Client, ConnectReturnCode, ConnectionError, Event, LastWill, MqttOptions, Packet, QoS,
};

/// The version in the device's `sw_version` in Home Assistant.
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Longest pause between two connection attempts.
const MAX_BACKOFF: Duration = Duration::from_secs(60);

/// How the publishing stands, for Settings → Diagnostics (`crate::diag`).
/// Shared between the MQTT thread (writes) and the control loop (reads a
/// copy every few seconds; the lock is held only to copy).
#[derive(Clone, Debug, Default)]
pub struct Status {
    /// Switched on in the settings in use.
    pub enabled: bool,
    /// `host:port` of the broker.
    pub broker: String,
    /// Connected since (none: not connected).
    pub connected_since: Option<Instant>,
    /// The last refusal or loss, in words, and since when it is down
    /// (cleared at the next connect).
    pub down: Option<(String, Instant)>,
    /// Messages handed to the client since the start.
    pub published: u64,
    /// Messages dropped since the start because the client's queue was
    /// full (a slow or stuck broker).
    pub dropped: u64,
}

/// The shared [`Status`].
type SharedStatus = Arc<Mutex<Status>>;

/// Changes the shared status under its lock (a poisoned lock still holds
/// a valid status: keep using it).
fn update(st: &SharedStatus, f: impl FnOnce(&mut Status)) {
    f(&mut st.lock().unwrap_or_else(PoisonError::into_inner));
}

/// What the connection thread reports.
#[derive(Debug)]
enum Conn {
    /// The broker accepted the login.
    Up,
    /// Refused or lost, in words.
    Down(String),
}

/// One connection with one set of settings.
struct Session {
    client: Client,
    events: Receiver<Conn>,
    stop: Arc<AtomicBool>,
    poll: Option<JoinHandle<()>>,
    connected: bool,
    /// Logged that it is down (once per outage).
    told_down: bool,
    last_state: Option<Instant>,
    last_trigger: Option<(bool, Vec<String>, bool, Vec<String>)>,
    /// The configured sensors the discovery was sent for (`None`: not yet
    /// sent on this connection).
    discovered: Option<Vec<bool>>,
    /// For the Diagnostics page.
    status: SharedStatus,
}

/// The configured-sensor flags of a second (discovery changes with them).
fn configured(s: &Snapshot) -> Vec<bool> {
    s.sensors
        .iter()
        .chain(s.extra.iter())
        .map(|x| x.configured)
        .collect()
}

/// rumqttc's refusal in the words of the connection test.
fn words(e: &ConnectionError) -> String {
    match e {
        ConnectionError::ConnectionRefused(code) => {
            let n = match code {
                ConnectReturnCode::Success => 0,
                ConnectReturnCode::RefusedProtocolVersion => 1,
                ConnectReturnCode::BadClientId => 2,
                ConnectReturnCode::ServiceUnavailable => 3,
                ConnectReturnCode::BadUserNamePassword => 4,
                ConnectReturnCode::NotAuthorized => 5,
            };
            msg::connack_words(n).to_owned()
        }
        e => e.to_string(),
    }
}

impl Session {
    /// Starts connecting (the result comes as a [`Conn`] event).
    fn open(cfg: &Cfg, password: Option<String>, status: SharedStatus) -> Self {
        let mut o = MqttOptions::new(cfg.client_id.clone(), cfg.host.clone(), cfg.port);
        o.set_keep_alive(Duration::from_secs(30));
        o.set_clean_session(true);
        // The broker says "offline" for us if we vanish (a crash, a cut
        // network); retained, so Home Assistant sees it after its restart.
        o.set_last_will(LastWill::new(
            msg::status_topic(cfg),
            "offline",
            QoS::AtLeastOnce,
            true,
        ));
        if !cfg.user.is_empty() {
            o.set_credentials(cfg.user.clone(), password.unwrap_or_default());
        }
        let (client, mut connection) = Client::new(o, 256);
        let (tx, events) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let st = Arc::clone(&stop);
        let poll = thread::Builder::new()
            .name("costos-mqtt-conn".into())
            .spawn(move || {
                let mut backoff = Duration::from_secs(1);
                while !st.load(Ordering::Relaxed) {
                    // Short waits, so a stop is seen within half a second.
                    let ev = match connection.recv_timeout(Duration::from_millis(500)) {
                        Ok(ev) => ev,
                        Err(rumqttc::RecvTimeoutError::Timeout) => continue,
                        // Every client handle dropped: the session is over.
                        Err(rumqttc::RecvTimeoutError::Disconnected) => break,
                    };
                    match ev {
                        Ok(Event::Incoming(Packet::ConnAck(_))) => {
                            backoff = Duration::from_secs(1);
                            let _ = tx.send(Conn::Up);
                        }
                        Ok(_) => {}
                        Err(e) => {
                            let _ = tx.send(Conn::Down(words(&e)));
                            // The event loop reconnects on its next poll:
                            // wait first, in steps, so a stop still ends it.
                            let start = Instant::now();
                            while start.elapsed() < backoff && !st.load(Ordering::Relaxed) {
                                thread::sleep(Duration::from_millis(100));
                            }
                            backoff = backoff.saturating_mul(2).min(MAX_BACKOFF);
                        }
                    }
                }
            })
            .ok();
        Self {
            client,
            events,
            stop,
            poll,
            connected: false,
            told_down: false,
            last_state: None,
            last_trigger: None,
            discovered: None,
            status,
        }
    }

    /// One look per second: the connection's news, then what is due.
    fn tick(&mut self, cfg: &Cfg, snap: Option<&Snapshot>) {
        while let Ok(ev) = self.events.try_recv() {
            match ev {
                Conn::Up => {
                    log_notice!("mqtt: connected to {}:{}", cfg.host, cfg.port);
                    self.connected = true;
                    self.told_down = false;
                    self.discovered = None;
                    self.last_state = None;
                    update(&self.status, |s| {
                        s.connected_since = Some(Instant::now());
                        s.down = None;
                    });
                    self.publish(&msg::status_topic(cfg), "online".into());
                }
                Conn::Down(why) => {
                    if self.connected || !self.told_down {
                        log_warn!(
                            "mqtt: {}:{}: {why} (trying again, up to every {} s)",
                            cfg.host,
                            cfg.port,
                            MAX_BACKOFF.as_secs()
                        );
                    }
                    self.connected = false;
                    self.told_down = true;
                    update(&self.status, |s| {
                        s.connected_since = None;
                        // Since the first failure of this outage.
                        let since = s.down.as_ref().map_or_else(Instant::now, |d| d.1);
                        s.down = Some((why, since));
                    });
                }
            }
        }
        let (true, Some(s)) = (self.connected, snap) else {
            return;
        };
        let conf = configured(s);
        if cfg.discovery && self.discovered.as_ref() != Some(&conf) {
            for (topic, payload) in msg::discovery(cfg, s, VERSION) {
                self.publish(&topic, payload);
            }
            self.discovered = Some(conf);
        }
        let trig = msg::trigger(s);
        let due = self
            .last_state
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(u64::from(cfg.every_s)));
        if due || self.last_trigger.as_ref() != Some(&trig) {
            self.publish(&msg::state_topic(cfg), msg::state(s));
            self.last_state = Some(Instant::now());
            self.last_trigger = Some(trig);
        }
    }

    /// Queues one retained message (QoS 0: a lost one is replaced by the
    /// next). A full queue (the broker is slow) drops it.
    fn publish(&self, topic: &str, payload: String) {
        let ok = self
            .client
            .try_publish(topic, QoS::AtMostOnce, true, payload)
            .is_ok();
        update(&self.status, |s| {
            if ok {
                s.published = s.published.saturating_add(1);
            } else {
                s.dropped = s.dropped.saturating_add(1);
            }
        });
    }

    /// `offline`, then disconnect; ends the connection thread.
    fn close(mut self, cfg: &Cfg) {
        if self.connected {
            // QoS 1 so the broker has it before the disconnect.
            let _ =
                self.client
                    .try_publish(msg::status_topic(cfg), QoS::AtLeastOnce, true, "offline");
            // A moment for the event loop to send it.
            thread::sleep(Duration::from_millis(500));
        }
        let _ = self.client.disconnect();
        thread::sleep(Duration::from_millis(100));
        self.stop.store(true, Ordering::Relaxed);
        drop(self.client);
        if let Some(t) = self.poll.take() {
            let _ = t.join();
        }
    }
}

/// Messages to the MQTT thread.
enum Msg {
    Config(Cfg),
    Stop,
}

/// The running MQTT thread.
pub struct Mqtt {
    tx: Sender<Msg>,
    thread: Option<JoinHandle<()>>,
    status: SharedStatus,
}

impl Mqtt {
    /// Starts the thread with the settings in use; `latest` gives the
    /// newest snapshot; the password is read from the state directory at
    /// every (re)connection.
    pub fn start(
        cfg: Cfg,
        latest: impl Fn() -> Option<Arc<Snapshot>> + Send + 'static,
        state_dir: PathBuf,
    ) -> Self {
        let (tx, rx) = mpsc::channel::<Msg>();
        let status: SharedStatus = Arc::new(Mutex::new(Status::default()));
        let shared = Arc::clone(&status);
        let thread = thread::Builder::new()
            .name("costos-mqtt".into())
            .spawn(move || {
                let mut cfg = cfg;
                let mut session: Option<Session> = None;
                loop {
                    // What the settings say, for the Diagnostics page.
                    update(&shared, |s| {
                        s.enabled = cfg.enabled;
                        s.broker = format!("{}:{}", cfg.host, cfg.port);
                        if !cfg.enabled {
                            s.connected_since = None;
                            s.down = None;
                        }
                    });
                    match rx.recv_timeout(Duration::from_secs(1)) {
                        Ok(Msg::Config(c)) => {
                            if c != cfg {
                                if let Some(s) = session.take() {
                                    log_notice!("mqtt: settings changed, disconnecting");
                                    s.close(&cfg);
                                }
                                update(&shared, |s| {
                                    s.connected_since = None;
                                    s.down = None;
                                });
                                cfg = c;
                            }
                        }
                        Ok(Msg::Stop) | Err(RecvTimeoutError::Disconnected) => {
                            if let Some(s) = session.take() {
                                s.close(&cfg);
                            }
                            return;
                        }
                        Err(RecvTimeoutError::Timeout) => {}
                    }
                    if cfg.enabled && session.is_none() {
                        log_notice!("mqtt: connecting to {}:{}", cfg.host, cfg.port);
                        let pw = costos_config::installation::read_secret(
                            &state_dir,
                            costos_config::mqtt::PASSWORD_FILE,
                        )
                        .ok()
                        .flatten();
                        session = Some(Session::open(&cfg, pw, Arc::clone(&shared)));
                    }
                    if let Some(s) = session.as_mut() {
                        let snap = latest();
                        s.tick(&cfg, snap.as_deref());
                    }
                }
            })
            .ok();
        Self { tx, thread, status }
    }

    /// A copy of how the publishing stands (Settings → Diagnostics).
    #[must_use]
    pub fn status(&self) -> Status {
        self.status
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// A new revision's section (taken within a second).
    pub fn configure(&self, cfg: Cfg) {
        let _ = self.tx.send(Msg::Config(cfg));
    }

    /// `offline`, disconnect, end the thread (about a second at most).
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
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;
    use std::sync::Mutex;

    /// A broker just good enough: CONNACK for CONNECT, PINGRESP for
    /// PINGREQ, PUBACK for a QoS 1 PUBLISH, and every PUBLISH recorded as
    /// (topic, payload, retained).
    type Got = Arc<Mutex<Vec<(String, String, bool)>>>;
    fn broker() -> (u16, Got) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let got: Got = Arc::new(Mutex::new(Vec::new()));
        let g = Arc::clone(&got);
        thread::spawn(move || {
            for c in l.incoming() {
                let Ok(mut c) = c else { return };
                let g = Arc::clone(&g);
                thread::spawn(move || {
                    let read = |n: usize, c: &mut std::net::TcpStream| -> Option<Vec<u8>> {
                        let mut b = vec![0; n];
                        c.read_exact(&mut b).ok().map(|()| b)
                    };
                    loop {
                        let Some(h) = read(1, &mut c) else { return };
                        // Remaining length (variable).
                        let (mut len, mut mul) = (0_usize, 1_usize);
                        loop {
                            let Some(b) = read(1, &mut c) else { return };
                            len += usize::from(b[0] & 0x7f) * mul;
                            mul *= 128;
                            if b[0] & 0x80 == 0 {
                                break;
                            }
                        }
                        let Some(body) = read(len, &mut c) else {
                            return;
                        };
                        match h[0] >> 4 {
                            1 => {
                                let _ = c.write_all(&[0x20, 2, 0, 0]);
                            }
                            3 => {
                                let qos = (h[0] >> 1) & 3;
                                let tl = usize::from(u16::from_be_bytes([body[0], body[1]]));
                                let topic = String::from_utf8_lossy(&body[2..2 + tl]).into_owned();
                                let mut at = 2 + tl;
                                if qos > 0 {
                                    let _ = c.write_all(&[0x40, 2, body[at], body[at + 1]]);
                                    at += 2;
                                }
                                let payload = String::from_utf8_lossy(&body[at..]).into_owned();
                                g.lock().unwrap().push((topic, payload, h[0] & 1 == 1));
                            }
                            12 => {
                                let _ = c.write_all(&[0xd0, 0]);
                            }
                            14 => return,
                            _ => {}
                        }
                    }
                });
            }
        });
        (port, got)
    }

    fn wait_for(got: &Got, what: impl Fn(&[(String, String, bool)]) -> bool) -> bool {
        for _ in 0..100 {
            if what(&got.lock().unwrap()) {
                return true;
            }
            thread::sleep(Duration::from_millis(50));
        }
        false
    }

    /// Off: nothing connects. Switched on (a new revision): online,
    /// discovery, the state, all retained. A pump start goes out at once.
    /// A stop says offline.
    #[test]
    fn off_then_on_publishes_and_says_goodbye() {
        let (port, got) = broker();
        let snap = Arc::new(Mutex::new(Arc::new(Snapshot::example())));
        let s2 = Arc::clone(&snap);
        let dir = std::env::temp_dir().join(format!("costosd-mqtt-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let off = Cfg {
            host: "127.0.0.1".into(),
            port,
            every_s: 3600,
            ..Cfg::default()
        };
        let m = Mqtt::start(
            off.clone(),
            move || Some(Arc::clone(&s2.lock().unwrap())),
            dir.clone(),
        );
        thread::sleep(Duration::from_millis(1500));
        assert!(got.lock().unwrap().is_empty(), "off: nothing published");
        assert!(!m.status().enabled && m.status().published == 0);

        m.configure(Cfg {
            enabled: true,
            ..off
        });
        assert!(
            wait_for(&got, |g| g.iter().any(|(t, _, _)| t == "costos/state")),
            "{:?}",
            got.lock().unwrap()
        );
        {
            let g = got.lock().unwrap();
            assert_eq!(g[0], ("costos/status".into(), "online".into(), true));
            assert!(
                g.iter()
                    .any(|(t, p, r)| t == "homeassistant/sensor/costos/s1/config"
                        && p.contains("\"unique_id\":\"costos_s1\"")
                        && *r)
            );
            assert!(g.iter().all(|(_, _, r)| *r), "all retained");
        }
        let states =
            |g: &[(String, String, bool)]| g.iter().filter(|(t, _, _)| t == "costos/state").count();
        let before = states(&got.lock().unwrap());
        // The pump starts: a state at once, long before every_s.
        {
            let mut s = (**snap.lock().unwrap()).clone();
            s.pump.percent = if s.pump.percent > 0 { 0 } else { 40 };
            *snap.lock().unwrap() = Arc::new(s);
        }
        assert!(
            wait_for(&got, |g| states(g) > before),
            "a pump change goes out at once"
        );
        let st = m.status();
        assert!(st.enabled && st.connected_since.is_some() && st.down.is_none());
        assert!(st.published > 3 && st.dropped == 0, "{st:?}");

        m.stop();
        assert!(wait_for(&got, |g| g
            .last()
            .is_some_and(|(t, p, r)| t == "costos/status"
                && p == "offline"
                && *r)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Nobody listening: the thread keeps trying in the background and a
    /// stop still ends it within about a second (the control loop's stop
    /// must never wait for a broker).
    #[test]
    fn no_broker_stop_is_quick() {
        let free = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let dir = std::env::temp_dir().join(format!("costosd-mqtt2-{}", std::process::id()));
        let m = Mqtt::start(
            Cfg {
                enabled: true,
                host: "127.0.0.1".into(),
                port: free,
                ..Cfg::default()
            },
            || None,
            dir,
        );
        thread::sleep(Duration::from_secs(3));
        let st = m.status();
        assert!(st.enabled && st.connected_since.is_none(), "{st:?}");
        assert!(st.down.is_some(), "the refusal is kept for the page");
        let t = Instant::now();
        m.stop();
        assert!(
            t.elapsed() < Duration::from_secs(3),
            "stop took {:?}",
            t.elapsed()
        );
    }
}
