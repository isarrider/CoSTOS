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
//! | `GET /healthz` | `ok` once the first control second has arrived, else 503 |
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

pub mod diagram;
pub mod history;
pub mod page;
pub mod snapshot;

use std::convert::Infallible;
use std::io;
use std::net::SocketAddr;
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;

use axum::Router;
use axum::extract::{FromRef, Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{Html, IntoResponse, Json, Response};
use axum::routing::get;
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
    addr: SocketAddr,
}

impl Web {
    /// Binds `addr` and starts serving in a background thread, keeping
    /// `history_seconds` of history in memory (0 = none).
    pub fn start(addr: SocketAddr, history_seconds: u64) -> io::Result<Self> {
        let std_listener = std::net::TcpListener::bind(addr)?;
        std_listener.set_nonblocking(true)?;
        let bound = std_listener.local_addr()?;
        let (tx, rx) = watch::channel::<Latest>(None);
        let history: SharedHistory = Arc::new(RwLock::new(History::new(history_seconds)));
        let state = AppState {
            latest: rx,
            history: Arc::clone(&history),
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
                    if let Err(e) = axum::serve(listener, router(state)).await {
                        eprintln!("web: {e}");
                    }
                });
            })?;
        Ok(Self {
            tx,
            history,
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
    }

    /// Samples in the history now, and at most (for the status line).
    #[must_use]
    pub fn history_len(&self) -> (usize, usize) {
        let h = self.history.read().unwrap_or_else(PoisonError::into_inner);
        (h.len(), h.capacity())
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
        .with_state(state)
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

async fn index(State(rx): State<watch::Receiver<Latest>>) -> Html<String> {
    let snap = rx.borrow().clone();
    Html(page::overview(snap.as_deref()).into_string())
}

async fn history_page(State(h): State<SharedHistory>) -> Html<String> {
    let capacity = h.read().unwrap_or_else(PoisonError::into_inner).capacity();
    Html(page::history(capacity).into_string())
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

async fn healthz(State(rx): State<watch::Receiver<Latest>>) -> Response {
    if rx.borrow().is_some() {
        (StatusCode::OK, "ok").into_response()
    } else {
        (StatusCode::SERVICE_UNAVAILABLE, "starting").into_response()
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
        assert_eq!(
            get_text(app.clone(), "/healthz").await,
            (StatusCode::OK, "ok".into())
        );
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
        let web = Web::start("127.0.0.1:0".parse().unwrap(), 60).unwrap();
        assert!(Web::start(web.addr(), 0).is_err());
        web.publish(Snapshot::example(), 1000);
        assert_eq!(web.history_len(), (1, 60));
    }

    fn state(rx: watch::Receiver<Latest>, seconds: u64) -> AppState {
        AppState {
            latest: rx,
            history: Arc::new(RwLock::new(History::new(seconds))),
        }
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
