//! MQTT: CoSTOS's values on a broker, with Home Assistant discovery
//! (ARCHITECTURE 6.8; the settings `costos_config::mqtt`, the messages
//! `costos_web::mqtt`).
//!
//! **Off until switched on.** The thread starts with the daemon, but it
//! connects to nothing while the settings' `mqtt.enabled` is false (the
//! default). A new revision is taken from the next second: switched on, it
//! connects; changed, it disconnects and connects with the new values;
//! switched off, it says `offline` and disconnects.
//!
//! **Never in the control loop's way.** A thread of its own, reading the
//! web interface's latest snapshot once a second; connecting
//! happens in a second one, so a slow or absent broker only ever delays
//! MQTT. The protocol and TLS are `costos_web::mqtt_client`. Nothing is queued while the broker is away: the state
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
use costos_web::mqtt_client::Client;

/// The version in the device's `sw_version` in Home Assistant.
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// For each step of connecting (TCP, TLS, the broker's answer).
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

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
    /// Messages sent since the start.
    pub published: u64,
}

/// The shared [`Status`].
type SharedStatus = Arc<Mutex<Status>>;

/// Changes the shared status under its lock (a poisoned lock still holds
/// a valid status: keep using it).
fn update(st: &SharedStatus, f: impl FnOnce(&mut Status)) {
    f(&mut st.lock().unwrap_or_else(PoisonError::into_inner));
}

/// One attempt to connect, in a thread of its own.
struct Attempt {
    result: Receiver<Result<Client, String>>,
    /// Nobody wants it any more (stopped, or other settings).
    cancelled: Arc<AtomicBool>,
}

/// Where the connection stands.
enum Conn {
    /// Being made. A thread of its own: a name that doesn't resolve or a
    /// broker that doesn't answer takes seconds, and a stop must not wait.
    Connecting(Attempt),
    /// Accepted by the broker.
    Up(Client),
    /// The next attempt.
    Waiting(Instant),
}

/// One connection with one set of settings.
struct Session {
    conn: Conn,
    password: Option<String>,
    backoff: Duration,
    /// Logged that it is down (once per outage).
    told_down: bool,
    last_state: Option<Instant>,
    last_trigger: Option<msg::Trigger>,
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

/// Starts one attempt to connect.
fn connect(cfg: &Cfg, password: Option<String>) -> Attempt {
    let (tx, result) = mpsc::channel();
    let cancelled = Arc::new(AtomicBool::new(false));
    let (c, cfg) = (Arc::clone(&cancelled), cfg.clone());
    let spawned = thread::Builder::new()
        .name("costos-mqtt-conn".into())
        .spawn(move || {
            // The broker says "offline" for us if we vanish (a crash, a cut
            // network); retained, so Home Assistant sees it after its
            // restart.
            let will = msg::status_topic(&cfg);
            let r = Client::connect(
                &cfg,
                &cfg.client_id,
                password.as_deref(),
                Some((&will, "offline")),
                CONNECT_TIMEOUT,
            );
            if c.load(Ordering::Relaxed) {
                // Too late. A goodbye rather than a drop: the broker would
                // send the will, "offline", over the next session's
                // "online".
                if let Ok(client) = r {
                    client.close(None, Duration::ZERO);
                }
                return;
            }
            let _ = tx.send(r);
        });
    // No thread: the channel is closed, which counts as a failed attempt.
    drop(spawned);
    Attempt { result, cancelled }
}

impl Session {
    /// Starts connecting.
    fn open(cfg: &Cfg, password: Option<String>, status: SharedStatus) -> Self {
        Self {
            conn: Conn::Connecting(connect(cfg, password.clone())),
            password,
            backoff: Duration::from_secs(1),
            told_down: false,
            last_state: None,
            last_trigger: None,
            discovered: None,
            status,
        }
    }

