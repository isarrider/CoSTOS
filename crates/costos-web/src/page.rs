//! The overview page and its live fragment (maud, ARCHITECTURE 7.4).
//!
//! **Structure.** The page is a static frame (head, header, footer) around
//! one element, `#live`. The server renders `#live`'s content once with
//! the page, and then again every second into the Server-Sent Events
//! stream (`GET /events`, event `live`); htmx's SSE extension swaps it in.
//! So there is exactly one renderer for the live part ([`live`]), used for
//! the first paint and for every update.
//!
//! **Without JavaScript** the page still shows the latest state, and a
//! `<noscript>` refresh reloads it every 5 s.
//!
//! **What is on it** (top to bottom, mobile first):
//!
//! | Part | Content |
//! |---|---|
//! | Banners | First, large: the daemon's own problems (clock not synchronized, VictoriaMetrics unreachable for a day; red, `role="alert"`). Then active alarms (red), safety interventions and the inhibit (orange), faulty sensors (grey). Nothing when all is well |
//! | Diagram | [`crate::diagram`] |
//! | Pump | State, speed, what the control chain requested (differs while the supervisor reduces) |
//! | Control | ΔT, ΔT control, speed control, anti-seize, store maximum |
//! | Shadow | Shadow mode only: the BX's pump and speed, this second's comparison, today's agreement |
//! | Counters | Heat, pump hours, starts, pump electricity, hot-water draws today (with S9/S10) |
//! | Footer | Settings revision, metrics push state |

use maud::{DOCTYPE, Markup, html};

use crate::diagram;
use crate::snapshot::{Mode, Snapshot};

fn mode_text(mode: &Mode) -> String {
    match mode {
        Mode::Simulator { day } => format!("Simulator · day {day}"),
        Mode::Shadow { url } => format!("Shadow mode · {url}"),
        Mode::Hat { drive, sim } => format!(
            "HAT{} · {}",
            if *sim { " (simulated)" } else { "" },
            if *drive {
                "CoSTOS drives the pump"
            } else {
                "own sensors, the BX controls"
            }
        ),
    }
}

fn kv(k: &str, v: impl maud::Render) -> Markup {
    html! { div class="kv" { span class="k" { (k) } span class="v" { (v) } } }
}

fn opt_k(k: Option<f32>) -> String {
    k.map_or_else(|| "–".into(), |v| format!("{v:.1} K"))
}

/// The part of the page that is replaced every second.
#[must_use]
pub fn live(s: &Snapshot) -> Markup {
    let faulty: Vec<String> = s
        .sensors
        .iter()
        .filter(|x| x.configured && x.celsius.is_none())
        .map(|x| format!("{} {}: {}", x.label, x.role, diagram::value_text(x)))
        .collect();
    let running = s.pump.percent > 0;
    html! {
        div class="banners" {
            @for p in &s.problems { div class="banner error" role="alert" { (p) } }
            @for a in &s.alarms { div class="banner alarm" { "Alarm: " (a) } }
            @for i in &s.interventions { div class="banner safety" { "Safety: " (i) } }
            @if s.inhibit { div class="banner safety" { "Pump inhibited by the plausibility checks; acknowledge to release" } }
            @for f in &faulty { div class="banner fault" { "Sensor fault: " (f) } }
        }
        div class="layout" {
            section class="card wide scroller" { (diagram::render(s)) }
            section class="card" {
                h2 { "Pump" }
                (kv("State", if running { "running" } else { "off" }))
                (kv("Speed", format!("{} %", s.pump.percent)))
                (kv("Heat output", s.pump.heat_w.map_or_else(
                    || "–".to_owned(),
                    |w| if w.abs() >= 1000.0 { format!("{:.2} kW", w / 1000.0) } else { format!("{w:.0} W") },
                )))
                @if s.pump.requested_percent != s.pump.percent {
                    (kv("Requested", format!("{} % (reduced by the supervisor)", s.pump.requested_percent)))
                }
            }
            section class="card" {
                h2 { "Control" }
                (kv("ΔT collector − store", opt_k(s.control.delta_t)))
                (kv("ΔT control", &s.control.delta_t_status))
                (kv("Speed control", &s.control.speed_status))
                (kv("Anti-seize", &s.control.anti_seize))
                (kv("Store content", s.control.store_kwh.map_or_else(|| "–".to_owned(), |k| format!("{k:.1} kWh"))))
                @if let Some(d) = s.control.upper_coil_dt {
                    (kv("Upper coil (S6 − S7)", if d >= 0.5 {
                        format!("{d:.1} K, heat pump → store")
                    } else if d <= -0.5 {
                        format!("{d:.1} K, store → heating")
                    } else {
                        format!("{d:.1} K")
                    }))
                }
                (kv("Store maximum", if s.control.store_max_reached {
                    format!("reached ({:.0} °C)", s.control.store_max_c)
                } else {
                    format!("below ({:.0} °C)", s.control.store_max_c)
                }))
            }
            @if let Some(sh) = &s.shadow {
                section class="card" {
                    h2 { "Shadow mode: BX Plus" }
                    (kv("BX pump", match (sh.bx_pump_on, sh.bx_percent) {
                        (Some(true), Some(p)) => format!("running, {p} %"),
                        (Some(true), None) => "running".into(),
                        (Some(false), _) => "off".into(),
                        (None, _) => "no data".into(),
                    }))
                    (kv("This second", match sh.class.as_str() {
                        "BothOff" => "agree: both off",
                        "BothOn" => "agree: both on",
                        "OnlyCostos" => "differ: only CoSTOS would run",
                        "OnlyBx" => "differ: only the BX runs",
                        _ => "no BX data",
                    }))
                    (kv("Agreement today", format!("{:.1} %", sh.agree_today_percent)))
                    (kv("Differences today", sh.differences_today))
                }
            }
            section class="card" {
                h2 { "Counters" }
                (kv("Heat into the store", format!("{:.1} kWh", s.counters.heat_kwh)))
                (kv("Pump running", format!("{:.0} h", s.counters.pump_hours)))
                (kv("Pump starts", s.counters.starts))
                (kv("Pump electricity", format!("{:.1} kWh", s.counters.pump_kwh)))
                @if let Some(hw) = &s.counters.hot_water {
                    (kv("Hot water today", format!(
                        "{} draw{}, {:.0} min{}",
                        hw.draws_today,
                        if hw.draws_today == 1 { "" } else { "s" },
                        hw.minutes_today,
                        if hw.drawing { " · drawing now" } else { "" }
                    )))
                }
            }
        }
        footer {
            span { "Settings " (s.settings) }
            @if let Some(m) = &s.metrics { span { (m) } }
            span { "Updated " (s.time) }
        }
    }
}

