//! `costos-web`: the CoSTOS web interface (ARCHITECTURE 7).
//!
//! **Open to everyone** (looking needs no login, ARCHITECTURE 7.5):
//!
//! | Route | What |
//! |---|---|
//! | `GET /` | The overview page ([`page`]): banners, system diagram ([`diagram`]), pump, control, shadow comparison, counters |
//! | `GET /history` | Charts of the in-memory history (`assets/history.js`): temperatures, pump speed, heat output on one time axis, alarm periods shaded |
//! | `GET /live` | Server-Sent Events: event `live` with the rendered `#live` fragment after every control second; htmx swaps it in |
//! | `GET /events` | The event log ([`events`]): pump, alarms, safety, sensors, shadow differences, settings, the daemon, users; newest first, `?kind=alarm`, `?before=SEQ` for older |
//! | `GET /api/events` | The same as JSON, oldest first: `?since=SEQ` (the last one seen; default 0 = all kept) and `&limit=N` (default 500, at most 5000) |
//! | `GET /api/status` | The latest [`Snapshot`] as JSON (with the 1-Wire probes on the HAT), for scripts and Home Assistant |
//! | `GET /api/history/long` | the long history from VictoriaMetrics ([`vmhistory`], read only): `?seconds=N` (the last N seconds of the wall clock, 1 h … 400 days; default 90 days) and `&points=N`. The same JSON as `/api/history` (`kept_seconds` and `memory_bytes` 0); 404 without a metrics address, 502 when VictoriaMetrics fails. Answers are reused for 5 min |
//! | `GET /api/history` | CoSTOS's own short-term history ([`history`]), averaged down: `?seconds=3600` (the last hour; default: all kept) or `?from=MS&to=MS` (Unix ms), and `&points=N` (default 720, at most 5000). Columnar JSON |
//! | `GET /api/settings` | The settings in use as JSON (the settings document; no secrets are in it). **Needs an API token** ([`tokens`]) |
//! | `GET /api/diagnostics` | What Settings → Diagnostics shows ([`diagnostics`]) as JSON: groups of rows with name, value and rating. **Needs an API token**; 503 before the daemon's first collection |
//! | `POST /api/alarms/acknowledge` | Acknowledges the latched alarms and the inhibit, as Settings → Alarms does, logged with the token's name. **Needs an API token** |
//! | `GET /healthz` | for monitors (Docker's `HEALTHCHECK` via `costos-bringup health`, Uptime Kuma …): `ok` while control seconds arrive; 503 `starting` before the first, 503 `stalled` when none came for [`STALE_AFTER`] |
//! | `GET /assets/…` | htmx, its SSE extension, the stylesheet, the history charts and the theme switch, embedded in the binary |
//! | `GET/POST /login`, `/setup`, `POST /logout` | The login ([`auth`]); the first user with the setup code from the log |
//!
//! **Behind the login** (every POST also checks the session's form
//! token):
//!
//! | Route | What |
//! |---|---|
//! | `GET /settings` | The settings home: the revision in use, a waiting draft, the sections |
//! | `GET/POST /settings/installation`, `POST …/token` | Web address, history, metrics, PWM frequency ([`doc`], W2); the metrics token (a file of its own) |
//! | `GET/POST /settings/sensors` | Which 1-Wire probe is which, gains and offsets, the clone check (W2) |
//! | `GET/POST /settings/sensors/calibrate` | The probes' guided two-point calibration (SW11, [`calibrate`]) |
//! | `GET/POST /settings/system` | The control settings: ΔT, store maximum, speed, anti-seize, emergency limits, plausibility checks, heat quantity, store ([`system`], W5) |
//! | `GET/POST /settings/integrations`, `POST …/password`, `POST …/test` | Alarm mails ([`mail`], ARCHITECTURE 6.7): the server, the recipients, what to mail; the password (a file of its own); a test mail |
//! | `GET/POST /settings/display` | Time display ([`timefmt`], ARCHITECTURE 6.3): the browser's zone or a fixed one for the web, the zone for mails; draft, review, apply. CoSTOS itself works in UTC |
//! | `GET/POST /settings/manual` | Manual mode (ARCHITECTURE 7.1): the pump off, on or at a speed for 1 min … 12 h, through the request file [`doc::MANUAL_FILE`]; back to automatic. Only where CoSTOS drives the pump |
//! | `GET /settings/diagnostics`, `GET /settings/diagnostics.txt` | The daemon's report on itself ([`diagnostics`], ARCHITECTURE 7.1): version, uptime, the watchdog and the HAT's counters, the clock, the metrics buffer, MQTT, the process; as a page or as plain text to paste |
//! | `GET/POST /settings/mqtt`, `POST …/password`, `POST …/test` | MQTT and Home Assistant discovery ([`mqtt`], ARCHITECTURE 6.8), off until switched on: the broker, the topics; the password (a file of its own); a login test that publishes nothing |
//! | `GET /settings/review`, `POST /settings/apply`, `POST /settings/discard` | The draft's changes against the revision in use, apply or discard |
//! | `GET/POST /settings/alarms` | Active alarms; acknowledging leaves a request for `costosd` ([`doc::ACKNOWLEDGE_FILE`], W3) |
//! | `GET/POST /settings/clock` | The device's time beside the browser's; confirming a clock set by hand (`clock-set`, W3) |
//! | `GET /settings/revisions`, `GET …/{n}`, `POST /settings/restore` | Every revision, what each changed, restoring one into the draft (W3) |
//! | `/settings/users…` | Users and passwords |
//! | `GET /settings/backup`, `GET …/download`, `POST …/restore` | Backup and restore ([`backup`]): settings, users, API tokens, counters, the secrets when asked for |
//! | `GET/POST /settings/tokens`, `POST …/revoke` | API tokens: make (shown once), list, revoke ([`tokens`]) |
//!
//! The settings pages never change the settings in use directly: they
//! save a draft into the same revision store `costosd` reads ([`doc`]),
//! and only an applied draft becomes the next revision.
//!
//! **How it is wired into the daemon.** [`Web::start`] binds the address
//! right away (so a busy port is an error at start-up, not a silent
//! failure later) and runs the server in a thread of its own with a small
//! tokio runtime. The control loop stays synchronous and never waits for
//! the web side: after each second it calls [`Web::publish`], which only
//! replaces the latest snapshot in a `watch` channel. Every open page
//! receives the newest one; a slow browser skips seconds instead of
//! holding anything up. The same call adds the second to the in-memory
//! history (`installation.history_days`), which the web side reads under a lock.

pub mod auth;
pub mod backup;
pub mod calibrate;
pub mod diagnostics;
pub mod diagram;
pub mod doc;
pub mod events;
pub mod history;
pub mod mail;
pub mod mqtt;
pub mod mqtt_client;
pub mod page;
pub mod snapshot;
pub mod system;
pub mod timefmt;
pub mod tokens;
pub mod vmhistory;

use std::convert::Infallible;
use std::io;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::{Duration, Instant};

use axum::Router;
use axum::extract::{ConnectInfo, Form, FromRef, FromRequestParts, Path, Query, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{Html, IntoResponse, Json, Redirect, Response};
use axum::routing::{get, post};

use auth::{Auth, AuthError, Session};
use tokio::sync::watch;
use tokio_stream::StreamExt as _;
use tokio_stream::wrappers::WatchStream;

pub use history::History;
pub use snapshot::Snapshot;

/// The latest snapshot (`None` before the first control second).
type Latest = Option<Arc<Snapshot>>;

/// The history, shared between the control loop (writes) and the web
/// side (reads).
pub type SharedHistory = Arc<RwLock<History>>;

/// What every handler can reach.
#[derive(Clone)]
pub struct AppState {
    /// The latest snapshot.
    pub latest: watch::Receiver<Latest>,
    /// The short-term history.
    pub history: SharedHistory,
    /// Users and sessions.
    pub auth: Arc<Auth>,
    /// When the last control second arrived (monotonic), for `/healthz`.
    pub beat: Beat,
    /// The settings document (the settings pages).
    pub doc: Arc<doc::Doc>,
    /// The event log (`/events`, `/api/events`).
    pub events: SharedEvents,
    /// The API tokens ([`tokens`]).
    pub tokens: Arc<tokens::Tokens>,
    /// Recent answers of the long history ([`vmhistory`]).
    pub vm: Arc<vmhistory::Cache>,
    /// The Diagnostics page's latest data ([`diagnostics`]).
    pub diag: SharedDiag,
    /// The probes' last minute and the calibration points ([`calibrate`]).
    pub cal: SharedCal,
}

/// The running calibration, fed with every control second.
pub type SharedCal = Arc<Mutex<calibrate::Calibration>>;

impl FromRef<AppState> for SharedCal {
    fn from_ref(s: &AppState) -> Self {
        Arc::clone(&s.cal)
    }
}

/// The latest diagnostics from `costosd` (`None` before the first
/// collection, a few seconds after the start).
pub type SharedDiag = Arc<RwLock<Option<Arc<diagnostics::Diagnostics>>>>;

impl FromRef<AppState> for SharedDiag {
    fn from_ref(s: &AppState) -> Self {
        Arc::clone(&s.diag)
    }
}

impl FromRef<AppState> for Arc<vmhistory::Cache> {
    fn from_ref(s: &AppState) -> Self {
        Arc::clone(&s.vm)
    }
}

impl FromRef<AppState> for Arc<tokens::Tokens> {
    fn from_ref(s: &AppState) -> Self {
        Arc::clone(&s.tokens)
    }
}

/// The event log, shared between the control loop (writes, through
/// [`Web`]) and the web side (reads; the users pages write).
pub type SharedEvents = Arc<Mutex<events::EventLog>>;

impl FromRef<AppState> for SharedEvents {
    fn from_ref(s: &AppState) -> Self {
        Arc::clone(&s.events)
    }
}

/// When the last control second arrived; `None` before the first.
pub type Beat = Arc<Mutex<Option<Instant>>>;

/// `/healthz` says `stalled` when no control second came for this long:
/// ten missed seconds are no hiccup but a stuck loop (or a stuck backend).
pub const STALE_AFTER: Duration = Duration::from_secs(10);

impl FromRef<AppState> for Beat {
    fn from_ref(s: &AppState) -> Self {
        Arc::clone(&s.beat)
    }
}

impl FromRef<AppState> for Arc<doc::Doc> {
    fn from_ref(s: &AppState) -> Self {
        Arc::clone(&s.doc)
    }
}

impl FromRef<AppState> for Arc<Auth> {
    fn from_ref(s: &AppState) -> Self {
        Arc::clone(&s.auth)
    }
}

impl FromRef<AppState> for watch::Receiver<Latest> {
    fn from_ref(s: &AppState) -> Self {
        s.latest.clone()
    }
}

impl FromRef<AppState> for SharedHistory {
    fn from_ref(s: &AppState) -> Self {
        Arc::clone(&s.history)
    }
}

/// The running web interface.
pub struct Web {
    tx: watch::Sender<Latest>,
    history: SharedHistory,
    events: SharedEvents,
    /// Who else wants each new event (`costosd`'s mail thread).
    listener: Mutex<Option<std::sync::mpsc::Sender<events::Event>>>,
    beat: Beat,
    addr: SocketAddr,
    diag: SharedDiag,
    cal: SharedCal,
}

impl Web {
    /// Binds `addr` and starts serving in a background thread, keeping
    /// `history_seconds` of history in memory (0 = none).
    /// `auth` holds the users and sessions (`Auth::open` on the state
    /// directory), `doc` the settings document (`doc::Doc::open` on it).
    pub fn start(
        addr: SocketAddr,
        history_seconds: u64,
        auth: Arc<Auth>,
        doc: Arc<doc::Doc>,
    ) -> io::Result<Self> {
        let std_listener = std::net::TcpListener::bind(addr)?;
        std_listener.set_nonblocking(true)?;
        let bound = std_listener.local_addr()?;
        let (tx, rx) = watch::channel::<Latest>(None);
        let history: SharedHistory = Arc::new(RwLock::new(History::new(history_seconds)));
        let beat: Beat = Arc::new(Mutex::new(None));
        // The event log beside the settings, read back from its file.
        let (log, warning) = events::EventLog::open(doc.state_dir());
        if let Some(w) = warning {
            eprintln!("events: {w}");
        }
        let events: SharedEvents = Arc::new(Mutex::new(log));
        // The API tokens. A damaged file is moved aside (as users.json is):
        // its tokens stop working, which is said, rather than CoSTOS
        // refusing to start or accepting what it can't check.
        let toks = match tokens::Tokens::open(doc.state_dir()) {
            Ok(t) => t,
            Err(e) => {
                let path = doc.state_dir().join(tokens::FILE);
                let aside = path.with_extension("json.damaged");
                let _ = std::fs::rename(&path, &aside);
                eprintln!(
                    "web: {}: {e}; moved to {} and starting without API tokens (make new ones on Settings -> API tokens)",
                    path.display(),
                    aside.display()
                );
                tokens::Tokens::open(doc.state_dir())
                    .unwrap_or_else(|_| tokens::Tokens::in_memory())
            }
        };
        let diag: SharedDiag = Arc::new(RwLock::new(None));
        let cal = SharedCal::default();
        let state = AppState {
            cal: Arc::clone(&cal),
            diag: Arc::clone(&diag),
            latest: rx,
            history: Arc::clone(&history),
            auth,
            beat: Arc::clone(&beat),
            doc,
            events: Arc::clone(&events),
            tokens: Arc::new(toks),
            vm: Arc::new(vmhistory::Cache::default()),
        };
        std::thread::Builder::new()
            .name("costos-web".into())
            .spawn(move || {
                let rt = match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(rt) => rt,
                    Err(e) => {
                        eprintln!("web: runtime: {e}");
                        return;
                    }
                };
                rt.block_on(async move {
                    let listener = match tokio::net::TcpListener::from_std(std_listener) {
                        Ok(l) => l,
                        Err(e) => {
                            eprintln!("web: {e}");
                            return;
                        }
                    };
                    // With the client's address, for the login's guessing
                    // guard (`auth`).
                    let app = router(state).into_make_service_with_connect_info::<SocketAddr>();
                    if let Err(e) = axum::serve(listener, app).await {
                        eprintln!("web: {e}");
                    }
                });
            })?;
        Ok(Self {
            cal,
            tx,
            history,
            events,
            listener: Mutex::new(None),
            beat,
            addr: bound,
            diag,
        })
    }

    /// Replaces what the Diagnostics page shows (`costosd` calls it every
    /// few seconds). Never waits for a browser: only a short write lock.
    pub fn set_diagnostics(&self, d: diagnostics::Diagnostics) {
        *self.diag.write().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(d));
    }

    /// The address actually bound (port 0 resolved).
    #[must_use]
    pub const fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// Replaces the latest snapshot and adds it to the history at `t_ms`
    /// (Unix ms). Never waits for a browser; at most for one history query
    /// to finish averaging.
    /// What changed against the previous snapshot goes into the event log
    /// ([`events::changes`]).
    pub fn publish(&self, snapshot: Snapshot, t_ms: i64) {
        let found = self
            .tx
            .borrow()
            .as_ref()
            .map(|prev| events::changes(prev, &snapshot))
            .unwrap_or_default();
        for (kind, level, text) in found {
            self.event(t_ms, kind, level, text);
        }
        let sample = history::Sample::from_snapshot(&snapshot, t_ms);
        // A poisoned lock (a panic while holding it) still holds valid
        // samples: keep using it rather than stopping the history.
        self.history
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .push(sample);
        self.cal
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .observe(&snapshot.probes);
        self.tx.send_replace(Some(Arc::new(snapshot)));
        *self.beat.lock().unwrap_or_else(PoisonError::into_inner) = Some(Instant::now());
    }

    /// Adds an event the snapshots can't show (CoSTOS started, a shadow
    /// difference, an acknowledgement and who made it …) at `t_ms`. A file
    /// that can't be written is logged; the event stays in memory.
    pub fn event(
        &self,
        t_ms: i64,
        kind: events::Kind,
        level: events::Level,
        text: impl Into<String>,
    ) {
        let newest = {
            let mut log = self.events.lock().unwrap_or_else(PoisonError::into_inner);
            if let Err(e) = log.push(t_ms, kind, level, text) {
                eprintln!("events: {e}");
            }
            log.page(None, None, 1).pop()
        };
        if let (Some(e), Some(tx)) = (
            newest,
            self.listener
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .as_ref(),
        ) {
            // A listener that has gone away just misses it.
            let _ = tx.send(e);
        }
    }

    /// Every event from now on, as it is logged (one listener: the last
    /// call wins). For `costosd`'s mail thread, which must never hold up
    /// the control loop: sending into the channel doesn't wait.
    pub fn subscribe(&self) -> std::sync::mpsc::Receiver<events::Event> {
        let (tx, rx) = std::sync::mpsc::channel();
        *self.listener.lock().unwrap_or_else(PoisonError::into_inner) = Some(tx);
        rx
    }

    /// The latest snapshot, readable from any thread (the mail thread puts
    /// the current values into each mail).
    pub fn latest(&self) -> impl Fn() -> Option<Arc<Snapshot>> + Send + Sync + 'static {
        let rx = self.tx.subscribe();
        move || rx.borrow().clone()
    }

    /// Samples in the history now, and at most (for the status line).
    #[must_use]
    pub fn history_len(&self) -> (usize, usize) {
        let h = self.history.read().unwrap_or_else(PoisonError::into_inner);
        (h.len(), h.capacity())
    }

    /// The history as a file ([`History::to_bytes`]), for a clean stop.
    #[must_use]
    pub fn history_bytes(&self) -> Vec<u8> {
        self.history
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .to_bytes()
    }

    /// Puts back a history saved at the last clean stop, before the first
    /// control second. Returns the samples restored and the newest one's
    /// time (Unix ms): a first sample older than that clears the history
    /// (it must stay sorted), which the caller may want to say.
    ///
    /// # Errors
    ///
    /// The bytes are not a saved history or damaged
    /// ([`History::from_bytes`]); the history stays empty then.
    pub fn restore_history(&self, bytes: &[u8]) -> Result<(usize, Option<i64>), String> {
        let mut h = self.history.write().unwrap_or_else(PoisonError::into_inner);
        let back = History::from_bytes(u64::try_from(h.capacity()).unwrap_or(u64::MAX), bytes)?;
        let n = (back.len(), back.newest_ms());
        *h = back;
        Ok(n)
    }
}