    /// The broker accepted the login.
    fn up(&mut self, cfg: &Cfg, client: Client) {
        log_notice!(
            "mqtt: connected to {}:{}{}",
            cfg.host,
            cfg.port,
            if cfg.tls { ", encrypted" } else { "" }
        );
        self.conn = Conn::Up(client);
        self.backoff = Duration::from_secs(1);
        self.told_down = false;
        self.discovered = None;
        self.last_state = None;
        update(&self.status, |s| {
            s.connected_since = Some(Instant::now());
            s.down = None;
        });
        self.publish(cfg, &msg::status_topic(cfg), "online");
    }

    /// Refused or lost: said once per outage, tried again later.
    fn down(&mut self, cfg: &Cfg, why: String) {
        if !self.told_down {
            // The client's words start with the address already.
            let at = format!("{}:{}", cfg.host, cfg.port);
            let why = why
                .strip_prefix(&at)
                .map_or(why.as_str(), |w| w.trim_start_matches([':', ' ']));
            log_warn!(
                "mqtt: {at}: {why} (trying again, up to every {} s)",
                MAX_BACKOFF.as_secs()
            );
        }
        self.told_down = true;
        self.conn = Conn::Waiting(
            Instant::now()
                .checked_add(self.backoff)
                .unwrap_or_else(Instant::now),
        );
        self.backoff = self.backoff.saturating_mul(2).min(MAX_BACKOFF);
        update(&self.status, |s| {
            s.connected_since = None;
            // Since the first failure of this outage.
            let since = s.down.as_ref().map_or_else(Instant::now, |d| d.1);
            s.down = Some((why, since));
        });
    }

    /// One look per second: the connection's news, then what is due.
    fn tick(&mut self, cfg: &Cfg, snap: Option<&Snapshot>) {
        match &mut self.conn {
            Conn::Waiting(until) => {
                if Instant::now() >= *until {
                    self.conn = Conn::Connecting(connect(cfg, self.password.clone()));
                }
            }
            Conn::Connecting(a) => match a.result.try_recv() {
                Ok(Ok(client)) => self.up(cfg, client),
                Ok(Err(why)) => self.down(cfg, why),
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.down(cfg, "the connection attempt ended without a result".into());
                }
            },
            Conn::Up(client) => {
                if let Err(e) = client.poll() {
                    self.down(cfg, format!("connection lost: {e}"));
                }
            }
        }
        let (true, Some(s)) = (matches!(self.conn, Conn::Up(_)), snap) else {
            return;
        };
        let conf = configured(s);
        if cfg.discovery && self.discovered.as_ref() != Some(&conf) {
            for (topic, payload) in msg::discovery(cfg, s, VERSION) {
                self.publish(cfg, &topic, &payload);
            }
            self.discovered = Some(conf);
        }
        let trig = msg::trigger(s);
        let due = self
            .last_state
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(u64::from(cfg.every_s)));
        if due || self.last_trigger.as_ref() != Some(&trig) {
            self.publish(cfg, &msg::state_topic(cfg), &msg::state(s));
            self.last_state = Some(Instant::now());
            self.last_trigger = Some(trig);
        }
    }

    /// Sends one retained message (QoS 0: a lost one is replaced by the
    /// next). A failure is a lost connection.
    fn publish(&mut self, cfg: &Cfg, topic: &str, payload: &str) {
        let Conn::Up(client) = &mut self.conn else {
            return;
        };
        match client.publish(topic, payload) {
            Ok(()) => update(&self.status, |s| {
                s.published = s.published.saturating_add(1)
            }),
            Err(e) => self.down(cfg, format!("connection lost: {e}")),
        }
    }

    /// `offline`, then disconnect.
    fn close(self, cfg: &Cfg) {
        match self.conn {
            Conn::Up(client) => client.close(
                Some((&msg::status_topic(cfg), "offline")),
                Duration::from_secs(1),
            ),
            Conn::Connecting(a) => a.cancelled.store(true, Ordering::Relaxed),
            Conn::Waiting(_) => {}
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
        assert!(st.published > 3, "{st:?}");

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