/// Keeps the diagram's sideways scroll position across live updates.
const SCROLL_JS: &str = r"
(function () {
  var left = null;
  function box() { return document.querySelector('.scroller'); }
  document.addEventListener('htmx:sseBeforeMessage', function () {
    var b = box(); if (b) { left = b.scrollLeft; }
  });
  document.addEventListener('htmx:sseMessage', function () {
    var b = box(); if (b && left !== null) { b.scrollLeft = left; }
  });
  document.addEventListener('DOMContentLoaded', function () {
    var b = box(); if (b) { b.scrollLeft = b.scrollWidth; }
  });
})();
";

/// The pages in the navigation.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Overview,
    History,
    /// The settings and everything under them (users …): login needed.
    Settings,
}

/// The logged-in user, as the pages need it: the name to show and the
/// session's form token for every form (CSRF, `crate::auth`).
#[derive(Clone, Copy, Debug)]
pub struct Who<'a> {
    /// The user's name.
    pub user: &'a str,
    /// The session's form token.
    pub csrf: &'a str,
}

/// The hidden form field with the session's form token.
fn csrf_field(who: Who<'_>) -> Markup {
    html! { input type="hidden" name="csrf" value=(who.csrf); }
}

/// The page links in the header; the current one is marked. Overview and
/// History are open to everyone; Settings needs a login (ARCHITECTURE
/// section 1: only looking is open), so without one it leads to the login
/// page first. Logged in: the user and "Log out".
fn nav(current: Page, who: Option<Who<'_>>) -> Markup {
    let link = |page: Page, href: &str, text: &str| {
        html! {
            @if page == current { a href=(href) aria-current="page" { (text) } }
            @else { a href=(href) { (text) } }
        }
    };
    html! {
        nav class="pages" {
            (link(Page::Overview, "/", "Overview"))
            (link(Page::History, "/history", "History"))
            (link(Page::Settings, "/settings", "Settings"))
            @if let Some(w) = who {
                form class="logout" method="post" action="/logout" {
                    (csrf_field(w))
                    span class="who" { (w.user) }
                    button type="submit" class="link" { "Log out" }
                }
            }
        }
    }
}

/// A plain page (log in, first user, users): head, header, `body`.
fn frame(title: &str, current: Page, who: Option<Who<'_>>, body: &Markup) -> Markup {
    html! {
        (DOCTYPE)
        html lang="en" {
            head {
                meta charset="utf-8";
                meta name="viewport" content="width=device-width, initial-scale=1";
                title { "CoSTOS – " (title) }
                link rel="stylesheet" href="/assets/style.css";
            }
            body {
                header {
                    span class="brand" { "CoSTOS" }
                    span class="mode" { (title) }
                    (nav(current, who))
                }
                main class="narrow" { (body) }
            }
        }
    }
}