/// The routes (public for the tests).
pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/", get(index))
        .route("/history", get(history_page))
        .route("/live", get(live_stream))
        .route("/events", get(events_page))
        .route("/api/events", get(events_api))
        .route("/api/status", get(status))
        .route("/api/history", get(history_api))
        .route("/api/history/long", get(history_long_api))
        .route("/healthz", get(healthz))
        .route("/assets/{file}", get(asset))
        .route("/login", get(login_page).post(login_post))
        .route("/logout", post(logout_post))
        .route("/setup", get(setup_page).post(setup_post))
        .route("/settings", get(settings_page))
        .route(
            "/settings/installation",
            get(installation_page).post(installation_post),
        )
        .route("/settings/installation/token", post(token_post))
        .route("/settings/sensors", get(sensors_page).post(sensors_post))
        .route(
            "/settings/sensors/calibrate",
            get(calibrate_page).post(calibrate_post),
        )
        .route("/settings/system", get(system_page).post(system_post))
        .route(
            "/settings/integrations",
            get(integrations_page).post(integrations_post),
        )
        .route("/settings/integrations/password", post(mail_password_post))
        .route("/settings/integrations/test", post(mail_test_post))
        .route("/settings/mqtt", get(mqtt_page).post(mqtt_post))
        .route("/settings/mqtt/password", post(mqtt_password_post))
        .route("/settings/mqtt/test", post(mqtt_test_post))
        .route("/settings/manual", get(manual_page).post(manual_post))
        .route("/settings/display", get(display_page).post(display_post))
        .route("/settings/diagnostics", get(diagnostics_page))
        .route("/settings/diagnostics.txt", get(diagnostics_text))
        .route("/api/diagnostics", get(api_diagnostics))
        .route("/settings/tokens", get(tokens_page).post(tokens_add))
        .route("/settings/tokens/revoke", post(tokens_revoke))
        .route("/settings/backup", get(backup_page))
        .route("/settings/backup/download", get(backup_download))
        .route("/settings/backup/restore", post(backup_restore))
        .route("/api/settings", get(api_settings))
        .route("/api/alarms/acknowledge", post(api_acknowledge))
        .route("/settings/alarms", get(alarms_page).post(alarms_post))
        .route("/settings/clock", get(clock_page).post(clock_post))
        .route("/settings/revisions", get(revisions_page))
        .route("/settings/revisions/{n}", get(revision_page))
        .route("/settings/restore", post(restore_post))
        .route("/settings/review", get(review_page))
        .route("/settings/apply", post(apply_post))
        .route("/settings/discard", post(discard_post))
        .route("/settings/users", get(users_page))
        .route("/settings/users/add", post(users_add))
        .route("/settings/users/remove", post(users_remove))
        .route("/settings/users/password", post(users_password))
        .with_state(state)
}

// --- login, sessions, users (`auth`) ------------------------------------

/// The session cookie's name.
const COOKIE: &str = "costos_session";

/// The client's address, for the guessing guard. Without one (tests,
/// which call the router directly) the unspecified address.
struct ClientIp(std::net::IpAddr);

impl<S: Send + Sync> FromRequestParts<S> for ClientIp {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        Ok(Self(
            parts
                .extensions
                .get::<ConnectInfo<SocketAddr>>()
                .map_or(std::net::IpAddr::from([0, 0, 0, 0]), |c| c.0.ip()),
        ))
    }
}

/// The session cookie's token, if the request carries one.
fn cookie_token(headers: &HeaderMap) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .find_map(|kv| {
            let (k, v) = kv.trim().split_once('=')?;
            (k == COOKIE && !v.is_empty()).then(|| v.to_owned())
        })
}

/// The live session of this request: its token and the session.
fn current(auth: &Auth, headers: &HeaderMap) -> Option<(String, Session)> {
    let token = cookie_token(headers)?;
    let s = auth.session(&token)?;
    Some((token, s))
}

/// A `Set-Cookie` value: the session (30 days) or, with `None`, its
/// removal. `HttpOnly` (no script reads it), `SameSite=Strict` (no other
/// site's form sends it); no `Secure`, since the device speaks plain
/// HTTP in the local network (7.5).
fn set_cookie(token: Option<&str>) -> HeaderValue {
    let v = match token {
        Some(t) => format!(
            "{COOKIE}={t}; Path=/; HttpOnly; SameSite=Strict; Max-Age={}",
            auth::SESSION_IDLE.as_secs()
        ),
        None => format!("{COOKIE}=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0"),
    };
    HeaderValue::from_str(&v).unwrap_or_else(|_| HeaderValue::from_static(""))
}

/// Go to `to`, setting (or clearing) the session cookie on the way.
fn redirect_with_cookie(to: &str, token: Option<&str>) -> Response {
    let mut r = Redirect::to(to).into_response();
    r.headers_mut()
        .insert(header::SET_COOKIE, set_cookie(token));
    r
}

/// Only a path on this device is a place to go after logging in: never
/// another site (`//evil`, `https://…`).
fn safe_next(next: &str) -> &str {
    if next.starts_with('/') && !next.starts_with("//") && !next.contains('\\') {
        next
    } else {
        "/"
    }
}

/// Runs the password hashing (tens to hundreds of ms) on the blocking
/// threads, not on the one that serves every page and the live updates.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    tokio::task::spawn_blocking(f).await.ok()
}

/// A logged-in POST: the session and its form token must match.
// The error is a ready response (redirect or 403), handed straight back by
// the handler; boxing it would only add a step.
#[allow(clippy::result_large_err)]
fn check_post(auth: &Auth, headers: &HeaderMap, csrf: &str) -> Result<(String, Session), Response> {
    match current(auth, headers) {
        None => Err(Redirect::to("/login").into_response()),
        Some((t, s)) if s.csrf == csrf => Ok((t, s)),
        Some(_) => Err((
            StatusCode::FORBIDDEN,
            "the form is out of date: reload the page",
        )
            .into_response()),
    }
}

#[derive(serde::Deserialize)]
struct NextQuery {
    next: Option<String>,
}

async fn login_page(State(auth): State<Arc<Auth>>, Query(q): Query<NextQuery>) -> Response {
    if auth.needs_setup() {
        return Redirect::to("/setup").into_response();
    }
    let next = q.next.unwrap_or_else(|| "/".into());
    Html(page::login(None, safe_next(&next)).into_string()).into_response()
}

#[derive(serde::Deserialize)]
struct LoginForm {
    name: String,
    password: String,
    #[serde(default)]
    next: String,
}

