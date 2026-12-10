//! `costos-web`: the CoSTOS web interface (ARCHITECTURE 7).
//!
//! **Slice 1 (this crate today): the live overview, read-only.**
//!
//! | Route | What |
//! |---|---|
//! | `GET /history` | Charts of the in-memory history (`assets/history.js`): temperatures, pump speed, heat output on one time axis, alarm periods shaded |
//! | `GET /` | The overview page ([`page`]): banners, system diagram ([`diagram`]), pump, control, shadow comparison, counters |
//! | `GET /events` | Server-Sent Events: event `live` with the rendered `#live` fragment after every control second; htmx swaps it in |
//! | `GET /api/status` | The latest [`Snapshot`] as JSON, for scripts and Home Assistant |
//! | `GET /api/history` | CoSTOS's own short-term history ([`history`]), averaged down: `?seconds=3600` (the last hour; default: all kept) or `?from=MS&to=MS` (Unix ms), and `&points=N` (default 720, at most 5000). Columnar JSON |
//! | `GET /healthz` | for monitors (Docker's `HEALTHCHECK` via `costos-bringup health`, Uptime Kuma …): `ok` while control seconds arrive; 503 `starting` before the first, 503 `stalled` when none came for [`STALE_AFTER`] |
//! | `GET /assets/…` | htmx, its SSE extension and the stylesheet, embedded in the binary |
//!
//! Nothing can be changed through the interface yet, so it needs no login
//! (ARCHITECTURE 7.5: status pages are readable without one). Settings,
//! manual mode and the login come in later slices.
//!
//! **How it is wired into the daemon.** [`Web::start`] binds the address
//! right away (so a busy port is an error at start-up, not a silent
//! failure later) and runs the server in a thread of its own with a small
//! tokio runtime. The control loop stays synchronous and never waits for
//! the web side: after each second it calls [`Web::publish`], which only
//! replaces the latest snapshot in a `watch` channel. Every open page
//! receives the newest one; a slow browser skips seconds instead of
//! holding anything up. The same call adds the second to the in-memory
//! history (`--history`), which the web side reads under a lock.

pub mod auth;
pub mod diagram;
pub mod history;
pub mod page;
pub mod snapshot;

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
    beat: Beat,
    addr: SocketAddr,
}

impl Web {
    /// Binds `addr` and starts serving in a background thread, keeping
    /// `history_seconds` of history in memory (0 = none).
    /// `auth` holds the users and sessions (`Auth::open` on the state
    /// directory).
    pub fn start(addr: SocketAddr, history_seconds: u64, auth: Arc<Auth>) -> io::Result<Self> {
        let std_listener = std::net::TcpListener::bind(addr)?;
        std_listener.set_nonblocking(true)?;
        let bound = std_listener.local_addr()?;
        let (tx, rx) = watch::channel::<Latest>(None);
        let history: SharedHistory = Arc::new(RwLock::new(History::new(history_seconds)));
        let beat: Beat = Arc::new(Mutex::new(None));
        let state = AppState {
            latest: rx,
            history: Arc::clone(&history),
            auth,
            beat: Arc::clone(&beat),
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
            tx,
            history,
            beat,
            addr: bound,
        })
    }

    /// The address actually bound (port 0 resolved).
    #[must_use]
    pub const fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// Replaces the latest snapshot and adds it to the history at `t_ms`
    /// (Unix ms). Never waits for a browser; at most for one history query
    /// to finish averaging.
    pub fn publish(&self, snapshot: Snapshot, t_ms: i64) {
        let sample = history::Sample::from_snapshot(&snapshot, t_ms);
        // A poisoned lock (a panic while holding it) still holds valid
        // samples: keep using it rather than stopping the history.
        self.history
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .push(sample);
        self.tx.send_replace(Some(Arc::new(snapshot)));
        *self.beat.lock().unwrap_or_else(PoisonError::into_inner) = Some(Instant::now());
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
        .route("/events", get(events))
        .route("/api/status", get(status))
        .route("/api/history", get(history_api))
        .route("/healthz", get(healthz))
        .route("/assets/{file}", get(asset))
        .route("/login", get(login_page).post(login_post))
        .route("/logout", post(logout_post))
        .route("/setup", get(setup_page).post(setup_post))
        .route("/settings", get(settings_page))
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

async fn settings_page(State(auth): State<Arc<Auth>>, headers: HeaderMap) -> Response {
    match current(&auth, &headers) {
        Some((_, s)) => {
            let who = page::Who {
                user: &s.user,
                csrf: &s.csrf,
            };
            Html(page::settings(who).into_string()).into_response()
        }
        None => to_login("/settings"),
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
    headers: HeaderMap,
) -> Html<String> {
    let capacity = h.read().unwrap_or_else(PoisonError::into_inner).capacity();
    let s = who_of(&auth, &headers);
    let who = s.as_ref().map(|s| page::Who {
        user: &s.user,
        csrf: &s.csrf,
    });
    Html(page::history(capacity, who).into_string())
}

async fn events(
    State(rx): State<watch::Receiver<Latest>>,
) -> Sse<impl tokio_stream::Stream<Item = Result<Event, Infallible>>> {
    let stream = WatchStream::new(rx).filter_map(|latest| {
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

async fn asset(Path(file): Path<String>) -> Response {
    let (body, kind) = match file.as_str() {
        "htmx.min.js" => (HTMX, "text/javascript"),
        "sse.js" => (SSE, "text/javascript"),
        "style.css" => (CSS, "text/css"),
        "history.js" => (HISTORY_JS, "text/javascript"),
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
            .oneshot(Request::get("/events").body(Body::empty()).unwrap())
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
        let web = Web::start("127.0.0.1:0".parse().unwrap(), 60, Arc::clone(&auth)).unwrap();
        assert!(Web::start(web.addr(), 0, auth).is_err());
        web.publish(Snapshot::example(), 1000);
        assert_eq!(web.history_len(), (1, 60));
    }

    fn state(rx: watch::Receiver<Latest>, seconds: u64) -> AppState {
        AppState {
            latest: rx,
            history: Arc::new(RwLock::new(History::new(seconds))),
            auth: Arc::new(Auth::in_memory()),
            beat: Arc::new(Mutex::new(None)),
        }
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
}