/// A message above a form: an error (red) or a confirmation.
fn message(m: Option<(bool, &str)>) -> Markup {
    html! {
        @if let Some((ok, text)) = m {
            @if ok { p class="msg ok" { (text) } } @else { p class="msg err" role="alert" { (text) } }
        }
    }
}

/// The login page. `next` is where to go afterwards (a path).
#[must_use]
pub fn login(error: Option<&str>, next: &str) -> Markup {
    frame(
        "log in",
        Page::Settings,
        None,
        &html! {
            section class="card form" {
                h2 { "Log in" }
                p class="hint" { "The settings need a login. Overview and history don't." }
                (message(error.map(|e| (false, e))))
                form method="post" action="/login" {
                    input type="hidden" name="next" value=(next);
                    label { "Name" input name="name" autocomplete="username" required autofocus; }
                    label { "Password" input type="password" name="password" autocomplete="current-password" required; }
                    button type="submit" { "Log in" }
                }
            }
        },
    )
}

/// The page for the first user, with the setup code from the log.
#[must_use]
pub fn setup(error: Option<&str>) -> Markup {
    frame(
        "first user",
        Page::Settings,
        None,
        &html! {
            section class="card form" {
                h2 { "Make the first user" }
                p class="hint" {
                    "There are no users yet. The setup code is in the log of the device: "
                    code { "docker logs costos 2>&1 | grep setup" }
                    " (or the system journal). It works once."
                }
                (message(error.map(|e| (false, e))))
                form method="post" action="/setup" {
                    label { "Setup code" input name="code" autocomplete="off" required autofocus; }
                    label { "Name" input name="name" autocomplete="username" required; }
                    label { "Password (at least 8 characters)"
                        input type="password" name="password" autocomplete="new-password" minlength="8" required; }
                    label { "Password again"
                        input type="password" name="password2" autocomplete="new-password" minlength="8" required; }
                    button type="submit" { "Make the user and log in" }
                }
            }
        },
    )
}

/// The settings home: one link per section.
#[must_use]
pub fn settings(who: Who<'_>) -> Markup {
    frame(
        "settings",
        Page::Settings,
        Some(who),
        &html! {
            section class="card form" {
                h2 { "Settings" }
                ul class="sections" {
                    li { a href="/settings/users" { "Users" } span class="hint" { " who may change settings, passwords" } }
                }
            }
        },
    )
}

/// The users page (under Settings): the list (remove), a new user, the
/// own password.
#[must_use]
pub fn users(who: Who<'_>, names: &[String], msg: Option<(bool, &str)>) -> Markup {
    frame(
        "settings · users",
        Page::Settings,
        Some(who),
        &html! {
            p class="crumbs" { a href="/settings" { "Settings" } " › Users" }
            (message(msg))
            section class="card form" {
                h2 { "Users" }
                p class="hint" { "Every user may change everything. Who changed what is logged." }
                ul class="users" {
                    @for n in names {
                        li {
                            span { (n) }
                            @if n.as_str() == who.user {
                                span class="hint" { " (you)" }
                            } @else {
                                form method="post" action="/settings/users/remove" {
                                    (csrf_field(who))
                                    input type="hidden" name="name" value=(n);
                                    button type="submit" class="link danger" { "remove" }
                                }
                            }
                        }
                    }
                }
            }
            section class="card form" {
                h2 { "New user" }
                form method="post" action="/settings/users/add" {
                    (csrf_field(who))
                    label { "Name" input name="name" autocomplete="off" required; }
                    label { "Password (at least 8 characters)"
                        input type="password" name="password" autocomplete="new-password" minlength="8" required; }
                    button type="submit" { "Add" }
                }
            }
            section class="card form" {
                h2 { "Your password" }
                form method="post" action="/settings/users/password" {
                    (csrf_field(who))
                    label { "Current password"
                        input type="password" name="current" autocomplete="current-password" required; }
                    label { "New password (at least 8 characters)"
                        input type="password" name="new" autocomplete="new-password" minlength="8" required; }
                    label { "New password again"
                        input type="password" name="new2" autocomplete="new-password" minlength="8" required; }
                    button type="submit" { "Change" }
                }
                p class="hint" { "Your other logged-in browsers are logged out." }
            }
        },
    )
}