async fn login_post(
    State(auth): State<Arc<Auth>>,
    ClientIp(ip): ClientIp,
    Form(f): Form<LoginForm>,
) -> Response {
    let a = Arc::clone(&auth);
    let name = f.name.clone();
    let r = blocking(move || a.login(ip, &name, &f.password)).await;
    match r {
        Some(Ok(token)) => {
            eprintln!("web: {} logged in from {ip}", f.name);
            redirect_with_cookie(safe_next(&f.next), Some(&token))
        }
        Some(Err(e)) => {
            if matches!(e, AuthError::Locked(_)) {
                eprintln!("web: login from {ip} locked after wrong passwords");
            }
            (
                StatusCode::UNAUTHORIZED,
                Html(page::login(Some(&e.to_string()), safe_next(&f.next)).into_string()),
            )
                .into_response()
        }
        None => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

#[derive(serde::Deserialize)]
struct CsrfForm {
    #[serde(default)]
    csrf: String,
}

async fn logout_post(
    State(auth): State<Arc<Auth>>,
    headers: HeaderMap,
    Form(f): Form<CsrfForm>,
) -> Response {
    match check_post(&auth, &headers, &f.csrf) {
        Ok((token, s)) => {
            auth.logout(&token);
            eprintln!("web: {} logged out", s.user);
            redirect_with_cookie("/", None)
        }
        Err(r) => r,
    }
}

async fn setup_page(State(auth): State<Arc<Auth>>) -> Response {
    if !auth.needs_setup() {
        return Redirect::to("/login").into_response();
    }
    Html(page::setup(None).into_string()).into_response()
}

#[derive(serde::Deserialize)]
struct SetupForm {
    code: String,
    name: String,
    password: String,
    password2: String,
}

async fn setup_post(
    State(auth): State<Arc<Auth>>,
    State(events): State<SharedEvents>,
    ClientIp(ip): ClientIp,
    Form(f): Form<SetupForm>,
) -> Response {
    let fail = |e: &str| {
        (
            StatusCode::BAD_REQUEST,
            Html(page::setup(Some(e)).into_string()),
        )
            .into_response()
    };
    if f.password != f.password2 {
        return fail("the two passwords differ");
    }
    let a = Arc::clone(&auth);
    let name = f.name.clone();
    match blocking(move || a.setup(&f.code, &name, &f.password)).await {
        Some(Ok(token)) => {
            eprintln!("web: first user {} made from {ip}", f.name);
            user_event(
                &events,
                format!("First user {} made with the setup code", f.name),
            );
            redirect_with_cookie("/settings", Some(&token))
        }
        Some(Err(e)) => fail(&e.to_string()),
        None => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// The users page for a session, with a message.
fn users_view(auth: &Auth, s: &Session, msg: Option<(bool, &str)>) -> Response {
    let who = page::Who {
        user: &s.user,
        csrf: &s.csrf,
    };
    Html(page::users(who, &auth.user_names(), msg).into_string()).into_response()
}

/// Not logged in: to the login, and back here afterwards.
fn to_login(next: &str) -> Response {
    Redirect::to(&format!("/login?next={next}")).into_response()
}

/// What the settings home says after an apply: `?applied=N&restart=1`.
#[derive(serde::Deserialize)]
struct AppliedQuery {
    applied: Option<u64>,
    #[serde(default)]
    restart: bool,
}

async fn settings_page(
    State(auth): State<Arc<Auth>>,
    State(doc): State<Arc<doc::Doc>>,
    Query(q): Query<AppliedQuery>,
    headers: HeaderMap,
) -> Response {
    let Some((_, s)) = current(&auth, &headers) else {
        return to_login("/settings");
    };
    let who = page::Who {
        user: &s.user,
        csrf: &s.csrf,
    };
    let Some(status) = blocking(move || page::DocStatus {
        active: doc.active_label(),
        draft: doc.draft().is_some(),
    })
    .await
    else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let applied = q.applied.map(|n| {
        if q.restart {
            format!(
                "Revision {n} applied. CoSTOS restarts by itself to use it (about half a minute; \
                 this page may not answer meanwhile)."
            )
        } else {
            format!("Revision {n} applied: in use from the next control second.")
        }
    });
    Html(page::settings(who, &status, applied.as_deref().map(|m| (true, m))).into_string())
        .into_response()
}

/// The installation page for a session: the form's values (the
/// document's, or what was typed), and a message.
async fn installation_view(
    doc: Arc<doc::Doc>,
    s: &Session,
    form: Option<page::InstallationForm>,
    msg: Option<(bool, String)>,
) -> Response {
    let r = blocking(move || {
        let f = match form {
            Some(f) => Ok(f),
            None => doc.editing().map(|(st, _)| doc::form_of(&st.installation)),
        };
        (f, doc.token_set())
    })
    .await;
    let Some((f, token_set)) = r else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let who = page::Who {
        user: &s.user,
        csrf: &s.csrf,
    };
    match f {
        Ok(f) => Html(
            page::installation(
                who,
                &f,
                token_set,
                msg.as_ref().map(|(ok, m)| (*ok, m.as_str())),
            )
            .into_string(),
        )
        .into_response(),
        Err(e) => (StatusCode::SERVICE_UNAVAILABLE, e).into_response(),
    }
}

async fn installation_page(
    State(auth): State<Arc<Auth>>,
    State(doc): State<Arc<doc::Doc>>,
    headers: HeaderMap,
) -> Response {
    match current(&auth, &headers) {
        Some((_, s)) => installation_view(doc, &s, None, None).await,
        None => to_login("/settings/installation"),
    }
}

async fn installation_post(
    State(auth): State<Arc<Auth>>,
    State(doc): State<Arc<doc::Doc>>,
    headers: HeaderMap,
    Form(f): Form<page::InstallationForm>,
) -> Response {
    let s = match check_post(&auth, &headers, &f.csrf) {
        Ok((_, s)) => s,
        Err(r) => return r,
    };
    let d = Arc::clone(&doc);
    let user = s.user.clone();
    let form = f.clone();
    let r = blocking(move || {
        let (mut st, base) = d.editing()?;
        st.installation = doc::installation_from(&form, &st.installation)?;
        d.save_draft(&st, base, &user)
    })
    .await;
    match r {
        Some(Ok(())) => {
            eprintln!("web: {} saved a draft (installation)", s.user);
            Redirect::to("/settings/review").into_response()
        }
        // Not saved: the form again, with what was typed and why.
        Some(Err(e)) => installation_view(doc, &s, Some(f), Some((false, e))).await,
        None => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

#[derive(serde::Deserialize)]
struct TokenForm {
    #[serde(default)]
    csrf: String,
    #[serde(default)]
    token: String,
    #[serde(default)]
    remove: Option<String>,
}

async fn token_post(
    State(auth): State<Arc<Auth>>,
    State(doc): State<Arc<doc::Doc>>,
    headers: HeaderMap,
    Form(f): Form<TokenForm>,
) -> Response {
    let s = match check_post(&auth, &headers, &f.csrf) {
        Ok((_, s)) => s,
        Err(r) => return r,
    };
    let remove = f.remove.is_some();
    if !remove && f.token.trim().is_empty() {
        return installation_view(doc, &s, None, Some((false, "the token is empty".into()))).await;
    }
    let d = Arc::clone(&doc);
    let r = blocking(move || d.set_token((!remove).then_some(f.token.as_str()))).await;
    match r {
        Some(Ok(())) => {
            // Never the token itself in the log.
            eprintln!(
                "web: {} {} the metrics token",
                s.user,
                if remove { "removed" } else { "set" }
            );
            let m = if remove {
                "Token removed; used from the next start of CoSTOS."
            } else {
                "Token set; used from the next start of CoSTOS."
            };
            installation_view(doc, &s, None, Some((true, m.into()))).await
        }
        Some(Err(e)) => installation_view(doc, &s, None, Some((false, e))).await,
        None => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// The probes the daemon sees right now (the latest snapshot), and
/// whether it runs the HAT at all.
fn live_probes(latest: &watch::Receiver<Latest>) -> (Vec<snapshot::Probe>, bool) {
    latest.borrow().as_ref().map_or((Vec::new(), false), |s| {
        (
            s.probes.clone(),
            matches!(s.mode, snapshot::Mode::Hat { .. }),
        )
    })
}

/// The sensors page for a session. `posted`: the form as sent, when
/// saving failed, so what was typed is shown again with the reason.
async fn sensors_view(
    doc: Arc<doc::Doc>,
    latest: &watch::Receiver<Latest>,
    s: &Session,
    posted: Option<Vec<(String, String)>>,
    msg: Option<(bool, String)>,
) -> Response {
    let (seen, hat) = live_probes(latest);
    let r = blocking(move || -> Result<(Vec<page::ProbeRow>, String), String> {
        let (st, _) = doc.editing()?;
        let (inst, s1) = match &posted {
            // Unvalidated on purpose: the rows as typed.
            Some(f) => doc::probes_from(f, &st.installation)
                .unwrap_or_else(|_| (st.installation.clone(), st.offsets.collector_k)),
            None => (st.installation.clone(), st.offsets.collector_k),
        };
        let s1 = posted
            .as_ref()
            .and_then(|f| {
                f.iter()
                    .find(|(k, _)| k == "s1_offset")
                    .map(|(_, v)| v.clone())
            })
            .unwrap_or_else(|| format!("{s1}"));
        Ok((doc::probe_rows(&inst, &seen), s1))
    })
    .await;
    let Some(r) = r else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let who = page::Who {
        user: &s.user,
        csrf: &s.csrf,
    };
    match r {
        Ok((rows, s1)) => Html(
            page::sensors(
                who,
                &rows,
                &s1,
                hat,
                msg.as_ref().map(|(ok, m)| (*ok, m.as_str())),
            )
            .into_string(),
        )
        .into_response(),
        Err(e) => (StatusCode::SERVICE_UNAVAILABLE, e).into_response(),
    }
}

async fn sensors_page(
    State(auth): State<Arc<Auth>>,
    State(doc): State<Arc<doc::Doc>>,
    State(latest): State<watch::Receiver<Latest>>,
    headers: HeaderMap,
) -> Response {
    match current(&auth, &headers) {
        Some((_, s)) => sensors_view(doc, &latest, &s, None, None).await,
        None => to_login("/settings/sensors"),
    }
}

async fn sensors_post(
    State(auth): State<Arc<Auth>>,
    State(doc): State<Arc<doc::Doc>>,
    State(latest): State<watch::Receiver<Latest>>,
    headers: HeaderMap,
    Form(f): Form<Vec<(String, String)>>,
) -> Response {
    let csrf = f
        .iter()
        .find(|(k, _)| k == "csrf")
        .map_or("", |(_, v)| v.as_str());
    let s = match check_post(&auth, &headers, csrf) {
        Ok((_, s)) => s,
        Err(r) => return r,
    };
    let d = Arc::clone(&doc);
    let user = s.user.clone();
    let fields = f.clone();
    let r = blocking(move || {
        let (mut st, base) = d.editing()?;
        let (inst, s1) = doc::probes_from(&fields, &st.installation)?;
        st.installation = inst;
        st.offsets.collector_k = s1;
        d.save_draft(&st, base, &user)
    })
    .await;
    match r {
        Some(Ok(())) => {
            eprintln!("web: {} saved a draft (sensors)", s.user);
            Redirect::to("/settings/review").into_response()
        }
        Some(Err(e)) => sensors_view(doc, &latest, &s, Some(f), Some((false, e))).await,
        None => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// The calibration page for a session: every probe seen on a bus, by
/// slot, with its last minute and its points.
async fn calibrate_view(
    doc: Arc<doc::Doc>,
    latest: &watch::Receiver<Latest>,
    cal: &SharedCal,
    s: &Session,
    reference: &str,
    ticked: Option<&[String]>,
    msg: Option<(bool, String)>,
) -> Response {
    let (seen, _) = live_probes(latest);
    let drives = latest
        .borrow()
        .as_ref()
        .is_some_and(|x| matches!(x.mode, snapshot::Mode::Hat { drive: true, .. }));
    // The slots as in the settings being edited, not as the daemon reads
    // them: a probe assigned a minute ago shows with its new slot.
    let slots = blocking(move || doc.editing().map(|(st, _)| st.installation)).await;
    let inst = match slots {
        Some(Ok(i)) => i,
        Some(Err(e)) => return (StatusCode::SERVICE_UNAVAILABLE, e).into_response(),
        None => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    let mut rows: Vec<page::CalRow> = {
        let c = cal.lock().unwrap_or_else(PoisonError::into_inner);
        seen.iter()
            .filter(|p| p.present)
            .map(|p| page::CalRow {
                rom: p.rom.clone(),
                slot: inst.onewire.get(&p.rom).and_then(|x| x.slot),
                now: c.average(&p.rom),
                points: c.points(&p.rom),
                ticked: ticked.is_none_or(|t| t.contains(&p.rom)),
            })
            .collect()
    };
    rows.sort_by_key(|r| (r.slot.is_none(), r.slot, r.rom.clone()));
    let who = page::Who {
        user: &s.user,
        csrf: &s.csrf,
    };
    Html(
        page::calibrate(
            who,
            &rows,
            reference,
            drives,
            msg.as_ref().map(|(ok, m)| (*ok, m.as_str())),
        )
        .into_string(),
    )
    .into_response()
}

async fn calibrate_page(
    State(auth): State<Arc<Auth>>,
    State(doc): State<Arc<doc::Doc>>,
    State(latest): State<watch::Receiver<Latest>>,
    State(cal): State<SharedCal>,
    headers: HeaderMap,
) -> Response {
    match current(&auth, &headers) {
        Some((_, s)) => calibrate_view(doc, &latest, &cal, &s, "", None, None).await,
        None => to_login("/settings/sensors/calibrate"),
    }
}

/// `do`: `low` / `high` take a point for the ticked probes, `clear`
/// forgets them, `save` puts the result into the draft.
async fn calibrate_post(
    State(auth): State<Arc<Auth>>,
    State(doc): State<Arc<doc::Doc>>,
    State(latest): State<watch::Receiver<Latest>>,
    State(cal): State<SharedCal>,
    headers: HeaderMap,
    Form(f): Form<Vec<(String, String)>>,
) -> Response {
    let get = |k: &str| {
        f.iter()
            .find(|(n, _)| n == k)
            .map_or("", |(_, v)| v.as_str())
    };
    let s = match check_post(&auth, &headers, get("csrf")) {
        Ok((_, s)) => s,
        Err(r) => return r,
    };
    let lock = || cal.lock().unwrap_or_else(PoisonError::into_inner);
    let reference = get("reference").to_owned();
    let roms: Vec<String> = f
        .iter()
        .filter(|(n, _)| n == "rom")
        .map(|(_, v)| v.clone())
        .collect();
    let done: Result<String, String> = match get("do") {
        w @ ("low" | "high") => {
            let which = if w == "low" {
                calibrate::Which::Low
            } else {
                calibrate::Which::High
            };
            // An empty field must not count as 0 °C.
            reference
                .trim()
                .replace(',', ".")
                .parse::<f32>()
                .map_err(|_| "enter the temperature of the bath".to_owned())
                .and_then(|t| lock().take(which, &roms, t))
                .map(|()| {
                    let n = roms.len();
                    let s = if n == 1 { "" } else { "s" };
                    format!("The {w} point is taken for {n} probe{s}.")
                })
        }
        "clear" => {
            lock().clear();
            Ok("Started over: no points.".into())
        }
        "save" => {
            let results = lock().results();
            match results {
                Err(e) => Err(e),
                Ok(r) if r.is_empty() => Err("no point is taken yet".into()),
                Ok(r) => {
                    let (d, user) = (Arc::clone(&doc), s.user.clone());
                    let saved = blocking(move || {
                        let (mut st, base) = d.editing()?;
                        for (rom, c) in r {
                            let p = st.installation.onewire.entry(rom).or_insert(
                                costos_config::installation::Probe {
                                    slot: None,
                                    offset_k: 0.0,
                                    gain: 1.0,
                                },
                            );
                            (p.gain, p.offset_k) = (c.gain, c.offset_k);
                        }
                        d.save_draft_noted(&st, base, &user, "probes calibrated")
                    })
                    .await;
                    match saved {
                        Some(Ok(())) => {
                            eprintln!("web: {} saved a draft (calibration)", s.user);
                            lock().clear();
                            return Redirect::to("/settings/review").into_response();
                        }
                        Some(Err(e)) => Err(e),
                        None => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
                    }
                }
            }
        }
        _ => Err("nothing to do".into()),
    };
    let (keep, msg) = match done {
        Ok(m) => (String::new(), (true, m)),
        Err(m) => (reference, (false, m)),
    };
    calibrate_view(doc, &latest, &cal, &s, &keep, Some(&roms), Some(msg)).await
}

/// The system page for a session. `posted`: the form as sent, when
/// saving failed, so what was typed is shown again with the reason.
async fn system_view(
    doc: Arc<doc::Doc>,
    s: &Session,
    posted: Option<Vec<(String, String)>>,
    msg: Option<(bool, String)>,
) -> Response {
    let r = blocking(move || -> Result<Vec<(String, String)>, String> {
        match posted {
            Some(f) => Ok(f),
            None => Ok(system::form_of(&doc.editing()?.0)),
        }
    })
    .await;
    let Some(r) = r else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let who = page::Who {
        user: &s.user,
        csrf: &s.csrf,
    };
    match r {
        Ok(form) => Html(
            page::system(
                who,
                &form,
                &system::form_of(&costos_config::Settings::reference()),
                msg.as_ref().map(|(ok, m)| (*ok, m.as_str())),
            )
            .into_string(),
        )
        .into_response(),
        Err(e) => (StatusCode::SERVICE_UNAVAILABLE, e).into_response(),
    }
}

async fn system_page(
    State(auth): State<Arc<Auth>>,
    State(doc): State<Arc<doc::Doc>>,
    headers: HeaderMap,
) -> Response {
    match current(&auth, &headers) {
        Some((_, s)) => system_view(doc, &s, None, None).await,
        None => to_login("/settings/system"),
    }
}

async fn system_post(
    State(auth): State<Arc<Auth>>,
    State(doc): State<Arc<doc::Doc>>,
    headers: HeaderMap,
    Form(f): Form<Vec<(String, String)>>,
) -> Response {
    let csrf = f
        .iter()
        .find(|(k, _)| k == "csrf")
        .map_or("", |(_, v)| v.as_str());
    let s = match check_post(&auth, &headers, csrf) {
        Ok((_, s)) => s,
        Err(r) => return r,
    };
    let d = Arc::clone(&doc);
    let user = s.user.clone();
    let fields = f.clone();
    let r = blocking(move || {
        let (st, base) = d.editing()?;
        // The page's own checks (numbers, ranges, times), then the
        // document's (the control's, with the field named) when saving.
        let new = system::apply(&fields, &st)?;
        if new == st {
            return Err("Nothing changed, so no draft was made.".to_owned());
        }
        d.save_draft(&new, base, &user)
    })
    .await;
    match r {
        Some(Ok(())) => {
            eprintln!("web: {} saved a draft (system)", s.user);
            Redirect::to("/settings/review").into_response()
        }
        Some(Err(e)) => system_view(doc, &s, Some(f), Some((false, e))).await,
        None => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// The integrations page for a session. `form`: as posted, when saving
/// failed, so what was typed is shown again with the reason.
async fn integrations_view(
    doc: Arc<doc::Doc>,
    s: &Session,
    form: Option<mail::MailForm>,
    msg: Option<(bool, String)>,
) -> Response {
    let r = blocking(move || {
        let f = match form {
            Some(f) => Ok(f),
            None => doc.editing().map(|(st, _)| mail::form_of(&st.mail)),
        };
        (f, doc.mail_password_set())
    })
    .await;
    let Some((f, pw)) = r else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let who = page::Who {
        user: &s.user,
        csrf: &s.csrf,
    };
    match f {
        Ok(f) => Html(
            page::integrations(who, &f, pw, msg.as_ref().map(|(ok, m)| (*ok, m.as_str())))
                .into_string(),
        )
        .into_response(),
        Err(e) => (StatusCode::SERVICE_UNAVAILABLE, e).into_response(),
    }
}

async fn integrations_page(
    State(auth): State<Arc<Auth>>,
    State(doc): State<Arc<doc::Doc>>,
    headers: HeaderMap,
) -> Response {
    match current(&auth, &headers) {
        Some((_, s)) => integrations_view(doc, &s, None, None).await,
        None => to_login("/settings/integrations"),
    }
}

async fn integrations_post(
    State(auth): State<Arc<Auth>>,
    State(doc): State<Arc<doc::Doc>>,
    headers: HeaderMap,
    Form(f): Form<mail::MailForm>,
) -> Response {
    let s = match check_post(&auth, &headers, &f.csrf) {
        Ok((_, s)) => s,
        Err(r) => return r,
    };
    let d = Arc::clone(&doc);
    let user = s.user.clone();
    let form = f.clone();
    let r = blocking(move || {
        let (mut st, base) = d.editing()?;
        st.mail = mail::mail_from(&form)?;
        d.save_draft(&st, base, &user)
    })
    .await;
    match r {
        Some(Ok(())) => {
            eprintln!("web: {} saved a draft (integrations)", s.user);
            Redirect::to("/settings/review").into_response()
        }
        Some(Err(e)) => integrations_view(doc, &s, Some(f), Some((false, e))).await,
        None => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

#[derive(serde::Deserialize)]
struct MailPasswordForm {
    #[serde(default)]
    csrf: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    remove: Option<String>,
}

async fn mail_password_post(
    State(auth): State<Arc<Auth>>,
    State(doc): State<Arc<doc::Doc>>,
    headers: HeaderMap,
    Form(f): Form<MailPasswordForm>,
) -> Response {
    let s = match check_post(&auth, &headers, &f.csrf) {
        Ok((_, s)) => s,
        Err(r) => return r,
    };
    let remove = f.remove.is_some();
    if !remove && f.password.trim().is_empty() {
        return integrations_view(doc, &s, None, Some((false, "the password is empty".into())))
            .await;
    }
    let d = Arc::clone(&doc);
    let r = blocking(move || d.set_mail_password((!remove).then_some(f.password.as_str()))).await;
    match r {
        Some(Ok(())) => {
            // Never the password itself in the log.
            eprintln!(
                "web: {} {} the mail password",
                s.user,
                if remove { "removed" } else { "set" }
            );
            let m = if remove {
                "Password removed."
            } else {
                "Password set."
            };
            integrations_view(doc, &s, None, Some((true, m.into()))).await
        }
        Some(Err(e)) => integrations_view(doc, &s, None, Some((false, e))).await,
        None => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

async fn mail_test_post(
    State(auth): State<Arc<Auth>>,
    State(doc): State<Arc<doc::Doc>>,
    headers: HeaderMap,
    Form(f): Form<CsrfForm>,
) -> Response {
    let s = match check_post(&auth, &headers, &f.csrf) {
        Ok((_, s)) => s,
        Err(r) => return r,
    };
    let d = Arc::clone(&doc);
    let user = s.user.clone();
    // The settings as saved, checked as if mails were on (a test of a
    // switched-off section is still a useful test).
    let r = blocking(move || -> Result<String, String> {
        let (st, _) = d.editing()?;
        let mut m = st.mail;
        m.enabled = true;
        m.validate().map_err(|e| e.to_string())?;
        let (subject, body) = mail::test_message(&user);
        mail::send(&m, d.mail_password().as_deref(), &subject, &body)?;
        Ok(m.to.join(", "))
    })
    .await;
    match r {
        Some(Ok(to)) => {
            eprintln!("web: {} sent a test mail to {to}", s.user);
            integrations_view(
                doc,
                &s,
                None,
                Some((
                    true,
                    format!("Test mail sent to {to}. Check the inbox (and the spam folder)."),
                )),
            )
            .await
        }
        Some(Err(e)) => {
            integrations_view(doc, &s, None, Some((false, format!("Not sent: {e}")))).await
        }
        None => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// The MQTT page for a session. `form`: as posted, when saving failed;
/// else the section being edited (the draft, or the settings in use).
async fn mqtt_view(
    doc: Arc<doc::Doc>,
    s: &Session,
    form: Option<mqtt::MqttForm>,
    msg: Option<(bool, String)>,
) -> Response {
    let r = blocking(move || {
        let f = match form {
            Some(f) => Ok(f),
            None => doc.editing().map(|(st, _)| mqtt::form_of(&st.mqtt)),
        };
        (f, doc.mqtt_password_set())
    })
    .await;
    let Some((f, pw)) = r else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let who = page::Who {
        user: &s.user,
        csrf: &s.csrf,
    };
    match f {
        Ok(f) => Html(
            page::mqtt(who, &f, pw, msg.as_ref().map(|(ok, m)| (*ok, m.as_str()))).into_string(),
        )
        .into_response(),
        Err(e) => (StatusCode::SERVICE_UNAVAILABLE, e).into_response(),
    }
}

async fn mqtt_page(
    State(auth): State<Arc<Auth>>,
    State(doc): State<Arc<doc::Doc>>,
    headers: HeaderMap,
) -> Response {
    match current(&auth, &headers) {
        Some((_, s)) => mqtt_view(doc, &s, None, None).await,
        None => to_login("/settings/mqtt"),
    }
}

/// The form into the draft (checked like every section when it is saved).
async fn mqtt_post(
    State(auth): State<Arc<Auth>>,
    State(doc): State<Arc<doc::Doc>>,
    headers: HeaderMap,
    Form(f): Form<mqtt::MqttForm>,
) -> Response {
    let s = match check_post(&auth, &headers, &f.csrf) {
        Ok((_, s)) => s,
        Err(r) => return r,
    };
    let d = Arc::clone(&doc);
    let user = s.user.clone();
    let form = f.clone();
    let r = blocking(move || {
        let (mut st, base) = d.editing()?;
        st.mqtt = mqtt::mqtt_from(&form)?;
        d.save_draft(&st, base, &user)
    })
    .await;
    match r {
        Some(Ok(())) => {
            eprintln!("web: {} saved a draft (mqtt)", s.user);
            Redirect::to("/settings/review").into_response()
        }
        Some(Err(e)) => {
            // A key pasted by mistake isn't sent back in the page.
            let mut f = f;
            if f.ca.contains("PRIVATE KEY") {
                f.ca.clear();
            }
            mqtt_view(doc, &s, Some(f), Some((false, e))).await
        }
        None => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// Sets or removes the broker password (its own file, never a revision).
async fn mqtt_password_post(
    State(auth): State<Arc<Auth>>,
    State(doc): State<Arc<doc::Doc>>,
    headers: HeaderMap,
    Form(f): Form<MailPasswordForm>,
) -> Response {
    let s = match check_post(&auth, &headers, &f.csrf) {
        Ok((_, s)) => s,
        Err(r) => return r,
    };
    let remove = f.remove.is_some();
    if !remove && f.password.trim().is_empty() {
        return mqtt_view(doc, &s, None, Some((false, "the password is empty".into()))).await;
    }
    let d = Arc::clone(&doc);
    let r = blocking(move || d.set_mqtt_password((!remove).then_some(f.password.as_str()))).await;
    match r {
        Some(Ok(())) => {
            // Never the password itself in the log.
            eprintln!(
                "web: {} {} the MQTT password",
                s.user,
                if remove { "removed" } else { "set" }
            );
            let m = if remove {
                "Password removed. The daemon uses it from its next connection."
            } else {
                "Password set. The daemon uses it from its next connection."
            };
            mqtt_view(doc, &s, None, Some((true, m.into()))).await
        }
        Some(Err(e)) => mqtt_view(doc, &s, None, Some((false, e))).await,
        None => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// A login at the broker with the saved section (as if switched on) and
/// the password: what it answered, in words. Publishes nothing.
async fn mqtt_test_post(
    State(auth): State<Arc<Auth>>,
    State(doc): State<Arc<doc::Doc>>,
    headers: HeaderMap,
    Form(f): Form<CsrfForm>,
) -> Response {
    let s = match check_post(&auth, &headers, &f.csrf) {
        Ok((_, s)) => s,
        Err(r) => return r,
    };
    let d = Arc::clone(&doc);
    let r = blocking(move || -> Result<String, String> {
        let (st, _) = d.editing()?;
        let mut m = st.mqtt;
        m.enabled = true;
        m.validate().map_err(|e| e.to_string())?;
        mqtt::test_connection(&m, d.mqtt_password().as_deref(), Duration::from_secs(5))
    })
    .await;
    match r {
        Some(Ok(words)) => {
            eprintln!("web: {} tested MQTT: {words}", s.user);
            mqtt_view(doc, &s, None, Some((true, words))).await
        }
        Some(Err(e)) => mqtt_view(doc, &s, None, Some((false, format!("No: {e}")))).await,
        None => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// The token of an `Authorization: Bearer …` header, checked: the
/// token's name, or the response to give (401).
// The error is a ready 401, handed straight back (as in check_post).
#[allow(clippy::result_large_err)]
fn bearer(tokens: &tokens::Tokens, headers: &HeaderMap) -> Result<String, Response> {
    let deny = |why: &str| {
        (
            StatusCode::UNAUTHORIZED,
            [(header::WWW_AUTHENTICATE, "Bearer")],
            Json(serde_json::json!({ "error": why })),
        )
            .into_response()
    };
    let Some(value) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
    else {
        return Err(deny(
            "an API token is needed: Authorization: Bearer costos_… (Settings -> API tokens)",
        ));
    };
    let token = value.strip_prefix("Bearer ").unwrap_or("").trim();
    let now = u64::try_from(now_ms() / 1000).unwrap_or(0);
    tokens
        .check(token, now)
        .ok_or_else(|| deny("unknown or revoked API token"))
}

async fn api_settings(
    State(tokens): State<Arc<tokens::Tokens>>,
    State(doc): State<Arc<doc::Doc>>,
    headers: HeaderMap,
) -> Response {
    if let Err(r) = bearer(&tokens, &headers) {
        return r;
    }
    match blocking(move || doc.active()).await {
        Some(Ok(rev)) => Json(serde_json::json!({
            "revision": rev.revision,
            "settings": rev.settings,
        }))
        .into_response(),
        Some(Err(e)) => (StatusCode::SERVICE_UNAVAILABLE, e).into_response(),
        None => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// The latest diagnostics, if collected yet.
fn diag_now(d: &SharedDiag) -> Option<Arc<diagnostics::Diagnostics>> {
    d.read().unwrap_or_else(PoisonError::into_inner).clone()
}

/// Settings → Diagnostics (logged in): what the daemon reports on itself.
async fn diagnostics_page(
    State(auth): State<Arc<Auth>>,
    State(diag): State<SharedDiag>,
    headers: HeaderMap,
) -> Response {
    let Some((_, s)) = current(&auth, &headers) else {
        return to_login("/settings/diagnostics");
    };
    let who = page::Who {
        user: &s.user,
        csrf: &s.csrf,
    };
    Html(page::diagnostics(who, diag_now(&diag).as_deref()).into_string()).into_response()
}

/// The same as plain text (logged in), to paste into an issue or a mail.
async fn diagnostics_text(
    State(auth): State<Arc<Auth>>,
    State(diag): State<SharedDiag>,
    headers: HeaderMap,
) -> Response {
    if current(&auth, &headers).is_none() {
        return to_login("/settings/diagnostics");
    }
    let text = diag_now(&diag).map_or_else(
        || "CoSTOS diagnostics: not collected yet, try again in a few seconds\n".to_owned(),
        |d| d.as_text(),
    );
    ([(header::CONTENT_TYPE, "text/plain; charset=utf-8")], text).into_response()
}

/// `/api/diagnostics` (API token): the same as JSON; 503 before the first
/// collection.
async fn api_diagnostics(
    State(tokens): State<Arc<tokens::Tokens>>,
    State(diag): State<SharedDiag>,
    headers: HeaderMap,
) -> Response {
    if let Err(r) = bearer(&tokens, &headers) {
        return r;
    }
    diag_now(&diag).map_or_else(
        || (StatusCode::SERVICE_UNAVAILABLE, "not collected yet").into_response(),
        |d| Json(&*d).into_response(),
    )
}

async fn api_acknowledge(
    State(tokens): State<Arc<tokens::Tokens>>,
    State(doc): State<Arc<doc::Doc>>,
    headers: HeaderMap,
) -> Response {
    let name = match bearer(&tokens, &headers) {
        Ok(n) => n,
        Err(r) => return r,
    };
    let who = format!("API token \"{name}\"");
    let w = who.clone();
    match blocking(move || doc.request_acknowledge(&w)).await {
        Some(Ok(())) => {
            eprintln!("web: {who} acknowledged the alarms");
            (
                StatusCode::ACCEPTED,
                Json(serde_json::json!({
                    "ok": true,
                    "note": "taken by CoSTOS within a second; nothing changes if nothing is latched",
                })),
            )
                .into_response()
        }
        Some(Err(e)) => (StatusCode::SERVICE_UNAVAILABLE, e).into_response(),
        None => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// The tokens page for a session.
fn tokens_view(
    tokens: &tokens::Tokens,
    s: &Session,
    new: Option<(&str, &str)>,
    msg: Option<(bool, &str)>,
) -> Response {
    let who = page::Who {
        user: &s.user,
        csrf: &s.csrf,
    };
    Html(page::tokens(who, &tokens.list(), new, msg).into_string()).into_response()
}

async fn tokens_page(
    State(auth): State<Arc<Auth>>,
    State(tokens): State<Arc<tokens::Tokens>>,
    headers: HeaderMap,
) -> Response {
    match current(&auth, &headers) {
        Some((_, s)) => tokens_view(&tokens, &s, None, None),
        None => to_login("/settings/tokens"),
    }
}

#[derive(serde::Deserialize)]
struct TokenNameForm {
    #[serde(default)]
    csrf: String,
    #[serde(default)]
    name: String,
}

async fn tokens_add(
    State(auth): State<Arc<Auth>>,
    State(tokens): State<Arc<tokens::Tokens>>,
    State(events): State<SharedEvents>,
    headers: HeaderMap,
    Form(f): Form<TokenNameForm>,
) -> Response {
    let s = match check_post(&auth, &headers, &f.csrf) {
        Ok((_, s)) => s,
        Err(r) => return r,
    };
    let now = u64::try_from(now_ms() / 1000).unwrap_or(0);
    match tokens.create(&f.name, &s.user, now) {
        Ok(token) => {
            let name = f.name.trim();
            eprintln!("web: {} made the API token \"{name}\"", s.user);
            user_event(&events, format!("{} made the API token \"{name}\"", s.user));
            tokens_view(&tokens, &s, Some((name, &token)), None)
        }
        Err(e) => tokens_view(&tokens, &s, None, Some((false, &e))),
    }
}

#[derive(serde::Deserialize)]
struct TokenIdForm {
    #[serde(default)]
    csrf: String,
    #[serde(default)]
    id: String,
}

async fn tokens_revoke(
    State(auth): State<Arc<Auth>>,
    State(tokens): State<Arc<tokens::Tokens>>,
    State(events): State<SharedEvents>,
    headers: HeaderMap,
    Form(f): Form<TokenIdForm>,
) -> Response {
    let s = match check_post(&auth, &headers, &f.csrf) {
        Ok((_, s)) => s,
        Err(r) => return r,
    };
    match tokens.revoke(&f.id) {
        Ok(name) => {
            eprintln!("web: {} revoked the API token \"{name}\"", s.user);
            user_event(
                &events,
                format!("{} revoked the API token \"{name}\"", s.user),
            );
            tokens_view(
                &tokens,
                &s,
                None,
                Some((
                    true,
                    &format!("\"{name}\" revoked: it stops working at once."),
                )),
            )
        }
        Err(e) => tokens_view(&tokens, &s, None, Some((false, &e))),
    }
}

async fn backup_page(State(auth): State<Arc<Auth>>, headers: HeaderMap) -> Response {
    match current(&auth, &headers) {
        Some((_, s)) => {
            let who = page::Who {
                user: &s.user,
                csrf: &s.csrf,
            };
            Html(page::backup(who, &[], None).into_string()).into_response()
        }
        None => to_login("/settings/backup"),
    }
}

#[derive(serde::Deserialize)]
struct BackupQuery {
    #[serde(default)]
    secrets: Option<String>,
}

/// The backup file. A GET behind the login (it holds password hashes,
/// and with the box ticked the secrets); downloading is logged.
async fn backup_download(
    State(auth): State<Arc<Auth>>,
    State(doc): State<Arc<doc::Doc>>,
    State(events): State<SharedEvents>,
    headers: HeaderMap,
    Query(q): Query<BackupQuery>,
) -> Response {
    let Some((_, s)) = current(&auth, &headers) else {
        return to_login("/settings/backup");
    };
    let secrets = q.secrets.is_some();
    let user = s.user.clone();
    let now = u64::try_from(now_ms() / 1000).unwrap_or(0);
    let r = blocking(move || -> Result<backup::Backup, String> {
        let rev = doc.active()?;
        backup::make(
            doc.state_dir(),
            rev.revision,
            rev.settings,
            secrets,
            &user,
            now,
        )
    })
    .await;
    match r {
        Some(Ok(b)) => {
            let what = if secrets { " with the secrets" } else { "" };
            eprintln!("web: {} downloaded a backup{what}", s.user);
            user_event(&events, format!("{} downloaded a backup{what}", s.user));
            let day = doc::utc_text(now).get(..10).unwrap_or("").to_owned();
            let body = serde_json::to_string_pretty(&b).unwrap_or_default();
            (
                [
                    (header::CONTENT_TYPE, "application/json".to_owned()),
                    (
                        header::CONTENT_DISPOSITION,
                        format!("attachment; filename=\"costos-backup-{day}.json\""),
                    ),
                    (header::CACHE_CONTROL, "no-store".to_owned()),
                ],
                body,
            )
                .into_response()
        }
        Some(Err(e)) => (StatusCode::SERVICE_UNAVAILABLE, e).into_response(),
        None => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// A restore: the uploaded file and the boxes ticked, then each part in
/// turn (module docs of [`backup`]), each with its own line of result.
async fn backup_restore(
    State(auth): State<Arc<Auth>>,
    State(doc): State<Arc<doc::Doc>>,
    State(tokens): State<Arc<tokens::Tokens>>,
    State(events): State<SharedEvents>,
    headers: HeaderMap,
    mut form: axum::extract::Multipart,
) -> Response {
    let (mut csrf, mut file, mut ticked) = (String::new(), Vec::new(), Vec::new());
    while let Ok(Some(field)) = form.next_field().await {
        let name = field.name().unwrap_or("").to_owned();
        let Ok(bytes) = field.bytes().await else {
            return (StatusCode::BAD_REQUEST, "upload interrupted").into_response();
        };
        match name.as_str() {
            "csrf" => csrf = String::from_utf8_lossy(&bytes).into_owned(),
            "file" => file = bytes.to_vec(),
            other => ticked.push(other.to_owned()),
        }
    }
    let s = match check_post(&auth, &headers, &csrf) {
        Ok((_, s)) => s,
        Err(r) => return r,
    };
    let on = |k: &str| ticked.iter().any(|t| t == k);
    let b = match backup::parse(&file) {
        Ok(b) => b,
        Err(e) => {
            let who = page::Who {
                user: &s.user,
                csrf: &s.csrf,
            };
            return Html(
                page::backup(who, &[], Some((false, &format!("Not restored: {e}")))).into_string(),
            )
            .into_response();
        }
    };
    let mut lines: Vec<(bool, String)> = Vec::new();
    let made = doc::utc_text(b.made_at);
    if on("settings") {
        let (d, user, settings) = (Arc::clone(&doc), s.user.clone(), b.settings.clone());
        let note = format!(
            "restore from the backup of {made} UTC (revision {})",
            b.revision
        );
        let r = blocking(move || {
            let (_, base) = d.editing()?;
            d.save_draft_noted(&settings, base, &user, &note)
        })
        .await;
        lines.push(match r {
            Some(Ok(())) => (
                true,
                "Settings: in the draft; review and apply them (Settings → the draft)".into(),
            ),
            Some(Err(e)) => (false, format!("Settings: {e}")),
            None => (false, "Settings: failed".into()),
        });
    }
    if on("tokens")
        && let Some(t) = &b.tokens
    {
        lines.push(match tokens.replace(t) {
            Ok(n) => (true, format!("API tokens: {n} restored")),
            Err(e) => (false, format!("API tokens: {e}")),
        });
    }
    if on("secrets")
        && let Some(sec) = &b.secrets
    {
        let dir = doc.state_dir();
        for (name, file_name, value) in [
            (
                "Metrics token",
                costos_config::installation::TOKEN_FILE,
                &sec.metrics_token,
            ),
            (
                "Mail password",
                costos_config::mail::PASSWORD_FILE,
                &sec.mail_password,
            ),
            (
                "MQTT password",
                costos_config::mqtt::PASSWORD_FILE,
                &sec.mqtt_password,
            ),
        ] {
            if let Some(v) = value {
                lines.push(
                    match costos_config::installation::write_secret(dir, file_name, Some(v)) {
                        Ok(()) => (true, format!("{name}: restored")),
                        Err(e) => (false, format!("{name}: {e}")),
                    },
                );
            }
        }
    }
    if on("counters") && (b.counters.normal.is_some() || b.counters.shadow.is_some()) {
        let text = serde_json::to_string(&b.counters).unwrap_or_default();
        let d = Arc::clone(&doc);
        let r = blocking(move || d.request_counters(&text)).await;
        lines.push(match r {
            Some(Ok(())) => (
                true,
                "Counters: handed to CoSTOS, taken within a second".into(),
            ),
            Some(Err(e)) => (false, format!("Counters: {e}")),
            None => (false, "Counters: failed".into()),
        });
    }
    // The users last: replacing them ends this session too.
    let mut users_replaced = false;
    if on("users")
        && let Some(u) = &b.users
    {
        lines.push(match auth.replace_users(u) {
            Ok(n) => {
                users_replaced = true;
                (
                    true,
                    format!("Users: {n} restored; everyone logs in again with the old passwords"),
                )
            }
            Err(e) => (false, format!("Users: {e}")),
        });
    }
    let done: Vec<&str> = lines.iter().filter(|l| l.0).map(|l| l.1.as_str()).collect();
    eprintln!(
        "web: {} restored a backup of {made}: {}",
        s.user,
        done.join("; ")
    );
    user_event(
        &events,
        format!(
            "{} restored the backup of {made} UTC ({} part(s))",
            s.user,
            done.len()
        ),
    );
    if lines.is_empty() {
        lines.push((
            false,
            "Nothing restored: none of the ticked parts is in the file".into(),
        ));
    }
    let who = page::Who {
        user: &s.user,
        csrf: &s.csrf,
    };
    let msg = users_replaced.then_some((true, "The users were replaced: log in again."));
    Html(page::backup(who, &lines, msg).into_string()).into_response()
}

/// The latest snapshot, if a control second has come.
fn latest_snapshot(latest: &watch::Receiver<Latest>) -> Option<Arc<Snapshot>> {
    latest.borrow().clone()
}

async fn alarms_page(
    State(auth): State<Arc<Auth>>,
    State(latest): State<watch::Receiver<Latest>>,
    headers: HeaderMap,
) -> Response {
    let Some((_, s)) = current(&auth, &headers) else {
        return to_login("/settings/alarms");
    };
    let snap = latest_snapshot(&latest);
    let who = page::Who {
        user: &s.user,
        csrf: &s.csrf,
    };
    Html(page::alarms(who, snap.as_deref(), None).into_string()).into_response()
}

async fn alarms_post(
    State(auth): State<Arc<Auth>>,
    State(doc): State<Arc<doc::Doc>>,
    State(latest): State<watch::Receiver<Latest>>,
    headers: HeaderMap,
    Form(f): Form<CsrfForm>,
) -> Response {
    let s = match check_post(&auth, &headers, &f.csrf) {
        Ok((_, s)) => s,
        Err(r) => return r,
    };
    let d = Arc::clone(&doc);
    let user = s.user.clone();
    let msg = match blocking(move || d.request_acknowledge(&user)).await {
        Some(Ok(())) => {
            eprintln!("web: {} acknowledged the alarms", s.user);
            (
                true,
                "Acknowledged: CoSTOS clears them at its next control second.".to_owned(),
            )
        }
        Some(Err(e)) => (false, e),
        None => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    let snap = latest_snapshot(&latest);
    let who = page::Who {
        user: &s.user,
        csrf: &s.csrf,
    };
    Html(page::alarms(who, snap.as_deref(), Some((msg.0, &msg.1))).into_string()).into_response()
}

async fn display_view(
    doc: Arc<doc::Doc>,
    s: &Session,
    form: Option<timefmt::DisplayForm>,
    msg: Option<(bool, String)>,
) -> Response {
    let f = match form {
        Some(f) => Ok(f),
        None => blocking(move || doc.editing().map(|(st, _)| timefmt::form_of(&st.display)))
            .await
            .unwrap_or_else(|| Err("busy".into())),
    };
    let who = page::Who {
        user: &s.user,
        csrf: &s.csrf,
    };
    match f {
        Ok(f) => Html(
            page::display(who, &f, msg.as_ref().map(|(ok, m)| (*ok, m.as_str()))).into_string(),
        )
        .into_response(),
        Err(e) => (StatusCode::SERVICE_UNAVAILABLE, e).into_response(),
    }
}

async fn display_page(
    State(auth): State<Arc<Auth>>,
    State(doc): State<Arc<doc::Doc>>,
    headers: HeaderMap,
) -> Response {
    match current(&auth, &headers) {
        Some((_, s)) => display_view(doc, &s, None, None).await,
        None => to_login("/settings/display"),
    }
}

/// The form into the draft (checked like every section when saved).
async fn display_post(
    State(auth): State<Arc<Auth>>,
    State(doc): State<Arc<doc::Doc>>,
    headers: HeaderMap,
    Form(f): Form<timefmt::DisplayForm>,
) -> Response {
    let s = match check_post(&auth, &headers, &f.csrf) {
        Ok((_, s)) => s,
        Err(r) => return r,
    };
    let d = Arc::clone(&doc);
    let user = s.user.clone();
    let form = f.clone();
    let r = blocking(move || {
        let (mut st, base) = d.editing()?;
        st.display = timefmt::display_from(&form)?;
        d.save_draft(&st, base, &user)
    })
    .await;
    match r {
        Some(Ok(())) => {
            eprintln!("web: {} saved a draft (display)", s.user);
            Redirect::to("/settings/review").into_response()
        }
        Some(Err(e)) => display_view(doc, &s, Some(f), Some((false, e))).await,
        None => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// Settings → Manual mode's form: `mode` is `auto`, `off`, `on` or
/// `percent` (with `percent`), `minutes` the duration.
#[derive(serde::Deserialize)]
struct ManualForm {
    csrf: String,
    mode: String,
    #[serde(default)]
    percent: Option<String>,
    #[serde(default)]
    minutes: Option<String>,
}

async fn manual_page(
    State(auth): State<Arc<Auth>>,
    State(latest): State<watch::Receiver<Latest>>,
    headers: HeaderMap,
) -> Response {
    let Some((_, s)) = current(&auth, &headers) else {
        return to_login("/settings/manual");
    };
    let snap = latest_snapshot(&latest);
    let who = page::Who {
        user: &s.user,
        csrf: &s.csrf,
    };
    Html(page::manual(who, snap.as_deref(), None).into_string()).into_response()
}

/// The form as a request, or what is wrong with it.
fn manual_request(f: &ManualForm, user: &str) -> Result<doc::ManualRequest, String> {
    let num = |v: &Option<String>, what: &str| -> Result<u32, String> {
        v.as_deref()
            .unwrap_or("")
            .trim()
            .parse::<u32>()
            .map_err(|_| format!("{what}: a whole number, please"))
    };
    let percent = match f.mode.as_str() {
        "auto" => None,
        "off" => Some(0),
        "on" => Some(100),
        "percent" => {
            let p = num(&f.percent, "speed")?;
            if !(1..=100).contains(&p) {
                return Err("speed: 1 … 100 %".into());
            }
            Some(u8::try_from(p).map_err(|e| e.to_string())?)
        }
        _ => return Err("choose off, on or a speed".into()),
    };
    let minutes = if percent.is_some() {
        num(&f.minutes, "duration")?
    } else {
        0
    };
    let r = doc::ManualRequest {
        percent,
        minutes,
        user: user.to_owned(),
    };
    r.validate()?;
    Ok(r)
}

async fn manual_post(
    State(auth): State<Arc<Auth>>,
    State(doc): State<Arc<doc::Doc>>,
    State(latest): State<watch::Receiver<Latest>>,
    headers: HeaderMap,
    Form(f): Form<ManualForm>,
) -> Response {
    let s = match check_post(&auth, &headers, &f.csrf) {
        Ok((_, s)) => s,
        Err(r) => return r,
    };
    let snap = latest_snapshot(&latest);
    let msg = if snap.as_deref().is_some_and(|x| !page::drives(&x.mode)) {
        (
            false,
            "Not in shadow mode: the BX drives the pump.".to_owned(),
        )
    } else {
        match manual_request(&f, &s.user) {
            Err(e) => (false, e),
            Ok(r) => {
                let d = Arc::clone(&doc);
                let auto = r.percent.is_none();
                match blocking(move || d.request_manual(&r)).await {
                    Some(Ok(())) => {
                        eprintln!("web: {} asked for manual mode: {}", s.user, f.mode);
                        (
                            true,
                            if auto {
                                "Asked: automatic again within a second.".to_owned()
                            } else {
                                "Asked: CoSTOS switches within a second (reload to see it)."
                                    .to_owned()
                            },
                        )
                    }
                    Some(Err(e)) => (false, e),
                    None => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
                }
            }
        }
    };
    let who = page::Who {
        user: &s.user,
        csrf: &s.csrf,
    };
    Html(page::manual(who, snap.as_deref(), Some((msg.0, &msg.1))).into_string()).into_response()
}

async fn clock_page(
    State(auth): State<Arc<Auth>>,
    State(latest): State<watch::Receiver<Latest>>,
    headers: HeaderMap,
) -> Response {
    let Some((_, s)) = current(&auth, &headers) else {
        return to_login("/settings/clock");
    };
    let snap = latest_snapshot(&latest);
    let who = page::Who {
        user: &s.user,
        csrf: &s.csrf,
    };
    Html(page::clock(who, snap.as_deref(), None).into_string()).into_response()
}

async fn clock_post(
    State(auth): State<Arc<Auth>>,
    State(doc): State<Arc<doc::Doc>>,
    State(latest): State<watch::Receiver<Latest>>,
    headers: HeaderMap,
    Form(f): Form<CsrfForm>,
) -> Response {
    let s = match check_post(&auth, &headers, &f.csrf) {
        Ok((_, s)) => s,
        Err(r) => return r,
    };
    let d = Arc::clone(&doc);
    let user = s.user.clone();
    let msg = match blocking(move || d.confirm_clock(&user)).await {
        Some(Ok(())) => {
            eprintln!("web: {} confirmed the clock", s.user);
            (
                true,
                "Confirmed: the held samples move to real time and are sent within a few seconds."
                    .to_owned(),
            )
        }
        Some(Err(e)) => (false, e),
        None => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    let snap = latest_snapshot(&latest);
    let who = page::Who {
        user: &s.user,
        csrf: &s.csrf,
    };
    Html(page::clock(who, snap.as_deref(), Some((msg.0, &msg.1))).into_string()).into_response()
}

/// A revision as a row of the list.
fn revision_row(r: &costos_config::store::Revision, active: u64) -> page::RevisionRow {
    page::RevisionRow {
        n: r.revision,
        when: r.saved_at,
        author: r.author.clone(),
        note: r.note.clone(),
        active: r.revision == active,
        error: None,
    }
}

/// The revisions page for a session, with a message.
async fn revisions_view(doc: Arc<doc::Doc>, s: &Session, msg: Option<(bool, String)>) -> Response {
    let r = blocking(move || -> Result<(Vec<page::RevisionRow>, bool), String> {
        let active = doc.active()?.revision;
        let rows = doc
            .revisions()?
            .into_iter()
            .map(|r| match r {
                Ok(r) => revision_row(&r, active),
                Err((n, e)) => page::RevisionRow {
                    n,
                    when: 0,
                    author: String::new(),
                    note: String::new(),
                    active: false,
                    error: Some(e),
                },
            })
            .collect();
        Ok((rows, doc.draft().is_some()))
    })
    .await;
    let who = page::Who {
        user: &s.user,
        csrf: &s.csrf,
    };
    match r {
        Some(Ok((rows, draft))) => Html(
            page::revisions(
                who,
                &rows,
                draft,
                msg.as_ref().map(|(ok, m)| (*ok, m.as_str())),
            )
            .into_string(),
        )
        .into_response(),
        Some(Err(e)) => (StatusCode::SERVICE_UNAVAILABLE, e).into_response(),
        None => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

async fn revisions_page(
    State(auth): State<Arc<Auth>>,
    State(doc): State<Arc<doc::Doc>>,
    headers: HeaderMap,
) -> Response {
    match current(&auth, &headers) {
        Some((_, s)) => revisions_view(doc, &s, None).await,
        None => to_login("/settings/revisions"),
    }
}

async fn revision_page(
    State(auth): State<Arc<Auth>>,
    State(doc): State<Arc<doc::Doc>>,
    Path(n): Path<u64>,
    headers: HeaderMap,
) -> Response {
    let Some((_, s)) = current(&auth, &headers) else {
        return to_login(&format!("/settings/revisions/{n}"));
    };
    let r = blocking(move || -> Result<_, String> {
        let active = doc.active()?.revision;
        let (r, changes) = doc.revision(n)?;
        Ok((revision_row(&r, active), changes))
    })
    .await;
    let who = page::Who {
        user: &s.user,
        csrf: &s.csrf,
    };
    match r {
        Some(Ok((row, changes))) => {
            let ch: Vec<(String, String, String)> = changes
                .into_iter()
                .map(|c| (c.field, c.from, c.to))
                .collect();
            Html(page::revision(who, &row, &ch).into_string()).into_response()
        }
        Some(Err(e)) => (StatusCode::NOT_FOUND, e).into_response(),
        None => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

#[derive(serde::Deserialize)]
struct RestoreForm {
    #[serde(default)]
    csrf: String,
    n: u64,
}

async fn restore_post(
    State(auth): State<Arc<Auth>>,
    State(doc): State<Arc<doc::Doc>>,
    headers: HeaderMap,
    Form(f): Form<RestoreForm>,
) -> Response {
    let s = match check_post(&auth, &headers, &f.csrf) {
        Ok((_, s)) => s,
        Err(r) => return r,
    };
    let d = Arc::clone(&doc);
    let user = s.user.clone();
    let n = f.n;
    match blocking(move || d.restore_into_draft(n, &user)).await {
        Some(Ok(())) => {
            eprintln!("web: {} made revision {n} the draft (restore)", s.user);
            Redirect::to("/settings/review").into_response()
        }
        Some(Err(e)) => revisions_view(doc, &s, Some((false, e))).await,
        None => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// The review page for a session, with a message.
async fn review_view(doc: Arc<doc::Doc>, s: &Session, msg: Option<(bool, String)>) -> Response {
    let Some(r) = blocking(move || doc.review()).await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let who = page::Who {
        user: &s.user,
        csrf: &s.csrf,
    };
    match r {
        Ok(r) => Html(
            page::review(
                who,
                r.as_ref(),
                msg.as_ref().map(|(ok, m)| (*ok, m.as_str())),
            )
            .into_string(),
        )
        .into_response(),
        Err(e) => (StatusCode::SERVICE_UNAVAILABLE, e).into_response(),
    }
}

async fn review_page(
    State(auth): State<Arc<Auth>>,
    State(doc): State<Arc<doc::Doc>>,
    headers: HeaderMap,
) -> Response {
    match current(&auth, &headers) {
        Some((_, s)) => review_view(doc, &s, None).await,
        None => to_login("/settings/review"),
    }
}

#[derive(serde::Deserialize)]
struct ApplyForm {
    #[serde(default)]
    csrf: String,
    #[serde(default)]
    note: String,
}

async fn apply_post(
    State(auth): State<Arc<Auth>>,
    State(doc): State<Arc<doc::Doc>>,
    headers: HeaderMap,
    Form(f): Form<ApplyForm>,
) -> Response {
    let s = match check_post(&auth, &headers, &f.csrf) {
        Ok((_, s)) => s,
        Err(r) => return r,
    };
    let d = Arc::clone(&doc);
    let user = s.user.clone();
    match blocking(move || d.apply(&user, &f.note)).await {
        Some(Ok((n, restart))) => {
            eprintln!("web: {} applied settings revision {n}", s.user);
            Redirect::to(&format!(
                "/settings?applied={n}{}",
                if restart { "&restart=true" } else { "" }
            ))
            .into_response()
        }
        Some(Err(e)) => review_view(doc, &s, Some((false, e))).await,
        None => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

async fn discard_post(
    State(auth): State<Arc<Auth>>,
    State(doc): State<Arc<doc::Doc>>,
    headers: HeaderMap,
    Form(f): Form<CsrfForm>,
) -> Response {
    let s = match check_post(&auth, &headers, &f.csrf) {
        Ok((_, s)) => s,
        Err(r) => return r,
    };
    let d = Arc::clone(&doc);
    match blocking(move || d.discard()).await {
        Some(Ok(())) => {
            eprintln!("web: {} discarded the settings draft", s.user);
            review_view(doc, &s, Some((true, "Draft discarded.".into()))).await
        }
        Some(Err(e)) => review_view(doc, &s, Some((false, e))).await,
        None => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

async fn users_page(State(auth): State<Arc<Auth>>, headers: HeaderMap) -> Response {
    match current(&auth, &headers) {
        Some((_, s)) => users_view(&auth, &s, None),
        None => to_login("/settings/users"),
    }
}

#[derive(serde::Deserialize)]
struct AddForm {
    #[serde(default)]
    csrf: String,
    name: String,
    password: String,
}

async fn users_add(
    State(auth): State<Arc<Auth>>,
    State(events): State<SharedEvents>,
    headers: HeaderMap,
    Form(f): Form<AddForm>,
) -> Response {
    let s = match check_post(&auth, &headers, &f.csrf) {
        Ok((_, s)) => s,
        Err(r) => return r,
    };
    let a = Arc::clone(&auth);
    let name = f.name.clone();
    match blocking(move || a.add_user(&name, &f.password)).await {
        Some(Ok(())) => {
            eprintln!("web: {} added the user {}", s.user, f.name);
            user_event(&events, format!("{} added the user {}", s.user, f.name));
            users_view(&auth, &s, Some((true, &format!("{} added", f.name))))
        }
        Some(Err(e)) => users_view(&auth, &s, Some((false, &e.to_string()))),
        None => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

#[derive(serde::Deserialize)]
struct RemoveForm {
    #[serde(default)]
    csrf: String,
    name: String,
}

async fn users_remove(
    State(auth): State<Arc<Auth>>,
    State(events): State<SharedEvents>,
    headers: HeaderMap,
    Form(f): Form<RemoveForm>,
) -> Response {
    let s = match check_post(&auth, &headers, &f.csrf) {
        Ok((_, s)) => s,
        Err(r) => return r,
    };
    match auth.remove_user(&s.user, &f.name) {
        Ok(()) => {
            eprintln!("web: {} removed the user {}", s.user, f.name);
            user_event(&events, format!("{} removed the user {}", s.user, f.name));
            users_view(&auth, &s, Some((true, &format!("{} removed", f.name))))
        }
        Err(e) => users_view(&auth, &s, Some((false, &e.to_string()))),
    }
}

#[derive(serde::Deserialize)]
struct PasswordForm {
    #[serde(default)]
    csrf: String,
    current: String,
    new: String,
    new2: String,
}

async fn users_password(
    State(auth): State<Arc<Auth>>,
    State(events): State<SharedEvents>,
    headers: HeaderMap,
    Form(f): Form<PasswordForm>,
) -> Response {
    let (token, s) = match check_post(&auth, &headers, &f.csrf) {
        Ok(x) => x,
        Err(r) => return r,
    };
    if f.new != f.new2 {
        return users_view(&auth, &s, Some((false, "the two new passwords differ")));
    }
    let a = Arc::clone(&auth);
    let user = s.user.clone();
    match blocking(move || a.change_password(&user, &f.current, &f.new, &token)).await {
        Some(Ok(())) => {
            eprintln!("web: {} changed their password", s.user);
            user_event(&events, format!("{} changed their password", s.user));
            users_view(&auth, &s, Some((true, "password changed")))
        }
        Some(Err(e)) => users_view(&auth, &s, Some((false, &e.to_string()))),
        None => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// Query parameters of `/api/history`.
#[derive(Debug, Default, serde::Deserialize)]
struct HistoryQuery {
    /// The last N seconds (relative to the newest sample).
    seconds: Option<u64>,
    /// From, Unix ms.
    from: Option<i64>,
    /// To, Unix ms.
    to: Option<i64>,
    /// At most this many points (default 720).
    points: Option<usize>,
}

/// Default points of a history query: a day in 2-minute steps.
const DEFAULT_POINTS: usize = 720;

/// Resolves the query against the history and averages it down.
fn read_history(h: &history::View, q: &HistoryQuery) -> history::Series {
    let from_ms = match (q.from, q.seconds) {
        (Some(f), _) => Some(f),
        (None, Some(sec)) => {
            // Relative to the newest sample, not the wall clock: the
            // simulator's time line runs ahead of it.
            let span = i64::try_from(sec.saturating_mul(1000)).unwrap_or(i64::MAX);
            h.newest_ms()
                .map(|t| t.saturating_sub(span).saturating_add(1000))
        }
        (None, None) => None,
    };
    h.query(history::Window {
        from_ms,
        to_ms: q.to,
        points: q.points.unwrap_or(DEFAULT_POINTS),
    })
}

async fn history_api(State(h): State<SharedHistory>, Query(q): Query<HistoryQuery>) -> Response {
    // Copy the block list under the lock (microseconds), unpack and
    // average without it: a query over weeks never holds up the control
    // loop's push.
    let view = h.read().unwrap_or_else(PoisonError::into_inner).view();
    let series = read_history(&view, &q);
    Json(series).into_response()
}

/// Query parameters of `/api/history/long`.
#[derive(Debug, Default, serde::Deserialize)]
struct LongQuery {
    /// The last N seconds (wall clock), 1 h … [`vmhistory::MAX_SECONDS`].
    seconds: Option<u64>,
    /// At most this many points (default 720).
    points: Option<usize>,
}

/// The long history from VictoriaMetrics ([`vmhistory`]): the same JSON
/// as `/api/history`. 404 without a metrics address, 502 when
/// VictoriaMetrics doesn't answer (the text says why).
async fn history_long_api(
    State(doc): State<Arc<doc::Doc>>,
    State(vm): State<Arc<vmhistory::Cache>>,
    Query(q): Query<LongQuery>,
) -> Response {
    let Some(src) = doc.metrics_source() else {
        return (
            StatusCode::NOT_FOUND,
            "no VictoriaMetrics address set (Settings -> Installation): only the local history",
        )
            .into_response();
    };
    let seconds = q.seconds.unwrap_or(90 * 86_400);
    let points = q.points.unwrap_or(DEFAULT_POINTS);
    // The queries block (ureq) and can take seconds over a year: off the
    // runtime's only thread, so the live page keeps updating meanwhile.
    let now_s = now_ms().div_euclid(1000);
    match tokio::task::spawn_blocking(move || vm.read(&src, seconds, points, now_s)).await {
        Ok(Ok(series)) => Json(series).into_response(),
        Ok(Err(e)) => (StatusCode::BAD_GATEWAY, format!("VictoriaMetrics: {e}")).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

/// The logged-in user for the header, if any.
fn who_of(auth: &Auth, headers: &HeaderMap) -> Option<Session> {
    current(auth, headers).map(|(_, s)| s)
}

async fn index(
    State(rx): State<watch::Receiver<Latest>>,
    State(auth): State<Arc<Auth>>,
    headers: HeaderMap,
) -> Html<String> {
    let snap = rx.borrow().clone();
    let s = who_of(&auth, &headers);
    let who = s.as_ref().map(|s| page::Who {
        user: &s.user,
        csrf: &s.csrf,
    });
    Html(page::overview(snap.as_deref(), who).into_string())
}

async fn history_page(
    State(h): State<SharedHistory>,
    State(auth): State<Arc<Auth>>,
    State(doc): State<Arc<doc::Doc>>,
    headers: HeaderMap,
) -> Html<String> {
    let capacity = h.read().unwrap_or_else(PoisonError::into_inner).capacity();
    // With VictoriaMetrics set up, the page offers the long ranges too.
    let long = doc.metrics_source().is_some();
    let s = who_of(&auth, &headers);
    let who = s.as_ref().map(|s| page::Who {
        user: &s.user,
        csrf: &s.csrf,
    });
    Html(page::history(capacity, long, who).into_string())
}

/// Now, Unix ms (the users pages' events: they happen on the wall
/// clock, not on a control second).
fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// A users-page event (who did what), logged like the others.
fn user_event(events: &SharedEvents, text: String) {
    let r = events.lock().unwrap_or_else(PoisonError::into_inner).push(
        now_ms(),
        events::Kind::Users,
        events::Level::Info,
        text,
    );
    if let Err(e) = r {
        eprintln!("events: {e}");
    }
}

/// `?kind=…&before=…` of the events page.
#[derive(serde::Deserialize)]
struct EventsQuery {
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    before: Option<u64>,
}

/// Events on one page of `/events`.
const EVENTS_PER_PAGE: usize = 200;

async fn events_page(
    State(events): State<SharedEvents>,
    State(auth): State<Arc<Auth>>,
    headers: HeaderMap,
    Query(q): Query<EventsQuery>,
) -> Html<String> {
    let kind = q.kind.as_deref().and_then(events::Kind::from_name);
    // One more than shown: is there an older page?
    let mut list = events.lock().unwrap_or_else(PoisonError::into_inner).page(
        kind,
        q.before,
        EVENTS_PER_PAGE + 1,
    );
    let more = list.len() > EVENTS_PER_PAGE;
    list.truncate(EVENTS_PER_PAGE);
    let s = who_of(&auth, &headers);
    let who = s.as_ref().map(|s| page::Who {
        user: &s.user,
        csrf: &s.csrf,
    });
    Html(page::events(&list, kind, more, who).into_string())
}

/// `?since=…&limit=…` of `/api/events`.
#[derive(serde::Deserialize)]
struct EventsApiQuery {
    #[serde(default)]
    since: u64,
    #[serde(default)]
    limit: Option<usize>,
}

async fn events_api(
    State(events): State<SharedEvents>,
    Query(q): Query<EventsApiQuery>,
) -> Json<Vec<events::Event>> {
    let limit = q.limit.unwrap_or(500).clamp(1, events::CAPACITY);
    Json(
        events
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .since(q.since, limit),
    )
}

/// The shortest time between two live updates of a page.
///
/// The control publishes once a second, so on a real system this never
/// waits. The simulator can run hundreds of times faster (`--speed 300`)
/// and published every one of its seconds: 230 updates and 1.8 MB a second,
/// more than a browser can clear away, until the tab ran out of memory
/// (measured on 23 Dec 2026). Nobody can read faster than this anyway.
const LIVE_MIN_GAP: Duration = Duration::from_millis(200);

/// The values of `rx`, at most one per `gap`, always the newest one: what
/// was published in between is skipped, never queued (a watch channel
/// holds one value, and it is only looked at again after the gap).
fn newest_every<T: Clone + Send + Sync + 'static>(
    rx: watch::Receiver<T>,
    gap: Duration,
) -> impl tokio_stream::Stream<Item = T> {
    WatchStream::new(rx).throttle(gap)
}

async fn live_stream(
    State(rx): State<watch::Receiver<Latest>>,
) -> Sse<impl tokio_stream::Stream<Item = Result<Event, Infallible>>> {
    let stream = newest_every(rx, LIVE_MIN_GAP).filter_map(|latest| {
        latest.map(|s| {
            Ok(Event::default()
                .event("live")
                .data(page::live(&s).into_string()))
        })
    });
    Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
}

async fn status(State(rx): State<watch::Receiver<Latest>>) -> Response {
    let snap = rx.borrow().clone();
    match snap {
        Some(s) => Json(s.as_ref().clone()).into_response(),
        None => (StatusCode::SERVICE_UNAVAILABLE, "no control second yet").into_response(),
    }
}

/// For monitors (module docs): is the control loop running? Answers
/// from the time of the last control second, so a loop that stopped
/// publishing (stuck, or its backend hanging) turns the check red even
/// though the web server itself still answers.
async fn healthz(State(beat): State<Beat>) -> Response {
    let last = *beat.lock().unwrap_or_else(PoisonError::into_inner);
    match last.map(|t| t.elapsed()) {
        None => (StatusCode::SERVICE_UNAVAILABLE, "starting").into_response(),
        Some(d) if d > STALE_AFTER => (
            StatusCode::SERVICE_UNAVAILABLE,
            format!("stalled: no control second for {} s", d.as_secs()),
        )
            .into_response(),
        Some(_) => (StatusCode::OK, "ok").into_response(),
    }
}

const HTMX: &[u8] = include_bytes!("../assets/htmx.min.js");
const SSE: &[u8] = include_bytes!("../assets/sse.js");
const CSS: &[u8] = include_bytes!("../assets/style.css");
const HISTORY_JS: &[u8] = include_bytes!("../assets/history.js");
/// The light / dark / auto switch (W2).
const THEME_JS: &[u8] = include_bytes!("../assets/theme.js");
const TIME_JS: &[u8] = include_bytes!("../assets/time.js");

async fn asset(Path(file): Path<String>) -> Response {
    let (body, kind) = match file.as_str() {
        "htmx.min.js" => (HTMX, "text/javascript"),
        "sse.js" => (SSE, "text/javascript"),
        "style.css" => (CSS, "text/css"),
        "history.js" => (HISTORY_JS, "text/javascript"),
        "theme.js" => (THEME_JS, "text/javascript"),
        "time.js" => (TIME_JS, "text/javascript"),
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    (
        [
            (header::CONTENT_TYPE, kind),
            // Assets only change with a new binary; a day is plenty.
            (header::CACHE_CONTROL, "public, max-age=86400"),
        ],
        body,
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use http_body_util::BodyExt as _;
    use tower::ServiceExt as _;

    /// The simulator at full speed doesn't flood a page: few updates, and
    /// the last one is the newest value. Values a second apart, as on a
    /// real system, all arrive.
    #[tokio::test]
    async fn live_updates_are_held_back_only_when_too_fast() {
        const GAP: Duration = Duration::from_millis(100);
        let (tx, rx) = watch::channel(0_u32);
        let mut stream = Box::pin(newest_every(rx, GAP));
        assert_eq!(stream.next().await, Some(0));
        // 100 values in about half a second.
        let fast = tokio::spawn(async move {
            for n in 1..=100 {
                tx.send(n).unwrap();
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            tx
        });
        let mut got = Vec::new();
        while got.last() != Some(&100) {
            let next = tokio::time::timeout(Duration::from_secs(5), stream.next());
            got.push(next.await.unwrap().unwrap());
        }
        // Generous above for a slow machine, but far from 100.
        assert!((2..=30).contains(&got.len()), "{got:?}");
        assert!(got.is_sorted(), "{got:?}");

        // Slower than the gap: none is lost.
        let tx = fast.await.unwrap();
        for n in 101..=103 {
            tokio::time::sleep(GAP * 2).await;
            tx.send(n).unwrap();
            assert_eq!(stream.next().await, Some(n));
        }
    }

    async fn get_text(app: Router, uri: &str) -> (StatusCode, String) {
        let resp = app
            .oneshot(Request::get(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        let status = resp.status();
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        (status, String::from_utf8_lossy(&bytes).into_owned())
    }

    #[tokio::test]
    async fn routes() {
        let (tx, rx) = watch::channel::<Latest>(None);
        let app = router(state(rx, 0));
        assert_eq!(
            get_text(app.clone(), "/healthz").await.0,
            StatusCode::SERVICE_UNAVAILABLE
        );
        assert!(
            get_text(app.clone(), "/")
                .await
                .1
                .contains("Waiting for the first")
        );
        tx.send_replace(Some(Arc::new(Snapshot::example())));
        // `/healthz` goes by the heartbeat `Web::publish` sets, not by the
        // snapshot: `healthz_sees_a_stalled_loop`.
        let (st, body) = get_text(app.clone(), "/api/status").await;
        assert_eq!(st, StatusCode::OK);
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["pump"]["percent"], 42);
        assert_eq!(v["mode"]["kind"], "simulator");
        assert!(get_text(app.clone(), "/").await.1.contains("68.4 °C"));
        assert_eq!(
            get_text(app.clone(), "/assets/style.css").await.0,
            StatusCode::OK
        );
        assert!(
            get_text(app.clone(), "/assets/theme.js")
                .await
                .1
                .contains("costos-theme")
        );
        assert_eq!(
            get_text(app, "/assets/nope.js").await.0,
            StatusCode::NOT_FOUND
        );
    }

    /// The live stream delivers a rendered fragment after each publish.
    #[tokio::test]
    async fn events_stream() {
        let (tx, rx) = watch::channel::<Latest>(None);
        tx.send_replace(Some(Arc::new(Snapshot::example())));
        let resp = router(state(rx, 0))
            .oneshot(Request::get("/live").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.headers()[header::CONTENT_TYPE], "text/event-stream");
        let mut body = resp.into_body();
        let frame = tokio::time::timeout(Duration::from_secs(2), body.frame())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let text = String::from_utf8_lossy(frame.data_ref().unwrap()).into_owned();
        assert!(text.starts_with("event: live\ndata: "), "{text}");
        assert!(text.contains("68.4 °C"));
        drop(tx);
    }

    #[test]
    fn start_binds_and_reports_busy_port() {
        let auth = Arc::new(Auth::in_memory());
        let doc = test_doc("start");
        let web = Web::start(
            "127.0.0.1:0".parse().unwrap(),
            60,
            Arc::clone(&auth),
            Arc::clone(&doc),
        )
        .unwrap();
        assert!(Web::start(web.addr(), 0, auth, doc).is_err());
        web.publish(Snapshot::example(), 1000);
        assert_eq!(web.history_len(), (1, 60));
    }

    /// A settings store in a fresh temporary directory, with the
    /// reference installation as revision 1 (as costosd's first start).
    fn test_doc(name: &str) -> Arc<doc::Doc> {
        let d = std::env::temp_dir().join(format!("costos-web-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        costos_config::store::Store::open(d.join("settings"), 10)
            .unwrap()
            .save(
                &costos_config::Settings::reference(),
                0,
                "costosd",
                "first",
                1,
            )
            .unwrap();
        Arc::new(doc::Doc::open(&d, 10).unwrap())
    }

    fn state(rx: watch::Receiver<Latest>, seconds: u64) -> AppState {
        AppState {
            latest: rx,
            history: Arc::new(RwLock::new(History::new(seconds))),
            auth: Arc::new(Auth::in_memory()),
            beat: Arc::new(Mutex::new(None)),
            doc: test_doc(&format!(
                "state-{seconds}-{:?}",
                std::thread::current().id()
            )),
            events: Arc::new(Mutex::new(events::EventLog::memory(100))),
            tokens: Arc::new(tokens::Tokens::in_memory()),
            vm: Arc::new(vmhistory::Cache::default()),
            diag: Arc::new(RwLock::new(None)),
            cal: SharedCal::default(),
        }
    }

    /// Time display: login; the form becomes a draft with the display
    /// section; an unknown zone is refused; every page carries the
    /// setting for time.js.
    #[tokio::test]
    async fn display_page_saves_a_draft() {
        let (_tx, rx) = watch::channel::<Latest>(None);
        let st = state(rx, 7);
        let app = router(st.clone());
        let r = send(app.clone(), "GET", "/settings/display", None, None).await;
        assert_eq!(r.0, StatusCode::SEE_OTHER, "login first");
        let (cookie, csrf) = logged_in(&st, &app).await;
        let r = send(app.clone(), "GET", "/settings/display", Some(&cookie), None).await;
        assert!(
            r.3.contains(r#"<option value="Europe/Berlin""#),
            "the zone list"
        );
        assert!(
            r.3.contains(r#"<meta name="costos-tz""#),
            "the setting for time.js"
        );
        assert!(r.3.contains("/assets/time.js"));
        let body = format!("csrf={csrf}&zone=Atlantis%2FCapital");
        let r = send(
            app.clone(),
            "POST",
            "/settings/display",
            Some(&cookie),
            Some(&body),
        )
        .await;
        assert!(r.3.contains("unknown time zone"), "{}", r.3);
        let body = format!("csrf={csrf}&zone=America%2FNew_York");
        let r = send(
            app.clone(),
            "POST",
            "/settings/display",
            Some(&cookie),
            Some(&body),
        )
        .await;
        assert_eq!(r.0, StatusCode::SEE_OTHER, "to the review");
        let (draft, _) = st.doc.editing().unwrap();
        assert_eq!(
            draft.display,
            costos_config::display::Display {
                browser: false,
                zone: "America/New_York".into()
            }
        );
        let r = send(app.clone(), "GET", "/assets/time.js", None, None).await;
        assert_eq!(r.0, StatusCode::OK);
    }

    /// Manual mode: login, the form becomes a request file the daemon
    /// takes; bad values and shadow mode are refused; the overview shows
    /// the banner while the daemon reports it active.
    #[tokio::test]
    async fn manual_mode_page() {
        use crate::snapshot::{Manual, Mode};
        let (tx, rx) = watch::channel::<Latest>(None);
        let st = state(rx, 6);
        let app = router(st.clone());
        let dir = st.doc.state_dir().to_path_buf();
        let r = send(app.clone(), "GET", "/settings/manual", None, None).await;
        assert_eq!(r.0, StatusCode::SEE_OTHER, "login first");
        let (cookie, csrf) = logged_in(&st, &app).await;
        let mut snap = Snapshot::example();
        snap.mode = Mode::Simulator { day: 0 };
        tx.send_replace(Some(Arc::new(snap.clone())));
        let r = send(app.clone(), "GET", "/settings/manual", Some(&cookie), None).await;
        assert!(
            r.3.contains("Start manual mode") && r.3.contains("safety supervisor still applies")
        );
        let post = |body: String| {
            let (app, cookie) = (app.clone(), cookie.clone());
            async move { send(app, "POST", "/settings/manual", Some(&cookie), Some(&body)).await }
        };

        let r = post(format!("csrf={csrf}&mode=percent&percent=40&minutes=30")).await;
        assert!(r.3.contains("Asked:"), "{}", r.3);
        assert_eq!(
            doc::take_manual(&dir),
            Some(Ok(doc::ManualRequest {
                percent: Some(40),
                minutes: 30,
                user: "alex".into()
            }))
        );
        for bad in [
            "mode=percent&percent=0&minutes=30",
            "mode=percent&percent=101&minutes=30",
            "mode=on&minutes=0",
            "mode=off&minutes=721",
            "mode=off&minutes=x",
            "mode=boost&minutes=5",
        ] {
            let r = post(format!("csrf={csrf}&{bad}")).await;
            assert!(!r.3.contains("Asked:"), "{bad} accepted");
            assert_eq!(doc::take_manual(&dir), None, "{bad}");
        }
        let r = post(format!("csrf={csrf}&mode=auto&minutes=0")).await;
        assert!(r.3.contains("automatic again"));
        assert_eq!(doc::take_manual(&dir).unwrap().unwrap().percent, None);

        // Active: the page offers the way back, the overview a banner.
        snap.manual = Some(Manual {
            percent: 0,
            // 2026-07-10 13:30 UTC: 15:30 in Munich, summer time.
            until_ms: 1_783_690_200_000,
            remaining_s: 1500,
            by: "alex".into(),
        });
        tx.send_replace(Some(Arc::new(snap.clone())));
        let r = send(app.clone(), "GET", "/settings/manual", Some(&cookie), None).await;
        assert!(
            r.3.contains("pump held off") && r.3.contains("25 min left"),
            "{}",
            r.3
        );
        assert!(r.3.contains("Back to automatic now"));
        let r = send(app.clone(), "GET", "/", None, None).await;
        assert!(
            r.3.contains("Manual mode: pump held off until")
                && r.3.contains(r#"datetime="2026-07-10T13:30:00Z""#),
            "{}",
            r.3
        );

        // Shadow mode: refused.
        snap.mode = Mode::Shadow {
            url: "http://x/".into(),
        };
        snap.manual = None;
        tx.send_replace(Some(Arc::new(snap)));
        let r = send(app.clone(), "GET", "/settings/manual", Some(&cookie), None).await;
        assert!(r.3.contains("Not available here"));
        let r = post(format!("csrf={csrf}&mode=on&minutes=5")).await;
        assert!(r.3.contains("Not in shadow mode"));
        assert_eq!(doc::take_manual(&dir), None);
    }

    /// Diagnostics: the page and the text need a login, the JSON a token;
    /// before the first collection all say so; problems sort first.
    #[tokio::test]
    async fn diagnostics_page_text_and_api() {
        let (_tx, rx) = watch::channel::<Latest>(None);
        let st = state(rx, 5);
        let app = router(st.clone());
        let r = send(app.clone(), "GET", "/settings/diagnostics", None, None).await;
        assert_eq!(r.0, StatusCode::SEE_OTHER, "login first");
        let r = send(app.clone(), "GET", "/settings/diagnostics.txt", None, None).await;
        assert_eq!(r.0, StatusCode::SEE_OTHER, "the text too");
        let (cookie, _) = logged_in(&st, &app).await;
        let r = send(
            app.clone(),
            "GET",
            "/settings/diagnostics",
            Some(&cookie),
            None,
        )
        .await;
        assert!(r.3.contains("Not collected yet"), "{}", r.3);
        let r = send(app.clone(), "GET", "/settings", Some(&cookie), None).await;
        assert!(r.3.contains(r#"href="/settings/diagnostics""#));

        *st.diag.write().unwrap() = Some(Arc::new(diagnostics::Diagnostics::example()));
        let r = send(
            app.clone(),
            "GET",
            "/settings/diagnostics",
            Some(&cookie),
            None,
        )
        .await;
        assert_eq!(r.0, StatusCode::OK);
        let (hat, costos) = (
            r.3.find("Watchdog and HAT").unwrap(),
            r.3.find("<h2>CoSTOS").unwrap(),
        );
        assert!(hat < costos, "the group with a warning first");
        assert!(r.3.contains("worth a look") && r.3.contains("1-Wire faults S3"));
        let r = send(
            app.clone(),
            "GET",
            "/settings/diagnostics.txt",
            Some(&cookie),
            None,
        )
        .await;
        assert!(r.3.starts_with("CoSTOS diagnostics, "), "{}", r.3);

        let req = |t: Option<&str>| {
            let mut b = Request::builder().uri("/api/diagnostics");
            if let Some(t) = t {
                b = b.header(header::AUTHORIZATION, format!("Bearer {t}"));
            }
            b.body(Body::empty()).unwrap()
        };
        let resp = app.clone().oneshot(req(None)).await.unwrap();
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
        let token = st.tokens.create("test", "alex", 1).unwrap();
        let resp = app.clone().oneshot(req(Some(&token))).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let b = resp.into_body().collect().await.unwrap().to_bytes();
        assert!(String::from_utf8_lossy(&b).contains(r#""rating":"warn""#));
    }

    /// The events page and API: open to everyone, filtered by kind,
    /// older pages by `before`, the API from `since`.
    #[tokio::test]
    async fn events_page_and_api() {
        use events::{Kind, Level};
        let (_tx, rx) = watch::channel::<Latest>(None);
        let st = state(rx, 0);
        let app = router(st.clone());
        let (code, text) = get_text(app.clone(), "/events").await;
        assert_eq!(code, StatusCode::OK);
        assert!(text.contains("No events yet"));
        {
            let mut log = st.events.lock().unwrap();
            log.push(
                1_765_699_200_000,
                Kind::Pump,
                Level::Info,
                "Pump on at 42 % (ΔT 6.0 K)",
            )
            .unwrap();
            log.push(
                1_765_699_260_000,
                Kind::Alarm,
                Level::Alarm,
                "Alarm: no circulation",
            )
            .unwrap();
        }
        let (_, text) = get_text(app.clone(), "/events").await;
        assert!(text.contains("Pump on at 42 %") && text.contains("no circulation"));
        assert!(text.contains("2025-12-14 08:00"), "UTC without JavaScript");
        assert!(
            text.contains(r#"href="/events" aria-current="page""#),
            "in the navigation"
        );
        let (_, text) = get_text(app.clone(), "/events?kind=alarm").await;
        assert!(!text.contains("Pump on") && text.contains("no circulation"));
        let (_, text) = get_text(app.clone(), "/events?before=2").await;
        assert!(text.contains("Pump on") && !text.contains("no circulation"));
        let (code, json) = get_text(app.clone(), "/api/events?since=1").await;
        assert_eq!(code, StatusCode::OK);
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v.as_array().unwrap().len(), 1);
        assert_eq!(v[0]["kind"], "alarm");
        assert_eq!(v[0]["level"], "alarm");
        assert_eq!(v[0]["seq"], 2);
    }

    /// `/healthz`: starting before the first second, ok while they come,
    /// stalled when they stop.
    #[tokio::test]
    async fn healthz_sees_a_stalled_loop() {
        let (_tx, rx) = watch::channel::<Latest>(None);
        let st = state(rx, 0);
        let app = router(st.clone());
        let (code, text) = get_text(app.clone(), "/healthz").await;
        assert_eq!(
            (code, text.as_str()),
            (StatusCode::SERVICE_UNAVAILABLE, "starting")
        );
        *st.beat.lock().unwrap() = Some(Instant::now());
        assert_eq!(
            get_text(app.clone(), "/healthz").await,
            (StatusCode::OK, "ok".into())
        );
        *st.beat.lock().unwrap() = Instant::now().checked_sub(STALE_AFTER * 2);
        let (code, text) = get_text(app, "/healthz").await;
        assert_eq!(code, StatusCode::SERVICE_UNAVAILABLE);
        assert!(
            text.starts_with("stalled: no control second for 2"),
            "{text}"
        );
    }

    /// A request, optionally with the session cookie and a form body;
    /// returns status, the `Location` and `Set-Cookie` headers, and the
    /// body.
    async fn send(
        app: Router,
        method: &str,
        uri: &str,
        cookie: Option<&str>,
        form: Option<&str>,
    ) -> (StatusCode, String, String, String) {
        let mut r = Request::builder().method(method).uri(uri);
        if let Some(t) = cookie {
            r = r.header(header::COOKIE, format!("other=1; {COOKIE}={t}"));
        }
        if form.is_some() {
            r = r.header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
        }
        let resp = app
            .oneshot(r.body(Body::from(form.unwrap_or("").to_owned())).unwrap())
            .await
            .unwrap();
        let h = |n: header::HeaderName| {
            resp.headers()
                .get(n)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_owned()
        };
        let (loc, set) = (h(header::LOCATION), h(header::SET_COOKIE));
        let status = resp.status();
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            loc,
            set,
            String::from_utf8_lossy(&bytes).into_owned(),
        )
    }

    /// Logs a first user in and returns the session cookie's token and
    /// its form token.
    async fn logged_in(st: &AppState, app: &Router) -> (String, String) {
        let code = st.auth.setup_code().unwrap();
        let r = send(
            app.clone(),
            "POST",
            "/setup",
            None,
            Some(&format!(
                "code={code}&name=alex&password=longenough&password2=longenough"
            )),
        )
        .await;
        let token =
            r.2.split(';')
                .next()
                .unwrap()
                .split_once('=')
                .unwrap()
                .1
                .to_owned();
        let csrf = st.auth.session(&token).unwrap().csrf;
        (token, csrf)
    }

    /// The installation page over HTTP: login needed, the form token
    /// checked, a bad value shown again with the reason, a good one saved
    /// as a draft, reviewed (the PWM marked "restart"), applied as the
    /// next revision by the user; the token set without ever being shown.
    #[tokio::test]
    async fn installation_draft_review_apply() {
        let (_tx, rx) = watch::channel::<Latest>(None);
        let st = state(rx, 1);
        let app = router(st.clone());
        let r = send(app.clone(), "GET", "/settings/installation", None, None).await;
        assert_eq!(r.1, "/login?next=/settings/installation");
        let (cookie, csrf) = logged_in(&st, &app).await;

        let r = send(
            app.clone(),
            "GET",
            "/settings/installation",
            Some(&cookie),
            None,
        )
        .await;
        assert_eq!(r.0, StatusCode::OK);
        assert!(r.3.contains("Higher is not better") && r.3.contains("Which frequency?"));
        assert!(
            r.3.contains(r#"value="500""#),
            "the document's PWM frequency"
        );

        let form = |hz: &str, csrf: &str| {
            format!(
                "csrf={csrf}&web=0.0.0.0%3A8080&history_days=7&metrics_url=&raw_hours=1\
                 &buffer_mb=512&clock_wait=on&pwm_hz={hz}"
            )
        };
        // Wrong form token: refused.
        let r = send(
            app.clone(),
            "POST",
            "/settings/installation",
            Some(&cookie),
            Some(&form("1000", "x")),
        )
        .await;
        assert_eq!(r.0, StatusCode::FORBIDDEN);
        // Out of range: the form again, with the reason and what was typed.
        let r = send(
            app.clone(),
            "POST",
            "/settings/installation",
            Some(&cookie),
            Some(&form("5000", &csrf)),
        )
        .await;
        assert_eq!(r.0, StatusCode::OK);
        assert!(
            r.3.contains("installation.pwm_hz") && r.3.contains(r#"value="5000""#),
            "{}",
            r.3
        );
        assert!(st.doc.draft().is_none());
        // Good: a draft, then the review.
        let r = send(
            app.clone(),
            "POST",
            "/settings/installation",
            Some(&cookie),
            Some(&form("1000", &csrf)),
        )
        .await;
        assert_eq!(
            (r.0, r.1.as_str()),
            (StatusCode::SEE_OTHER, "/settings/review")
        );
        let r = send(app.clone(), "GET", "/settings/review", Some(&cookie), None).await;
        assert!(
            r.3.contains("installation.pwm_hz") && r.3.contains(">restart<"),
            "{}",
            r.3
        );
        // Apply with a note.
        let r = send(
            app.clone(),
            "POST",
            "/settings/apply",
            Some(&cookie),
            Some(&format!("csrf={csrf}&note=pump+asks+for+1+kHz")),
        )
        .await;
        assert_eq!(
            (r.0, r.1.as_str()),
            (StatusCode::SEE_OTHER, "/settings?applied=2&restart=true")
        );
        let rev = st.doc.active().unwrap();
        assert_eq!((rev.revision, rev.settings.installation.pwm_hz), (2, 1000));
        assert_eq!(
            (rev.author.as_str(), rev.note.as_str()),
            ("alex", "pump asks for 1 kHz")
        );
        let r = send(
            app.clone(),
            "GET",
            "/settings?applied=2&restart=true",
            Some(&cookie),
            None,
        )
        .await;
        assert!(r.3.contains("restarts by itself"));

        // The token: set, then the page says so but never shows it.
        let r = send(
            app.clone(),
            "POST",
            "/settings/installation/token",
            Some(&cookie),
            Some(&format!("csrf={csrf}&token=s3cr3t-value")),
        )
        .await;
        assert!(r.3.contains("Token set") && !r.3.contains("s3cr3t-value"));
        assert!(st.doc.token_set());
        let r = send(
            app.clone(),
            "POST",
            "/settings/installation/token",
            Some(&cookie),
            Some(&format!("csrf={csrf}&remove=1")),
        )
        .await;
        assert!(r.3.contains("Token removed"));
        assert!(!st.doc.token_set());
    }

    /// The sensors page over HTTP: a probe the daemon sees but the
    /// settings don't know is listed as found, with its value and check;
    /// giving it a slot makes a draft whose review marks the slot
    /// "restart"; two probes in one slot are refused with the reason.
    #[tokio::test]
    async fn system_page_edits_the_control_settings() {
        let (_tx, rx) = watch::channel::<Latest>(None);
        let st = state(rx, 2);
        let app = router(st.clone());
        let (cookie, csrf) = logged_in(&st, &app).await;

        let r = send(app.clone(), "GET", "/settings/system", Some(&cookie), None).await;
        assert_eq!(r.0, StatusCode::OK);
        assert!(r.3.contains("Switch on at") && r.3.contains("Plausibility checks"));
        // Durations in the page's units: 24 h, 7 days.
        assert!(r.3.contains(r#"name="anti_seize.idle_limit_s""#) && r.3.contains(r#"value="24""#));

        // The page's form, as a browser posts it, with edits.
        let reference = costos_config::Settings::reference();
        let mut form = system::form_of(&reference);
        let mut set = |k: &str, v: &str| {
            form.iter_mut().find(|(n, _)| n == k).unwrap().1 = v.into();
        };
        set("delta_t.on_k", "7");
        set("delta_t.off_k", "9");
        // URL-encoded as a browser does (°, spaces and commas included).
        let enc = |t: &str| -> String {
            t.bytes()
                .map(|b| match b {
                    b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' => {
                        char::from(b).to_string()
                    }
                    _ => format!("%{b:02X}"),
                })
                .collect()
        };
        let body = |form: &[(String, String)]| {
            let mut b = format!("csrf={}", enc(&csrf));
            for (k, v) in form {
                b.push_str(&format!("&{}={}", enc(k), enc(v)));
            }
            b
        };
        // Refused by the control's own check, named, shown again as typed.
        let r = send(
            app.clone(),
            "POST",
            "/settings/system",
            Some(&cookie),
            Some(&body(&form)),
        )
        .await;
        assert_eq!(r.0, StatusCode::OK, "refused, shown again");
        assert!(
            r.3.contains("delta_t.off_k") && r.3.contains(r#"value="9""#),
            "{}",
            r.3
        );
        assert!(st.doc.draft().is_none());

        let mut set = |k: &str, v: &str| {
            form.iter_mut().find(|(n, _)| n == k).unwrap().1 = v.into();
        };
        set("delta_t.off_k", "3");
        set("anti_seize.idle_limit_s", "48");
        set("speed.profile.kind", "ramp");
        let r = send(
            app.clone(),
            "POST",
            "/settings/system",
            Some(&cookie),
            Some(&body(&form)),
        )
        .await;
        assert_eq!(r.1, "/settings/review");
        let d = st.doc.draft().unwrap();
        assert!((d.settings.delta_t.on_k - 7.0).abs() < 1e-6);
        assert_eq!(d.settings.anti_seize.idle_limit_s, 172_800);
        assert_eq!(
            d.settings.speed.profile,
            costos_config::Profile::Ramp {
                percent_per_second: 10
            }
        );
        // Applies without a restart.
        let r = send(app.clone(), "GET", "/settings/review", Some(&cookie), None).await;
        assert!(
            r.3.contains("delta_t.on_k") && !r.3.contains(">restart<"),
            "{}",
            r.3
        );
        // The page now shows the draft, and the reference beside it.
        let r = send(app.clone(), "GET", "/settings/system", Some(&cookie), None).await;
        assert!(r.3.contains(r#"value="48""#) && r.3.contains("reference: 24"));
    }

    /// Backup and restore: the download holds the settings, users,
    /// tokens and counters, the secrets only when asked; a restore puts
    /// the settings into the draft, replaces users and tokens (ending the
    /// session), writes the secrets and leaves the counters for costosd.
    #[tokio::test]
    async fn backup_download_and_restore() {
        let (_tx, rx) = watch::channel::<Latest>(None);
        let st = state(rx, 5);
        let app = router(st.clone());
        let (cookie, csrf) = logged_in(&st, &app).await;
        let dir = st.doc.state_dir().to_path_buf();
        // The test state keeps users and tokens in memory; files as a
        // real installation has them.
        std::fs::write(
            dir.join(auth::USERS_FILE),
            r#"{"users":[{"name":"old","hash":"$argon2id$v=19$m=19456,t=2,p=1$c2FsdHNhbHQ$aGFzaGhhc2hoYXNoaGFzaGhhc2hoYXNoaGFzaGhh","created":1}]}"#,
        )
        .unwrap();
        std::fs::write(dir.join(tokens::FILE), r#"{"tokens":[]}"#).unwrap();
        std::fs::write(dir.join(backup::COUNTERS), r#"{"heat_wh":5}"#).unwrap();
        st.doc.set_mail_password(Some("pw-123")).unwrap();

        assert_eq!(
            send(app.clone(), "GET", "/settings/backup/download", None, None)
                .await
                .1,
            "/login?next=/settings/backup",
            "behind the login"
        );
        let r = send(
            app.clone(),
            "GET",
            "/settings/backup/download",
            Some(&cookie),
            None,
        )
        .await;
        assert_eq!(r.0, StatusCode::OK);
        let plain: backup::Backup = serde_json::from_str(&r.3).unwrap();
        assert!(plain.secrets.is_none() && !r.3.contains("pw-123"));
        let r = send(
            app.clone(),
            "GET",
            "/settings/backup/download?secrets=on",
            Some(&cookie),
            None,
        )
        .await;
        assert!(r.3.contains("pw-123"));
        let mut b: backup::Backup = serde_json::from_str(&r.3).unwrap();
        b.settings.delta_t.on_k = 6.0;
        std::fs::remove_file(dir.join(costos_config::mail::PASSWORD_FILE)).unwrap();

        // The upload, as a browser sends it.
        let boundary = "XyZ";
        let mut body = String::new();
        for (k, v) in [
            ("csrf", csrf.as_str()),
            ("settings", "on"),
            ("tokens", "on"),
            ("secrets", "on"),
            ("counters", "on"),
            ("users", "on"),
        ] {
            body.push_str(&format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n"
            ));
        }
        body.push_str(&format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"b.json\"\r\nContent-Type: application/json\r\n\r\n{}\r\n--{boundary}--\r\n",
            serde_json::to_string(&b).unwrap()
        ));
        let req = Request::builder()
            .method("POST")
            .uri("/settings/backup/restore")
            .header(header::COOKIE, format!("{COOKIE}={cookie}"))
            .header(
                header::CONTENT_TYPE,
                format!("multipart/form-data; boundary={boundary}"),
            )
            .body(Body::from(body))
            .unwrap();
        let resp = app.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let text = String::from_utf8_lossy(&resp.into_body().collect().await.unwrap().to_bytes())
            .into_owned();
        assert!(text.contains("Settings: in the draft"), "{text}");
        assert!(
            text.contains("Users: 1 restored") && text.contains("log in again"),
            "{text}"
        );
        let d = st.doc.draft().unwrap();
        assert!((d.settings.delta_t.on_k - 6.0).abs() < 1e-6);
        assert!(d.note.contains("restore from the backup"));
        assert_eq!(st.doc.mail_password().as_deref(), Some("pw-123"));
        assert!(dir.join(backup::COUNTERS_REQUEST).exists());
        assert_eq!(st.auth.user_names(), vec!["old".to_owned()]);
        assert!(st.auth.session(&cookie).is_none(), "everyone logs in again");
    }

    /// API tokens: made on the page (shown once), accepted by the two
    /// token endpoints, refused without or after revoking; the open API
    /// needs none.
    #[tokio::test]
    async fn api_tokens() {
        let (_tx, rx) = watch::channel::<Latest>(None);
        let st = state(rx, 4);
        let app = router(st.clone());
        let (cookie, csrf) = logged_in(&st, &app).await;
        let call = |method: &'static str, uri: &'static str, token: Option<String>| {
            let app = app.clone();
            async move {
                let mut r = Request::builder().method(method).uri(uri);
                if let Some(t) = token {
                    r = r.header(header::AUTHORIZATION, format!("Bearer {t}"));
                }
                let resp = app.oneshot(r.body(Body::empty()).unwrap()).await.unwrap();
                let status = resp.status();
                let b = resp.into_body().collect().await.unwrap().to_bytes();
                (status, String::from_utf8_lossy(&b).into_owned())
            }
        };
        assert_eq!(
            call("GET", "/api/settings", None).await.0,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(call("GET", "/api/events", None).await.0, StatusCode::OK);

        let r = send(
            app.clone(),
            "POST",
            "/settings/tokens",
            Some(&cookie),
            Some(&format!("csrf={csrf}&name=Home+Assistant")),
        )
        .await;
        let start = r.3.find("value=\"costos_").unwrap() + 7;
        let token = r.3[start..start + 50].to_owned();
        assert!(token.starts_with("costos_"), "{token}");
        // Listed, never shown again.
        let r = send(app.clone(), "GET", "/settings/tokens", Some(&cookie), None).await;
        assert!(r.3.contains("Home Assistant") && !r.3.contains(&token));

        let (code, body) = call("GET", "/api/settings", Some(token.clone())).await;
        assert_eq!(code, StatusCode::OK, "{body}");
        assert!(body.contains("\"revision\":1") && body.contains("delta_t"));
        let (code, _) = call("POST", "/api/alarms/acknowledge", Some(token.clone())).await;
        assert_eq!(code, StatusCode::ACCEPTED);
        let req = std::fs::read_to_string(st.doc.state_dir().join(doc::ACKNOWLEDGE_FILE)).unwrap();
        assert!(req.contains("API token \"Home Assistant\""), "{req}");
        assert_eq!(
            call("GET", "/api/settings", Some("costos_nope".into()))
                .await
                .0,
            StatusCode::UNAUTHORIZED
        );

        let id = st.tokens.list()[0].id.clone();
        let r = send(
            app.clone(),
            "POST",
            "/settings/tokens/revoke",
            Some(&cookie),
            Some(&format!("csrf={csrf}&id={id}")),
        )
        .await;
        assert!(r.3.contains("revoked"));
        assert_eq!(
            call("GET", "/api/settings", Some(token)).await.0,
            StatusCode::UNAUTHORIZED
        );
        // Both changes are in the event log.
        let log = st
            .events
            .lock()
            .unwrap()
            .page(Some(events::Kind::Users), None, 10);
        assert!(log.iter().any(|e| e.text.contains("made the API token")));
        assert!(log.iter().any(|e| e.text.contains("revoked the API token")));
    }

    /// Settings → Integrations: a wrong address is refused with its
    /// field, a good form saves a draft, the password is set without ever
    /// being shown, and the test mail reaches a server.
    /// Settings → MQTT & Home Assistant: off at first; a bad topic is
    /// refused with its field; a good form becomes a draft; the password
    /// goes to its file (never shown, never logged); the login test
    /// against a broker that accepts and one that refuses the password.
    #[tokio::test]
    async fn mqtt_settings_password_and_test() {
        let (_tx, rx) = watch::channel::<Latest>(None);
        let st = state(rx, 3);
        let app = router(st.clone());
        let (cookie, csrf) = logged_in(&st, &app).await;
        let r = send(app.clone(), "GET", "/settings/mqtt", Some(&cookie), None).await;
        assert_eq!(r.0, StatusCode::OK);
        assert!(r.3.contains("Publish to MQTT") && r.3.contains("No password is set"));
        assert!(!r.3.contains(r#"name="enabled" checked"#), "off at first");
        let r = send(app.clone(), "GET", "/settings", Some(&cookie), None).await;
        assert!(r.3.contains(r#"href="/settings/mqtt""#));

        let (port, got) = mqtt::fake_broker::start(0);
        let form = |topic: &str| {
            format!(
                "csrf={csrf}&enabled=on&host=127.0.0.1&port={port}&user=ha&client_id=costos\
                 &topic={topic}&discovery=on&discovery_prefix=homeassistant&every_s=10"
            )
        };
        let r = send(
            app.clone(),
            "POST",
            "/settings/mqtt",
            Some(&cookie),
            Some(&form("costos%2F%23")),
        )
        .await;
        assert_eq!(r.0, StatusCode::OK, "refused, shown again");
        assert!(r.3.contains("mqtt.topic"), "{}", r.3);
        // A private key pasted as the CA: refused, and not echoed.
        let r = send(
            app.clone(),
            "POST",
            "/settings/mqtt",
            Some(&cookie),
            Some(&format!(
                "csrf={csrf}&host=h&port=8883&tls=on&client_id=costos&topic=costos\
                 &discovery_prefix=homeassistant&every_s=10\
                 &ca=-----BEGIN+PRIVATE+KEY-----%0D%0ASECRETSECRET"
            )),
        )
        .await;
        assert!(r.3.contains("contains a private key"), "{}", r.3);
        assert!(!r.3.contains("SECRETSECRET"));
        assert!(st.doc.draft().is_none());
        let r = send(
            app.clone(),
            "POST",
            "/settings/mqtt",
            Some(&cookie),
            Some(&form("home%2Fcostos")),
        )
        .await;
        assert_eq!(r.1, "/settings/review");
        let d = st.doc.draft().unwrap();
        assert!(d.settings.mqtt.enabled && d.settings.mqtt.topic == "home/costos");

        let r = send(
            app.clone(),
            "POST",
            "/settings/mqtt/password",
            Some(&cookie),
            Some(&format!("csrf={csrf}&password=br0ker-pw")),
        )
        .await;
        assert!(r.3.contains("Password set") && !r.3.contains("br0ker-pw"));
        assert!(st.doc.mqtt_password_set());
        let file = st.doc.state_dir().join(costos_config::mqtt::PASSWORD_FILE);
        assert_eq!(std::fs::read_to_string(&file).unwrap().trim(), "br0ker-pw");

        // The login test uses the draft and the password.
        let r = send(
            app.clone(),
            "POST",
            "/settings/mqtt/test",
            Some(&cookie),
            Some(&format!("csrf={csrf}")),
        )
        .await;
        assert!(r.3.contains("accepted the login"), "{}", r.3);
        let connect = String::from_utf8_lossy(&got.lock().unwrap()[0]).into_owned();
        assert!(connect.contains("ha") && connect.contains("br0ker-pw"));
        // A broker that refuses the password says so.
        let (port2, _) = mqtt::fake_broker::start(4);
        let r = send(
            app.clone(),
            "POST",
            "/settings/mqtt",
            Some(&cookie),
            Some(&form("costos").replace(&format!("port={port}"), &format!("port={port2}"))),
        )
        .await;
        assert_eq!(r.1, "/settings/review");
        let r = send(
            app.clone(),
            "POST",
            "/settings/mqtt/test",
            Some(&cookie),
            Some(&format!("csrf={csrf}")),
        )
        .await;
        assert!(r.3.contains("wrong user name or password"), "{}", r.3);
    }

    #[tokio::test]
    async fn integrations_mail_settings_and_test() {
        let (_tx, rx) = watch::channel::<Latest>(None);
        let st = state(rx, 3);
        let app = router(st.clone());
        let (cookie, csrf) = logged_in(&st, &app).await;
        let r = send(
            app.clone(),
            "GET",
            "/settings/integrations",
            Some(&cookie),
            None,
        )
        .await;
        assert_eq!(r.0, StatusCode::OK);
        assert!(r.3.contains("Alarm mails") && r.3.contains("No password is set"));

        let (port, got) = mail::fake_smtp::start();
        let form = |to: &str| {
            format!(
                "csrf={csrf}&enabled=on&server=127.0.0.1&port={port}&security=none&user=\
                 &from=costos%40example.com&to={to}&link=&gap_min=15&alarms=on&safety=on\
                 &system=on&cleared=on"
            )
        };
        let r = send(
            app.clone(),
            "POST",
            "/settings/integrations",
            Some(&cookie),
            Some(&form("alex")),
        )
        .await;
        assert_eq!(r.0, StatusCode::OK, "refused, shown again");
        assert!(
            r.3.contains("mail.to") && r.3.contains(r#"value="alex""#),
            "{}",
            r.3
        );
        assert!(st.doc.draft().is_none());
        let r = send(
            app.clone(),
            "POST",
            "/settings/integrations",
            Some(&cookie),
            Some(&form("alex%40example.com")),
        )
        .await;
        assert_eq!(r.1, "/settings/review");
        let d = st.doc.draft().unwrap();
        assert!(d.settings.mail.enabled && d.settings.mail.port == port);

        let r = send(
            app.clone(),
            "POST",
            "/settings/integrations/password",
            Some(&cookie),
            Some(&format!("csrf={csrf}&password=s3cret-pw")),
        )
        .await;
        assert!(r.3.contains("Password set") && !r.3.contains("s3cret-pw"));
        assert!(st.doc.mail_password_set());

        // The test mail uses the draft.
        let r = send(
            app.clone(),
            "POST",
            "/settings/integrations/test",
            Some(&cookie),
            Some(&format!("csrf={csrf}")),
        )
        .await;
        assert!(
            r.3.contains("Test mail sent to alex@example.com"),
            "{}",
            r.3
        );
        let (_, data) = got.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(data.contains("CoSTOS: test mail"));
    }

    #[tokio::test]
    async fn sensors_assign_a_found_probe() {
        let (tx, rx) = watch::channel::<Latest>(None);
        let st = state(rx, 2);
        let app = router(st.clone());
        let (cookie, csrf) = logged_in(&st, &app).await;
        let mut snap = Snapshot::example();
        snap.mode = snapshot::Mode::Hat {
            drive: true,
            sim: true,
        };
        let probe = |rom: &str| snapshot::Probe {
            rom: rom.into(),
            slot: None,
            celsius: Some(54.3),
            fault: None,
            verdict: Some("clone".into()),
            family: Some("D".into()),
            notes: vec!["byte 7 is 0x66".into()],
            present: true,
        };
        snap.probes = vec![probe("28-0000071a00ff"), probe("28-0000071a00fe")];
        tx.send_replace(Some(Arc::new(snap)));

        let r = send(app.clone(), "GET", "/settings/sensors", Some(&cookie), None).await;
        assert_eq!(r.0, StatusCode::OK);
        assert!(r.3.contains("Found, not assigned") && r.3.contains("28-0000071a00ff"));
        assert!(
            r.3.contains("54.30 °C") && r.3.contains(">clone<"),
            "value and check"
        );
        assert!(r.3.contains("counterfeit_DS18B20"), "the survey is linked");

        let r = send(
            app.clone(),
            "POST",
            "/settings/sensors",
            Some(&cookie),
            Some(&format!(
                "csrf={csrf}&slot_28-0000071a00ff=3&offset_28-0000071a00ff=0.2\
                 &slot_28-0000071a00fe=3&offset_28-0000071a00fe=&s1_offset=8"
            )),
        )
        .await;
        assert_eq!(r.0, StatusCode::OK, "refused, shown again");
        assert!(r.3.contains("S3 is given to both"), "{}", r.3);
        assert!(st.doc.draft().is_none());

        let r = send(
            app.clone(),
            "POST",
            "/settings/sensors",
            Some(&cookie),
            Some(&format!(
                "csrf={csrf}&slot_28-0000071a00ff=3&offset_28-0000071a00ff=0.2\
                 &slot_28-0000071a00fe=&offset_28-0000071a00fe=&s1_offset=8"
            )),
        )
        .await;
        assert_eq!(r.1, "/settings/review");
        let d = st.doc.draft().unwrap();
        let p = &d.settings.installation.onewire["28-0000071a00ff"];
        assert_eq!(p.slot, Some(3));
        assert!(
            !d.settings
                .installation
                .onewire
                .contains_key("28-0000071a00fe"),
            "left as found"
        );
        let r = send(app.clone(), "GET", "/settings/review", Some(&cookie), None).await;
        assert!(r.3.contains("28-0000071a00ff.slot") && r.3.contains(">restart<"));
        assert!(r.3.contains("0.2"), "the offset as written");
    }

    /// SW11 over HTTP: both points and the result as a draft; a refused
    /// point says why and keeps what was typed; an empty temperature isn't
    /// 0 °C; without a login nothing.
    #[tokio::test]
    async fn calibrate_two_probes() {
        let (tx, rx) = watch::channel::<Latest>(None);
        let st = state(rx, 2);
        let app = router(st.clone());
        let url = "/settings/sensors/calibrate";
        let r = send(app.clone(), "GET", url, None, None).await;
        assert!(r.1.starts_with("/login"), "{}", r.1);
        let (cookie, csrf) = logged_in(&st, &app).await;
        let (a, b) = ("28-0000071a00aa", "28-0000071a00bb");
        let bath = |ta: f32, tb: f32, n: usize| {
            let mut snap = Snapshot::example();
            snap.mode = snapshot::Mode::Hat {
                drive: true,
                sim: true,
            };
            snap.probes = [(a, ta), (b, tb)]
                .map(|(rom, c)| snapshot::Probe {
                    rom: rom.into(),
                    slot: None,
                    celsius: Some(c),
                    fault: None,
                    verdict: None,
                    family: None,
                    notes: vec![],
                    present: true,
                })
                .into();
            for _ in 0..n {
                st.cal.lock().unwrap().observe(&snap.probes);
            }
            tx.send_replace(Some(Arc::new(snap)));
        };
        let post = |body: String| {
            let (app, cookie, csrf) = (app.clone(), cookie.clone(), csrf.clone());
            async move {
                let body = format!("csrf={csrf}&{body}");
                send(app, "POST", url, Some(&cookie), Some(&body)).await
            }
        };
        bath(0.5, -0.25, 10);
        let r = send(app.clone(), "GET", url, Some(&cookie), None).await;
        assert!(r.3.contains("10 s") && r.3.contains("CoSTOS drives the pump"));
        let r = post(format!("rom={a}&rom={b}&reference=0,0&do=low")).await;
        assert!(
            r.3.contains("so far") && r.3.contains(r#"value="0,0""#),
            "{}",
            r.3
        );
        bath(0.5, -0.25, 60);
        let r = post(format!("rom={a}&rom={b}&reference=&do=low")).await;
        assert!(r.3.contains("enter the temperature"));
        let r = post("do=save".into()).await;
        assert!(r.3.contains("no point is taken"));
        let r = post(format!("rom={a}&rom={b}&reference=0,0&do=low")).await;
        assert!(r.3.contains("low point is taken for 2 probes"), "{}", r.3);
        assert!(r.3.contains("low: 0.50 in 0.0 °C") && r.3.contains("× 1, -0.50 K"));
        bath(98.5, 97.25, 60);
        let r = post(format!("rom={a}&rom={b}&reference=98.0&do=high")).await;
        assert!(r.3.contains("× 1, -0.50 K"), "{}", r.3);
        let r = post("do=save".into()).await;
        assert_eq!(r.1, "/settings/review");
        let d = st.doc.draft().unwrap();
        let p = &d.settings.installation.onewire;
        assert_eq!((p[a].gain, p[a].offset_k), (1.0, -0.5));
        // (98 − 0) / (97.25 + 0.25) = 1.0051
        assert_eq!((p[b].gain, p[b].offset_k), (1.0051, 0.25));
        assert!(!st.cal.lock().unwrap().any(), "the points are used up");
        // The sensors page shows and keeps the gain.
        let r = send(app.clone(), "GET", "/settings/sensors", Some(&cookie), None).await;
        assert!(r.3.contains(r#"value="1.0051""#), "{}", r.3);
    }

    /// W3 over HTTP: acknowledging leaves the request for costosd (only
    /// offered when something is latched); confirming the clock leaves
    /// clock-set (only offered while samples wait); the revisions list
    /// with "in use", a revision's changes, and restore into the draft
    /// with its note filled in on the review.
    #[tokio::test]
    async fn alarms_clock_and_revisions() {
        let (tx, rx) = watch::channel::<Latest>(None);
        let st = state(rx, 3);
        let app = router(st.clone());
        let (cookie, csrf) = logged_in(&st, &app).await;
        let dir = st.doc.state_dir().to_owned();

        // Nothing latched: no button.
        tx.send_replace(Some(Arc::new(Snapshot::example())));
        let r = send(app.clone(), "GET", "/settings/alarms", Some(&cookie), None).await;
        assert!(r.3.contains("No alarm is active") && !r.3.contains(">Acknowledge<"));
        let mut snap = Snapshot::example();
        snap.alarms = vec!["no circulation".into()];
        snap.inhibit = true;
        snap.latched = true;
        snap.clock_waiting = true;
        tx.send_replace(Some(Arc::new(snap)));
        assert!(
            get_text(app.clone(), "/")
                .await
                .1
                .contains(r#"href="/settings/alarms""#),
            "the overview links it"
        );
        let r = send(app.clone(), "GET", "/settings/alarms", Some(&cookie), None).await;
        assert!(r.3.contains(">Acknowledge<") && r.3.contains("no circulation"));
        let r = send(
            app.clone(),
            "POST",
            "/settings/alarms",
            Some(&cookie),
            Some("csrf=wrong"),
        )
        .await;
        assert_eq!(r.0, StatusCode::FORBIDDEN);
        let r = send(
            app.clone(),
            "POST",
            "/settings/alarms",
            Some(&cookie),
            Some(&format!("csrf={csrf}")),
        )
        .await;
        assert!(r.3.contains("Acknowledged"));
        assert_eq!(doc::take_acknowledge(&dir).as_deref(), Some("alex"));

        let r = send(app.clone(), "GET", "/settings/clock", Some(&cookie), None).await;
        assert!(r.3.contains("The clock is correct now") && r.3.contains("browser-time"));
        let r = send(
            app.clone(),
            "POST",
            "/settings/clock",
            Some(&cookie),
            Some(&format!("csrf={csrf}")),
        )
        .await;
        assert!(r.3.contains("Confirmed"));
        assert!(dir.join(doc::CLOCK_SET_FILE).exists());

        // Revision 2 (a change), then restore 1.
        let (mut s, base) = st.doc.editing().unwrap();
        s.delta_t.on_k = 7.0;
        st.doc.save_draft(&s, base, "alex").unwrap();
        st.doc.apply("alex", "warmer").unwrap();
        let r = send(
            app.clone(),
            "GET",
            "/settings/revisions",
            Some(&cookie),
            None,
        )
        .await;
        assert!(r.3.contains("warmer") && r.3.contains(">in use<") && r.3.contains(">restore<"));
        let r = send(
            app.clone(),
            "GET",
            "/settings/revisions/2",
            Some(&cookie),
            None,
        )
        .await;
        assert!(r.3.contains("delta_t.on_k"), "{}", r.3);
        let r = send(
            app.clone(),
            "POST",
            "/settings/restore",
            Some(&cookie),
            Some(&format!("csrf={csrf}&n=1")),
        )
        .await;
        assert_eq!(r.1, "/settings/review");
        let r = send(app.clone(), "GET", "/settings/review", Some(&cookie), None).await;
        assert!(r.3.contains(r#"value="restore revision 1""#) && r.3.contains("delta_t.on_k"));
    }

    /// The whole login flow over HTTP: setup with the code, the cookie,
    /// the users page, the form token, logout; and what is refused.
    #[tokio::test]
    async fn login_flow() {
        let (_tx, rx) = watch::channel::<Latest>(None);
        let st = state(rx, 0);
        let code = st.auth.setup_code().unwrap();
        let app = router(st.clone());

        // Not logged in: the users page sends to the login, the login (no
        // users yet) to the setup; the overview is public and offers it.
        let r = send(app.clone(), "GET", "/settings", None, None).await;
        assert_eq!(
            (r.0, r.1.as_str()),
            (StatusCode::SEE_OTHER, "/login?next=/settings")
        );
        let r = send(app.clone(), "GET", "/login", None, None).await;
        assert_eq!(r.1, "/setup");
        assert!(get_text(app.clone(), "/").await.1.contains(">Settings<"));

        // Setup: wrong code, differing passwords, then right.
        let r = send(
            app.clone(),
            "POST",
            "/setup",
            None,
            Some("code=nope&name=alex&password=longenough&password2=longenough"),
        )
        .await;
        assert_eq!(r.0, StatusCode::BAD_REQUEST);
        assert!(r.3.contains("wrong setup code"));
        let r = send(
            app.clone(),
            "POST",
            "/setup",
            None,
            Some(&format!(
                "code={code}&name=alex&password=longenough&password2=other123"
            )),
        )
        .await;
        assert!(r.3.contains("differ"));
        let r = send(
            app.clone(),
            "POST",
            "/setup",
            None,
            Some(&format!(
                "code={code}&name=alex&password=longenough&password2=longenough"
            )),
        )
        .await;
        assert_eq!((r.0, r.1.as_str()), (StatusCode::SEE_OTHER, "/settings"));
        assert!(
            r.2.contains("HttpOnly") && r.2.contains("SameSite=Strict"),
            "{}",
            r.2
        );
        let token =
            r.2.split(';')
                .next()
                .unwrap()
                .split_once('=')
                .unwrap()
                .1
                .to_owned();

        // Logged in: the page, with the user and the form token.
        let r = send(app.clone(), "GET", "/settings/users", Some(&token), None).await;
        assert_eq!(r.0, StatusCode::OK);
        assert!(r.3.contains("alex") && r.3.contains("Log out"));
        let csrf = st.auth.session(&token).unwrap().csrf;
        assert!(r.3.contains(&csrf));

        // A POST without (or with a wrong) form token is refused.
        let r = send(
            app.clone(),
            "POST",
            "/settings/users/add",
            Some(&token),
            Some("name=sam&password=password2"),
        )
        .await;
        assert_eq!(r.0, StatusCode::FORBIDDEN);
        let r = send(
            app.clone(),
            "POST",
            "/settings/users/add",
            Some(&token),
            Some(&format!("csrf={csrf}&name=sam&password=password2")),
        )
        .await;
        assert!(r.3.contains("sam added"), "{}", r.3);
        assert_eq!(st.auth.user_names(), ["alex", "sam"]);

        // Login: wrong, then right, and only to a path on this device.
        let r = send(
            app.clone(),
            "POST",
            "/login",
            None,
            Some("name=sam&password=wrongwrong&next=/settings"),
        )
        .await;
        assert_eq!(r.0, StatusCode::UNAUTHORIZED);
        assert!(r.3.contains("wrong name or password"));
        let r = send(
            app.clone(),
            "POST",
            "/login",
            None,
            Some("name=sam&password=password2&next=//evil.example"),
        )
        .await;
        assert_eq!((r.0, r.1.as_str()), (StatusCode::SEE_OTHER, "/"));

        // Logout ends the session and clears the cookie.
        let r = send(
            app.clone(),
            "POST",
            "/logout",
            Some(&token),
            Some(&format!("csrf={csrf}")),
        )
        .await;
        assert!(r.2.contains("Max-Age=0"));
        assert!(st.auth.session(&token).is_none());
        let r = send(app.clone(), "GET", "/setup", None, None).await;
        assert_eq!(r.1, "/login", "setup only once");
    }

    /// `/api/history`: the last N seconds, averaged to the points asked
    /// for; an empty history gives empty arrays, not an error.
    #[tokio::test]
    async fn history_route() {
        let (_tx, rx) = watch::channel::<Latest>(None);
        let st = state(rx, 3600);
        let app = router(st.clone());
        let (code, body) = get_text(app.clone(), "/api/history").await;
        assert_eq!(code, StatusCode::OK);
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["t"].as_array().unwrap().len(), 0);
        {
            let mut h = st.history.write().unwrap();
            for k in 0..3600_i64 {
                let mut s = Snapshot::example();
                s.pump.percent = u8::try_from(k % 100).unwrap();
                h.push(history::Sample::from_snapshot(&s, 1_000_000 + k * 1000));
            }
        }
        let (_, body) = get_text(app.clone(), "/api/history?seconds=600&points=60").await;
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["step_seconds"], 10);
        assert_eq!(v["t"].as_array().unwrap().len(), 60);
        // The window ends at the newest sample.
        assert_eq!(v["t"][59], 1_000_000 + 3590 * 1000);
        assert_eq!(v["temps"].as_array().unwrap().len(), 10, "S1..S10");
        // The page carries the history length for the script, and the
        // script is served.
        let (code, page) = get_text(app.clone(), "/history").await;
        assert_eq!(code, StatusCode::OK);
        assert!(page.contains(r#"data-capacity="3600""#), "{page}");
        assert!(page.contains("/assets/history.js"));
        assert!(page.contains(r#"href="/history" aria-current="page""#));
        assert_eq!(
            get_text(app.clone(), "/assets/history.js").await.0,
            StatusCode::OK
        );
        let (_, body) = get_text(app, "/api/history?from=1000000&to=1009000").await;
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["t"].as_array().unwrap().len(), 10);
    }

    /// `/api/history/long`: 404 without a metrics address (and the page
    /// offers no long ranges); with one, VictoriaMetrics' answer in the
    /// same JSON, asked with the metrics token; 502 when it is gone.
    #[tokio::test]
    async fn history_long_route() {
        let (_tx, rx) = watch::channel::<Latest>(None);
        let st = state(rx, 3600);
        let app = router(st.clone());
        let (code, body) = get_text(app.clone(), "/api/history/long?seconds=7776000").await;
        assert_eq!(code, StatusCode::NOT_FOUND, "{body}");
        let (_, page) = get_text(app.clone(), "/history").await;
        assert!(page.contains(r#"data-long="0""#), "{page}");

        let (url, seen) = vmhistory::fake_vm::start(|q| {
            if q.contains("costos_temperature_") {
                vec![("costos_temperature_01", 55.0)]
            } else {
                Vec::new()
            }
        });
        let mut s = costos_config::Settings::reference();
        s.installation.metrics.url = url;
        costos_config::store::Store::open(st.doc.state_dir().join("settings"), 10)
            .unwrap()
            .save(&s, 1, "test", "metrics", 2)
            .unwrap();
        st.doc.set_token(Some("vm-secret")).unwrap();
        let (code, body) =
            get_text(app.clone(), "/api/history/long?seconds=7776000&points=90").await;
        assert_eq!(code, StatusCode::OK, "{body}");
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["step_seconds"], 86_400, "90 days in 90 points");
        let t = v["t"].as_array().unwrap();
        assert!((90..=92).contains(&t.len()), "{}", t.len());
        assert_eq!(v["temps"][0][3], 55.0);
        assert!(v["temps"][1][3].is_null());
        assert_eq!(
            seen.auth.lock().unwrap().as_deref(),
            Some("Bearer vm-secret")
        );
        let (_, page) = get_text(app.clone(), "/history").await;
        assert!(page.contains(r#"data-long="1""#), "{page}");

        // VictoriaMetrics gone: 502 with the reason.
        let free = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        s.installation.metrics.url = format!("http://127.0.0.1:{free}");
        costos_config::store::Store::open(st.doc.state_dir().join("settings"), 10)
            .unwrap()
            .save(&s, 2, "test", "gone", 3)
            .unwrap();
        let (code, body) = get_text(app, "/api/history/long?seconds=86400").await;
        assert_eq!(code, StatusCode::BAD_GATEWAY);
        assert!(body.contains("VictoriaMetrics"), "{body}");
    }
}