/// The history page: the frame for `history.js`, which draws the charts
/// from `/api/history`. `capacity_s` is the history length kept
/// (`--history`), 0 = off.
#[must_use]
pub fn history(capacity_s: usize, who: Option<Who<'_>>) -> Markup {
    html! {
        (DOCTYPE)
        html lang="en" {
            head {
                meta charset="utf-8";
                meta name="viewport" content="width=device-width, initial-scale=1";
                title { "CoSTOS – history" }
                link rel="stylesheet" href="/assets/style.css";
                script src="/assets/history.js" defer {}
            }
            body {
                header {
                    span class="brand" { "CoSTOS" }
                    span class="mode" { "history, from memory" }
                    (nav(Page::History, who))
                }
                main id="history" data-capacity=(capacity_s) {
                    div class="hbar" {
                        div class="presets" role="group" aria-label="Time range" {}
                        span class="hstatus" { "Loading …" }
                    }
                    noscript {
                        p { "The charts need JavaScript. The data itself: "
                            a href="/api/history?seconds=3600" { "/api/history" } }
                    }
                    div class="charts" {}
                    div class="htip" hidden {}
                    details class="htable" {
                        summary { "Table view (every point, newest first)" }
                        div class="twrap" {}
                    }
                }
            }
        }
    }
}

/// The whole overview page. `snap` is `None` before the first control
/// second.
#[must_use]
pub fn overview(snap: Option<&Snapshot>, who: Option<Who<'_>>) -> Markup {
    html! {
        (DOCTYPE)
        html lang="en" {
            head {
                meta charset="utf-8";
                meta name="viewport" content="width=device-width, initial-scale=1";
                title { "CoSTOS" }
                link rel="stylesheet" href="/assets/style.css";
                script src="/assets/htmx.min.js" defer {}
                script src="/assets/sse.js" defer {}
                noscript { meta http-equiv="refresh" content="5"; }
                // On a phone the diagram scrolls sideways (style.css). The
                // live update replaces it every second, which would jump
                // back to the left each time: keep the position across the
                // swap, and start at the right-hand end (store and solar
                // loop, the part that matters most).
                script {
                    (maud::PreEscaped(SCROLL_JS))
                }
            }
            body {
                header {
                    span class="brand" { "CoSTOS" }
                    span class="mode" {
                        @if let Some(s) = snap { (mode_text(&s.mode)) } @else { "starting" }
                    }
                    (nav(Page::Overview, who))
                }
                main id="live" hx-ext="sse" sse-connect="/events" sse-swap="live" {
                    @if let Some(s) = snap {
                        (live(s))
                    } @else {
                        p class="waiting" { "Waiting for the first control second …" }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot::Shadow;

    #[test]
    fn overview_page() {
        let s = Snapshot::example();
        let page = overview(Some(&s), None).into_string();
        assert!(page.starts_with("<!DOCTYPE html>"));
        assert!(page.contains(r#"sse-connect="/events""#));
        assert!(page.contains("Simulator · day 0"));
        assert!(page.contains("1234.5 kWh"));
        assert!(page.contains("2.48 kW"));
        assert!(page.contains("-3.7 K, store → heating"));
        assert!(
            !page.contains("class=\"banner "),
            "no banners when all is well"
        );
        assert!(
            overview(None, None)
                .into_string()
                .contains("Waiting for the first")
        );
    }

    #[test]
    fn banners_and_shadow() {
        let mut s = Snapshot::example();
        s.alarms.push("no circulation".into());
        s.problems.push("Clock not synchronized".into());
        s.interventions.push("collector emergency".into());
        s.sensors[3].celsius = None;
        s.sensors[3].fault = Some("Stale".into());
        s.pump.requested_percent = 60;
        s.shadow = Some(Shadow {
            bx_pump_on: Some(true),
            bx_percent: Some(34),
            agree_today_percent: 97.5,
            differences_today: 3,
            class: "OnlyBx".into(),
        });
        let html = live(&s).into_string();
        assert!(html.contains("banner alarm"));
        // The daemon's own problems come first, marked as an alert.
        let p = html
            .find("banner error\" role=\"alert\">Clock not synchronized")
            .unwrap();
        assert!(p < html.find("banner alarm").unwrap());
        assert!(html.contains("Safety: collector emergency"));
        assert!(html.contains("Sensor fault: S4 flow: Stale"));
        assert!(html.contains("reduced by the supervisor"));
        assert!(html.contains("running, 34 %"));
        assert!(html.contains("only the BX runs"));
        assert!(html.contains("97.5 %"));
    }

    /// Text from the snapshot is escaped (a fault string can't inject HTML).
    #[test]
    fn escapes() {
        let mut s = Snapshot::example();
        s.alarms.push("<script>x</script>".into());
        assert!(!live(&s).into_string().contains("<script>x"));
    }
}
