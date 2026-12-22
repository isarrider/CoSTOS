//! The overview page and its live fragment (maud, ARCHITECTURE 7.4).
//!
//! **Structure.** The page is a static frame (head, header, footer) around
//! one element, `#live`. The server renders `#live`'s content once with
//! the page, and then again every second into the Server-Sent Events
//! stream (`GET /live`, event `live`); htmx's SSE extension swaps it in.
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

use maud::{DOCTYPE, Html, html};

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

fn kv(k: &str, v: impl maud::ToHtml) -> Html {
    html! { div class="kv" { span class="k" { (k) } span class="v" { (v) } } }
}

fn opt_k(k: Option<f32>) -> String {
    k.map_or_else(|| "–".into(), |v| format!("{v:.1} K"))
}

/// The part of the page that is replaced every second.
#[must_use]
pub fn live(s: &Snapshot) -> Html {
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
            @if let Some(m) = &s.manual {
                div class="banner safety" {
                    "Manual mode: " (manual_words(m.percent)) " until " (crate::timefmt::time(m.until_ms, crate::timefmt::Fmt::Hm)) " (set by " (m.by) "), then automatic again · "
                    a href="/settings/manual" { "change or end it" }
                }
            }
            @for a in &s.alarms { div class="banner alarm" { "Alarm: " (a) } }
            @for i in &s.interventions { div class="banner safety" { "Safety: " (i) } }
            @if s.inhibit { div class="banner safety" { "Pump inhibited by the plausibility checks: " a href="/settings/alarms" { "acknowledge" } " to release, once the cause is fixed" } }
            @if s.latched && !s.inhibit { div class="banner alarm" { "Latched alarms wait: " a href="/settings/alarms" { "acknowledge" } " once the cause is fixed" } }
            @for f in &faulty { div class="banner fault" { "Sensor fault: " (f) } }
        }
        div class="layout" {
            section class="card wide scroller" { (diagram::render(s)) }
            section class="card" {
                h2 { "Pump" }
                (kv("State", match (running, s.manual.is_some()) {
                    (true, false) => "running",
                    (false, false) => "off",
                    (true, true) => "running (manual mode)",
                    (false, true) => "off (manual mode)",
                }))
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
            span { "Updated " (crate::timefmt::time(s.t_ms, crate::timefmt::Fmt::Hms)) }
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

/// Applies the colour theme chosen in this browser (light or dark;
/// nothing = follow the device) before the first paint, so a dark page
/// never flashes white. Inline on purpose: a separate file would load
/// after the first paint. `assets/theme.js` runs the switch.
const THEME_HEAD: &str = "try{var t=localStorage.getItem('costos-theme');\
if(t==='light'||t==='dark')document.documentElement.setAttribute('data-theme',t);}catch(e){}";

/// What every page's `<head>` has: the stylesheet, the theme applied
/// before the first paint, and the switch's script.
fn head_common() -> Html {
    html! {
        script { (maud::Html::from_already_escaped_const(THEME_HEAD)) }
        // The zone times are shown in: "browser" or an IANA name
        // (Settings → Time display; time.js converts every <time>).
        meta name="costos-tz" content=(crate::timefmt::meta_value());
        link rel="stylesheet" href="/assets/style.css";
        script src="/assets/time.js" defer {}
        script src="/assets/theme.js" defer {}
    }
}

/// The light / dark / auto switch, in every page's header, without a
/// login (it only changes how this screen looks). Hidden until
/// `theme.js` shows it, so without JavaScript there is no dead control.
fn theme_switch() -> Html {
    html! {
        span class="theme" role="group" aria-label="Colour theme" hidden {
            button type="button" data-theme-set="auto" title="Follow the device" { "Auto" }
            button type="button" data-theme-set="light" { "Light" }
            button type="button" data-theme-set="dark" { "Dark" }
        }
    }
}

/// The pages in the navigation.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Overview,
    History,
    Events,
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
fn csrf_field(who: Who<'_>) -> Html {
    html! { input type="hidden" name="csrf" value=(who.csrf); }
}

/// The page links in the header; the current one is marked. Overview and
/// History are open to everyone; Settings needs a login (ARCHITECTURE
/// section 1: only looking is open), so without one it leads to the login
/// page first. Logged in: the user and "Log out".
fn nav(current: Page, who: Option<Who<'_>>) -> Html {
    let link = |page: Page, href: &str, text: &str| {
        html! {
            @if page == current { a href=(href) aria-current="page" { (text) } }
            @else { a href=(href) { (text) } }
        }
    };
    html! {
        (theme_switch())
        nav class="pages" {
            (link(Page::Overview, "/", "Overview"))
            (link(Page::History, "/history", "History"))
            (link(Page::Events, "/events", "Events"))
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
fn frame(title: &str, current: Page, who: Option<Who<'_>>, body: &Html) -> Html {
    html! {
        (DOCTYPE)
        html lang="en" {
            head {
                meta charset="utf-8";
                meta name="viewport" content="width=device-width, initial-scale=1";
                title { "CoSTOS – " (title) }
                (head_common())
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
fn message(m: Option<(bool, &str)>) -> Html {
    html! {
        @if let Some((ok, text)) = m {
            @if ok { p class="msg ok" { (text) } } @else { p class="msg err" role="alert" { (text) } }
        }
    }
}

/// The login page. `next` is where to go afterwards (a path).
#[must_use]
pub fn login(error: Option<&str>, next: &str) -> Html {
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
pub fn setup(error: Option<&str>) -> Html {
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

/// The settings home: the revision in use, a waiting draft, one link per
/// section.
#[must_use]
pub fn settings(who: Who<'_>, doc: &DocStatus, msg: Option<(bool, &str)>) -> Html {
    frame(
        "settings",
        Page::Settings,
        Some(who),
        &html! {
            (message(msg))
            section class="card form" {
                h2 { "Settings" }
                p class="hint" { "In use: " (doc.active) }
                @if doc.draft {
                    p class="msg ok" { "A draft waits: " a href="/settings/review" { "review and apply it" } }
                }
                ul class="sections" {
                    li { a href="/settings/alarms" { "Alarms" } span class="hint" { " acknowledge latched alarms and the pump inhibit" } }
                    li { a href="/settings/clock" { "Clock" } span class="hint" { " confirm a clock set by hand" } }
                    li { a href="/settings/revisions" { "Revisions" } span class="hint" { " every applied change, restore an earlier one" } }
                    li { a href="/settings/system" { "System" } span class="hint" { " when the pump runs, its speed, store maximum, anti-seize, emergency limits, checks" } }
                    li { a href="/settings/sensors" { "Sensors" } span class="hint" { " which 1-Wire probe is which, offsets, genuine or clone" } }
                    li { a href="/settings/installation" { "Installation" } span class="hint" { " web address, history, metrics, PWM frequency" } }
                    li { a href="/settings/integrations" { "Integrations" } span class="hint" { " alarm mails" } }
                    li { a href="/settings/mqtt" { "MQTT & Home Assistant" } span class="hint" { " values on a broker, off until switched on" } }
                    li { a href="/settings/display" { "Time display" } span class="hint" { " the browser's time zone or a fixed one; CoSTOS itself works in UTC" } }
                    li { a href="/settings/manual" { "Manual mode" } span class="hint" { " run or stop the pump by hand for a while; the safety limits still apply" } }
                    li { a href="/settings/diagnostics" { "Diagnostics" } span class="hint" { " version, uptime, watchdog, 1-Wire errors, metrics buffer, MQTT" } }
                    li { a href="/settings/tokens" { "API tokens" } span class="hint" { " for Home Assistant and scripts" } }
                    li { a href="/settings/backup" { "Backup" } span class="hint" { " download, or restore on a new device" } }
                    li { a href="/settings/users" { "Users" } span class="hint" { " who may change settings, passwords" } }
                }
            }
        },
    )
}

/// What the settings home says about the document: the revision in use
/// and whether a draft waits.
#[derive(Clone, Debug, Default)]
pub struct DocStatus {
    /// `revision N (note, author)` in use.
    pub active: String,
    /// A draft waits for review.
    pub draft: bool,
}

/// The installation section as the form shows and returns it (W2): the
/// document's values, or what was typed when saving failed.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Deserialize)]
pub struct InstallationForm {
    /// The session's form token.
    #[serde(default)]
    pub csrf: String,
    /// `HOST:PORT`, empty = off.
    #[serde(default)]
    pub web: String,
    /// Days, 1-31.
    #[serde(default)]
    pub history_days: String,
    /// `http://HOST:PORT`, empty = off.
    #[serde(default)]
    pub metrics_url: String,
    /// Hours, 1-24.
    #[serde(default)]
    pub raw_hours: String,
    /// MB, 1-4096.
    #[serde(default)]
    pub buffer_mb: String,
    /// The checkbox: present (`on`) when ticked.
    #[serde(default)]
    pub clock_wait: Option<String>,
    /// Hz, 100-4000.
    #[serde(default)]
    pub pwm_hz: String,
}

/// The frequency guide behind "Which frequency?" (ARCHITECTURE 5.3).
const PWM_GUIDE: [(&str, &str, &str); 5] = [
    (
        "500 Hz (default)",
        "every listed solar pump; what the RESOL controller uses",
        "🟢 recommended",
    ),
    (
        "1000 Hz",
        "the pump's datasheet names 1 kHz as nominal (some Wilo)",
        "🟢",
    ),
    ("200 Hz", "a slow optocoupler in the signal path", "🟡"),
    ("100 Hz", "the bottom of the range; nothing needs it", "🟡"),
    (
        "2000–4000 Hz",
        "only a load that asks for it (0–10 V converter, fan); the readback is least exact there",
        "🟡",
    ),
];

/// The installation page: addresses, recording, metrics, the PWM
/// frequency (with its "higher is not better" note) and the metrics
/// token, which is a file of its own and never part of a revision.
#[must_use]
pub fn installation(
    who: Who<'_>,
    f: &InstallationForm,
    token_set: bool,
    msg: Option<(bool, &str)>,
) -> Html {
    frame(
        "settings · installation",
        Page::Settings,
        Some(who),
        &html! {
            p class="crumbs" { a href="/settings" { "Settings" } " › Installation" }
            (message(msg))
            form method="post" action="/settings/installation" {
                (csrf_field(who))
                section class="card form" {
                    h2 { "Web interface" }
                    label { "Address (HOST:PORT; 0.0.0.0:8080 = port 8080 on every interface)"
                        input name="web" value=(f.web) placeholder="0.0.0.0:8080" required autocomplete="off"; }
                    p class="hint" { "Required: this page is the only way to change anything. If CoSTOS can't open the address (an IP this device no longer has, a port taken), it uses 0.0.0.0:8080 instead, or the first free port up to 8089, and says so in its log." }
                    label { "History kept for the charts, days (1–31)"
                        input name="history_days" type="number" min="1" max="31" required value=(f.history_days); }
                    p class="hint" { "About 0.35 MB a day with the HAT. Kept in memory, saved at a clean stop." }
                }
                section class="card form" {
                    h2 { "Metrics (VictoriaMetrics)" }
                    label { "Address (http://HOST:PORT; empty = no metrics)"
                        input name="metrics_url" value=(f.metrics_url) placeholder="http://victoriametrics:8428" autocomplete="off"; }
                    p class="hint" { "VictoriaMetrics v1.114.0 or later (the samples are sent zstd-compressed). The token is set below, outside the settings. "
                        "With an address, History also offers 90 days and a year, read from here (read only)." }
                    label { "While it can't be reached: hours kept uncompressed (1–24)"
                        input name="raw_hours" type="number" min="1" max="24" required value=(f.raw_hours); }
                    label { "All waiting samples together at most, MB (1–4096)"
                        input name="buffer_mb" type="number" min="1" max="4096" required value=(f.buffer_mb); }
                    label class="check" {
                        input type="checkbox" name="clock_wait" checked[f.clock_wait.is_some()];
                        " Hold samples until the clock is synchronized (recommended: never sends a wrong time)"
                    }
                }
                section class="card form" {
                    h2 { "Pump output" }
                    label { "PWM frequency, Hz (100–4000)"
                        input name="pwm_hz" type="number" min="100" max="4000" required value=(f.pwm_hz); }
                    p class="note" {
                        strong { "Higher is not better. " }
                        "The pump only reads the duty. 500 Hz suits every listed solar pump (the RESOL uses 512 Hz); "
                        "choose 1000 Hz only if the pump's datasheet names it as nominal, and more only for a load that asks for it."
                    }
                    details class="guide" {
                        summary { "Which frequency?" }
                        table {
                            thead { tr { th { "Frequency" } th { "When" } th { "Rating" } } }
                            tbody {
                                @for (hz, when, rating) in PWM_GUIDE {
                                    tr { td { (hz) } td { (when) } td { (rating) } }
                                }
                            }
                        }
                        p class="hint" { "A higher frequency also radiates more edges from the cable (500 Hz: 8 times fewer than 4 kHz)." }
                    }
                }
                section class="card form" {
                    p class="hint" {
                        "Saving makes a draft; nothing changes before you apply it on the review page. "
                        "These values are read when CoSTOS starts, so applying them restarts it by itself "
                        "(about half a minute; the pump is off meanwhile)."
                    }
                    button type="submit" { "Save as draft and review" }
                }
            }
            section class="card form" {
                h2 { "Metrics token" }
                p class="hint" {
                    "Sent to VictoriaMetrics as a bearer token. Kept in its own file in the state directory, "
                    "never in a settings revision, and never shown here. "
                    @if token_set { strong { "A token is set." } } @else { "No token is set." }
                    " Used for sending from the next start of CoSTOS; History reads with it at once. "
                    "Behind vmauth the token needs read rights (/api/v1/query_range) too, not only the import."
                }
                form method="post" action="/settings/installation/token" {
                    (csrf_field(who))
                    label { "New token"
                        input type="password" name="token" autocomplete="off"; }
                    button type="submit" { "Set" }
                }
                @if token_set {
                    form method="post" action="/settings/installation/token" {
                        (csrf_field(who))
                        input type="hidden" name="remove" value="1";
                        button type="submit" class="link danger" { "Remove the token" }
                    }
                }
            }
        },
    )
}

/// Settings → Integrations (ARCHITECTURE 6.7): the alarm mails. The
/// section saves a draft like every settings page; the password is a file
/// of its own (set or removed below the form, never shown), and "Send test
/// mail" sends one with what the form holds after saving.
#[must_use]
pub fn integrations(
    who: Who<'_>,
    f: &crate::mail::MailForm,
    password_set: bool,
    msg: Option<(bool, &str)>,
) -> Html {
    let check = |name: &str, on: bool, text: &str| {
        html! {
            label class="check" {
                input type="checkbox" name=(name) checked[on];
                " " (text)
            }
        }
    };
    let sec = |value: &str, text: &str| {
        html! { option value=(value) selected[f.security == value] { (text) } }
    };
    frame(
        "settings · integrations",
        Page::Settings,
        Some(who),
        &html! {
            p class="crumbs" { a href="/settings" { "Settings" } " › Integrations" }
            (message(msg))
            form method="post" action="/settings/integrations" {
                (csrf_field(who))
                section class="card form" {
                    h2 { "Alarm mails" }
                    p class="hint" {
                        "CoSTOS mails when something needs a person: an alarm, a safety intervention, "
                        "its own problems (an unclean stop, the watchdog, VictoriaMetrics unreachable for an hour, its buffer filling up). "
                        "What happens within the gap below is collected into one mail, so a flapping "
                        "sensor gives one mail, not hundreds. A dead or unpowered controller can't "
                        "mail about itself: for that, a \"no data\" alert on the costos_* series in "
                        "VictoriaMetrics or Grafana, on another machine."
                    }
                    (check("enabled", f.enabled.is_some(), "Send alarm mails"))
                    label { "SMTP server"
                        input name="server" value=(f.server) placeholder="smtp.example.com" autocomplete="off"; }
                    label { "Connection"
                        select name="security" {
                            (sec("starttls", "STARTTLS (usually port 587)"))
                            (sec("tls", "TLS (usually port 465)"))
                            (sec("none", "unencrypted (port 25, a relay on your own network only)"))
                        }
                    }
                    label { "Port"
                        input name="port" type="number" min="1" max="65535" required value=(f.port); }
                    label { "User name (empty: no login)"
                        input name="user" value=(f.user) autocomplete="off"; }
                    p class="hint" { "The password is set below, outside the settings." }
                    label { "Sender address"
                        input name="from" value=(f.from) placeholder="costos@example.com" autocomplete="off"; }
                    p class="hint" { "Many providers only accept the account's own address here." }
                    label { "Recipients (separated by commas)"
                        input name="to" value=(f.to) placeholder="you@example.com" autocomplete="off"; }
                    label { "Link to the web interface in each mail (optional)"
                        input name="link" value=(f.link) placeholder="http://costos.local:8080/" autocomplete="off"; }
                    label { "At most one mail every, minutes (1–1440)"
                        input name="gap_min" type="number" min="1" max="1440" required value=(f.gap_min); }
                }
                section class="card form" {
                    h2 { "What to mail" }
                    (check("alarms", f.alarms.is_some(), "Alarms: sensor faults, no circulation, ΔT too high, night circulation, swapped sensors, the pump inhibit"))
                    (check("safety", f.safety.is_some(), "Safety interventions: collector or store emergency stop"))
                    (check("system", f.system.is_some(), "CoSTOS itself: started after an unclean stop, watchdog, clock, VictoriaMetrics unreachable for an hour, metrics buffer filling"))
                    (check("cleared", f.cleared.is_some(), "Also when it is over again"))
                }
                section class="card form" {
                    p class="hint" { "Saving makes a draft; it applies from the next second after review, without a restart." }
                    button type="submit" { "Save as draft and review" }
                }
            }
            section class="card form" {
                h2 { "Password" }
                p class="hint" {
                    "For the login above (often an app password). Kept in its own file in the state "
                    "directory, never in a settings revision, and never shown here. "
                    @if password_set { strong { "A password is set." } } @else { "No password is set." }
                }
                form method="post" action="/settings/integrations/password" {
                    (csrf_field(who))
                    label { "New password"
                        input type="password" name="password" autocomplete="new-password"; }
                    button type="submit" { "Set" }
                }
                @if password_set {
                    form method="post" action="/settings/integrations/password" {
                        (csrf_field(who))
                        input type="hidden" name="remove" value="1";
                        button type="submit" class="link danger" { "Remove the password" }
                    }
                }
            }
            section class="card form" {
                h2 { "Test" }
                p class="hint" {
                    "Sends a test mail with the settings as saved (the draft if there is one, else "
                    "those in use) and the password above, and says what the server answered. "
                    "Takes up to about 20 seconds when the server doesn't answer."
                }
                form method="post" action="/settings/integrations/test" {
                    (csrf_field(who))
                    button type="submit" { "Send test mail" }
                }
            }
        },
    )
}

/// Settings → Time display (ARCHITECTURE 6.3, "Time"): how times are
/// shown. CoSTOS works in UTC; this only changes what people read.
#[must_use]
pub fn display(who: Who<'_>, f: &crate::timefmt::DisplayForm, msg: Option<(bool, &str)>) -> Html {
    let now = jiff::Timestamp::now().as_millisecond();
    let zones = crate::timefmt::zones();
    frame(
        "settings · time display",
        Page::Settings,
        Some(who),
        &html! {
            p class="crumbs" { a href="/settings" { "Settings" } " › Time display" }
            (message(msg))
            section class="card form" {
                h2 { "Time display" }
                p class="hint" {
                    "CoSTOS works in UTC: the control's time of day, “today”, the anti-seize start and the night "
                    "window, the events, the history, the revisions. UTC has no daylight-saving jumps, and the sun's "
                    "daily path is the same in UTC all year. This page only says how times are " em { "shown" } "; "
                    "it never changes what CoSTOS does. MQTT, the API and VictoriaMetrics always get UTC."
                }
                p {
                    "Now: " (crate::timefmt::time(now, crate::timefmt::Fmt::Dts))
                    " · UTC " (crate::timefmt::iso(now))
                    br;
                    span class="hint" { "Shown here in " span data-tz-name { (crate::timefmt::zone_name()) } "." }
                }
                form method="post" action="/settings/display" {
                    (csrf_field(who))
                    label class="check" {
                        input type="checkbox" name="browser" checked[f.browser.is_some()];
                        " On the web interface, use each browser's own time zone (recommended)"
                    }
                    label { "Time zone for mails, texts without a browser, and the web interface when the box above is off"
                        select name="zone" id="zone" {
                            @for z in &zones {
                                option value=(z) selected[*z == f.zone] { (z) }
                            }
                        }
                    }
                    p class="hint" {
                        "This browser's zone: " strong id="browser-zone" { "–" } " "
                        button type="button" id="use-browser-zone" hidden { "Use it" }
                    }
                    button type="submit" { "Save as draft and review" }
                }
                script { (maud::Html::from_already_escaped_const("(function(){var z;try{z=Intl.DateTimeFormat().resolvedOptions().timeZone;}catch(e){}if(!z)return;var s=document.getElementById('browser-zone'),b=document.getElementById('use-browser-zone'),sel=document.getElementById('zone');s.textContent=z;if([].some.call(sel.options,function(o){return o.value===z;})){b.hidden=false;b.onclick=function(){sel.value=z;};}})();")) }
            }
        },
    )
}

/// A manual duty in words.
fn manual_words(percent: u8) -> String {
    match percent {
        0 => "pump held off".into(),
        100 => "pump at full speed".into(),
        p => format!("pump at {p} %"),
    }
}

/// Time left in words: "25 min", "2 h 05 min" (rounded up: "1 min"
/// until the very end).
fn left(seconds: u64) -> String {
    let min = seconds.div_ceil(60);
    if min < 60 {
        format!("{min} min")
    } else {
        format!("{} h {:02} min", min / 60, min % 60)
    }
}

/// Whether CoSTOS drives the pump in this mode (manual mode only then:
/// in shadow mode the BX does, and CoSTOS's decision is only compared).
#[must_use]
pub const fn drives(mode: &crate::snapshot::Mode) -> bool {
    match mode {
        crate::snapshot::Mode::Simulator { .. } => true,
        crate::snapshot::Mode::Hat { drive, .. } => *drive,
        crate::snapshot::Mode::Shadow { .. } => false,
    }
}

/// Settings → Manual mode (ARCHITECTURE 7.1): the pump on, off or at a
/// speed, for a while; the safety supervisor still applies; it ends by
/// itself, and with a restart.
#[must_use]
pub fn manual(who: Who<'_>, snap: Option<&Snapshot>, msg: Option<(bool, &str)>) -> Html {
    let max = crate::doc::MANUAL_MAX_MINUTES;
    frame(
        "settings · manual mode",
        Page::Settings,
        Some(who),
        &html! {
            p class="crumbs" { a href="/settings" { "Settings" } " › Manual mode" }
            (message(msg))
            section class="card form" {
                h2 { "Manual mode" }
                @match snap {
                    None => p { "CoSTOS is starting; no control second yet." },
                    Some(s) if !drives(&s.mode) => p {
                        "Not available here: in shadow mode the BX drives the pump and CoSTOS only "
                        "compares its decisions. Use the BX's own manual mode."
                    },
                    Some(s) => {
                        @match &s.manual {
                            Some(m) => {
                                p { strong { "Active: " (manual_words(m.percent)) } " until " (crate::timefmt::time(m.until_ms, crate::timefmt::Fmt::Hm))
                                    " (" (left(m.remaining_s)) " left), set by " (m.by) "." }
                                form method="post" action="/settings/manual" {
                                    (csrf_field(who))
                                    input type="hidden" name="mode" value="auto";
                                    input type="hidden" name="minutes" value="0";
                                    button type="submit" { "Back to automatic now" }
                                }
                            }
                            None => p { "Automatic: CoSTOS decides. Pump now " (s.pump.percent) " %." },
                        }
                        p class="hint" {
                            "Manual mode replaces the control's decision for a while, for a test, filling, "
                            "bleeding air or work on the system. " strong { "The safety supervisor still applies:" }
                            " the collector and store emergency limits, a faulty sensor and the minimum off time "
                            "still stop the pump, and the inhibit and a tripped output hold it off. The store "
                            "maximum does " em { "not" } " apply (it is a control setting; the store emergency "
                            "limit does). It always ends by itself (at most " (max / 60) " h) and with a restart "
                            "of CoSTOS; while the pump is held off, the collector may stagnate on a sunny day."
                        }
                        form method="post" action="/settings/manual" {
                            (csrf_field(who))
                            fieldset {
                                legend { "Pump" }
                                label class="check" { input type="radio" name="mode" value="off" checked; " Off" }
                                label class="check" { input type="radio" name="mode" value="on"; " On, full speed" }
                                label class="check" { input type="radio" name="mode" value="percent"; " At a speed:" }
                                label { "Speed, % (for “At a speed”)"
                                    input name="percent" type="number" min="1" max="100" value="50"; }
                            }
                            label { "For how long, minutes (1–" (max) ")"
                                input name="minutes" type="number" min="1" max=(max) required value="30"; }
                            button type="submit" { "Start manual mode" }
                        }
                    }
                }
            }
        },
    )
}

/// Settings → Diagnostics (ARCHITECTURE 7.1): the daemon's report on
/// itself, one card per group, worst first; a link to the same as text.
#[must_use]
pub fn diagnostics(who: Who<'_>, d: Option<&crate::diagnostics::Diagnostics>) -> Html {
    use crate::diagnostics::Rating;
    let chip = |r: Rating| match r {
        Rating::Bad => html! { span class="chip bad" { "needs attention" } },
        Rating::Warn => html! { span class="chip warn" { "worth a look" } },
        Rating::Ok | Rating::Info => html! { span class="chip ok" { "fine" } },
    };
    // Groups with a problem first, the rest in the daemon's order (a
    // stable sort keeps it).
    let mut groups: Vec<&crate::diagnostics::Group> =
        d.map(|d| d.groups.iter().collect()).unwrap_or_default();
    groups.sort_by_key(|g| match g.worst() {
        Rating::Bad => 0,
        Rating::Warn => 1,
        Rating::Ok | Rating::Info => 2,
    });
    frame(
        "settings · diagnostics",
        Page::Settings,
        Some(who),
        &html! {
            p class="crumbs" { a href="/settings" { "Settings" } " › Diagnostics" }
            @match d {
                None => p class="hint" { "Not collected yet: the daemon reports every few seconds after its start. Reload in a moment." },
                Some(d) => {
                    p class="hint" {
                        "Collected " (crate::timefmt::time(d.collected_ms, crate::timefmt::Fmt::Hms)) " (every 5 s; reload for newer). Overall: " (chip(d.worst()))
                        " · " a href="/settings/diagnostics.txt" { "as text" }
                        " (to paste into an issue or a mail) · as JSON at "
                        code { "/api/diagnostics" } " with an API token."
                    }
                    @for g in &groups {
                        section class="card" {
                            h2 { (g.title) " " (chip(g.worst())) }
                            table class="changes diag" {
                                @for r in &g.rows {
                                    tr {
                                        th { (r.name) }
                                        td { @if !r.rating.mark().is_empty() { (r.rating.mark()) " " } (r.value) }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        },
    )
}

/// Settings → MQTT & Home Assistant (ARCHITECTURE 6.8): the broker, the
/// topics, discovery; the password (a file of its own); a connection
/// test. Off until someone ticks "Publish" here and applies the draft.
#[must_use]
pub fn mqtt(
    who: Who<'_>,
    f: &crate::mqtt::MqttForm,
    password_set: bool,
    msg: Option<(bool, &str)>,
) -> Html {
    let check = |name: &str, on: bool, text: &str| {
        html! {
            label class="check" {
                input type="checkbox" name=(name) checked[on];
                " " (text)
            }
        }
    };
    frame(
        "settings · mqtt",
        Page::Settings,
        Some(who),
        &html! {
            p class="crumbs" { a href="/settings" { "Settings" } " › MQTT & Home Assistant" }
            (message(msg))
            form method="post" action="/settings/mqtt" {
                (csrf_field(who))
                section class="card form" {
                    h2 { "MQTT" }
                    p class="hint" {
                        "CoSTOS publishes its values to an MQTT broker, for Home Assistant or anything "
                        "else that reads MQTT: every temperature, the pump, ΔT, the heat output and "
                        "counters, the alarms. " strong { "Read only:" } " it takes no commands over MQTT. "
                        "Off until “Publish” is ticked and the draft applied."
                    }
                    (check("enabled", f.enabled.is_some(), "Publish to MQTT"))
                    label { "Broker"
                        input name="host" value=(f.host) placeholder="homeassistant.local" autocomplete="off"; }
                    label { "Port"
                        input name="port" type="number" min="1" max="65535" required value=(f.port); }
                    (check("tls", f.tls.is_some(), "Encrypt (TLS) and check the broker's certificate"))
                    p class="hint" {
                        "Needed when the broker isn't in your own network; fine without it for Home Assistant's "
                        "Mosquitto add-on beside CoSTOS (port 1883). With TLS the port is usually 8883, and the "
                        "broker's name above must be the one in its certificate."
                    }
                    details class="guide" open[!f.ca.is_empty()] {
                        summary { "The broker has a certificate from your own CA" }
                        label { "The CA's certificate (PEM; empty: the public CAs, e.g. Let's Encrypt)"
                            textarea name="ca" rows="6" spellcheck="false" placeholder="-----BEGIN CERTIFICATE-----" { (f.ca) } }
                        p class="hint" { "Only the certificate (" code { "ca.crt" } "), never a key. Then only this CA counts, not the public ones." }
                    }
                    label { "User name (empty: no login)"
                        input name="user" value=(f.user) autocomplete="off"; }
                    p class="hint" { "The password is set below, outside the settings." }
                    label { "Client id (1–23 letters, digits, - or _)"
                        input name="client_id" value=(f.client_id) required autocomplete="off"; }
                    label { "Topic"
                        input name="topic" value=(f.topic) required autocomplete="off"; }
                    p class="hint" {
                        "Values go to " code { (f.topic) "/state" } " (one JSON object), the availability to "
                        code { (f.topic) "/status" } " (online / offline, also sent by the broker if CoSTOS "
                        "goes away without a word). All retained."
                    }
                    label { "Send the values every, seconds (1–3600)"
                        input name="every_s" type="number" min="1" max="3600" required value=(f.every_s); }
                    p class="hint" { "A pump start or stop and every alarm go out at once regardless." }
                }
                section class="card form" {
                    h2 { "Home Assistant" }
                    (check("discovery", f.discovery.is_some(), "Discovery: every value appears in Home Assistant by itself, as one “CoSTOS” device"))
                    label { "Discovery prefix"
                        input name="discovery_prefix" value=(f.discovery_prefix) required autocomplete="off"; }
                    p class="hint" { "Home Assistant's default is homeassistant; change it only if you changed it there." }
                }
                section class="card form" {
                    p class="hint" { "Saving makes a draft; it applies from the next second after review, without a restart." }
                    button type="submit" { "Save as draft and review" }
                }
            }
            section class="card form" {
                h2 { "Password" }
                p class="hint" {
                    "For the login above. Kept in its own file in the state directory, never in a "
                    "settings revision, and never shown here. "
                    @if password_set { strong { "A password is set." } } @else { "No password is set." }
                }
                form method="post" action="/settings/mqtt/password" {
                    (csrf_field(who))
                    label { "New password"
                        input type="password" name="password" autocomplete="new-password"; }
                    button type="submit" { "Set" }
                }
                @if password_set {
                    form method="post" action="/settings/mqtt/password" {
                        (csrf_field(who))
                        input type="hidden" name="remove" value="1";
                        button type="submit" class="link danger" { "Remove the password" }
                    }
                }
            }
            section class="card form" {
                h2 { "Test" }
                p class="hint" {
                    "Logs in to the broker with the settings as saved (the draft if there is one, else "
                    "those in use) and the password above, and says what it answered. Publishes nothing."
                }
                form method="post" action="/settings/mqtt/test" {
                    (csrf_field(who))
                    button type="submit" { "Test the connection" }
                }
            }
        },
    )
}

/// The slots of the 1-Wire probes and what each measures.
pub const SLOT_NAMES: [(u8, &str); 9] = [
    (2, "store bottom"),
    (3, "store top"),
    (4, "flow"),
    (5, "return"),
    (6, "to store (heat pump)"),
    (7, "to house"),
    (8, "house return"),
    (9, "cold water in"),
    (10, "hot water out"),
];

/// One probe on the sensors page: what the document (or the form being
/// corrected) says, and what the buses show.
#[derive(Clone, Debug)]
pub struct ProbeRow {
    /// ROM ID.
    pub rom: String,
    /// The slot in the document or the form; `None` = not assigned.
    pub slot: Option<u8>,
    /// The offset as written in the form, K.
    pub offset: String,
    /// The gain as written in the form.
    pub gain: String,
    /// What the buses show, if the probe is seen (HAT only).
    pub live: Option<crate::snapshot::Probe>,
    /// In the settings already (else only found on a bus).
    pub known: bool,
}

/// The verdict chip: genuine green, suspect amber, clone or not a
/// DS18B20 red, not checked yet grey.
fn verdict_chip(p: Option<&crate::snapshot::Probe>) -> Html {
    let (class, text) = match p.and_then(|p| p.verdict.as_deref()) {
        Some("likely genuine") => ("chip ok", "likely genuine".to_owned()),
        Some("suspect") => ("chip warn", "suspect".to_owned()),
        Some(v) => ("chip bad", v.to_owned()),
        None if p.is_some_and(|p| !p.present) => ("chip off", "missing".to_owned()),
        None => ("chip off", "not checked yet".to_owned()),
    };
    let title = p.map(|p| {
        let mut t = p.notes.join("; ");
        if let Some(f) = &p.family {
            t = format!("family {f}: {t}");
        }
        t
    });
    html! { span class=(class) title=[title] { (text) } }
}

/// A probe's value: °C, the fault, or "missing".
fn probe_value(p: Option<&crate::snapshot::Probe>) -> String {
    match p {
        None => "–".into(),
        Some(p) if !p.present => "missing".into(),
        Some(p) => p.celsius.map_or_else(
            || p.fault.clone().unwrap_or_else(|| "–".into()),
            |c| format!("{c:.2} °C"),
        ),
    }
}

/// The sensors page: every probe known or found, its value and clone
/// check, the slot it is assigned to and its offset; probes found but not
/// assigned first, highlighted, so swapping one is "fit the new probe,
/// give it the slot". `hat`: the daemon runs the HAT (else nothing is
/// seen on a bus and probes can only be entered by ROM ID).
#[must_use]
pub fn sensors(
    who: Who<'_>,
    rows: &[ProbeRow],
    s1_offset: &str,
    hat: bool,
    msg: Option<(bool, &str)>,
) -> Html {
    let found: Vec<&ProbeRow> = rows
        .iter()
        .filter(|r| r.slot.is_none() && r.live.as_ref().is_some_and(|l| l.present))
        .collect();
    let select = |r: &ProbeRow| {
        html! {
            select name=(format!("slot_{}", r.rom)) aria-label=(format!("slot of {}", r.rom)) {
                option value="" selected[r.slot.is_none()] { "– not used" }
                @for (n, what) in SLOT_NAMES {
                    option value=(n) selected[r.slot == Some(n)] { "S" (n) " " (what) }
                }
            }
        }
    };
    frame(
        "settings · sensors",
        Page::Settings,
        Some(who),
        &html! {
            p class="crumbs" { a href="/settings" { "Settings" } " › Sensors" }
            (message(msg))
            @if !found.is_empty() {
                section class="card form found" {
                    h2 { "Found, not assigned" }
                    @for r in &found {
                        p { code { (r.rom) } " now " strong { (probe_value(r.live.as_ref())) } " " (verdict_chip(r.live.as_ref())) }
                    }
                    p class="hint" { "Give it a slot in the table below. Swapping a dead probe: fit the new one, give it the old one's slot, and forget the old one." }
                }
            }
            form method="post" action="/settings/sensors" {
                (csrf_field(who))
                section class="card form wide" {
                    h2 { "1-Wire probes (S2–S10)" }
                    @if !hat {
                        p class="hint" { "CoSTOS runs without the HAT here (shadow mode or simulator), so no probe is seen on a bus. Probes can still be entered by their ROM ID." }
                    }
                    @if rows.is_empty() {
                        p { "No probes yet." }
                    } @else {
                        div class="twrap" {
                            table class="probes" {
                                thead { tr { th { "Slot and probe" } th { "Now" } th { "Gain" } th { "Offset, K" } th { "Forget" } } }
                                tbody {
                                    @for r in rows {
                                        tr class=[(!r.known).then_some("new")] {
                                            td { (select(r)) br; code { (r.rom) } }
                                            td { (probe_value(r.live.as_ref())) br; (verdict_chip(r.live.as_ref())) }
                                            td { input name=(format!("gain_{}", r.rom)) value=(r.gain) inputmode="decimal" size="6" aria-label=(format!("gain of {}", r.rom)); }
                                            td { input name=(format!("offset_{}", r.rom)) value=(r.offset) inputmode="decimal" size="5" aria-label=(format!("offset of {}", r.rom)); }
                                            td {
                                                @if r.known && !r.live.as_ref().is_some_and(|l| l.present) {
                                                    input type="checkbox" name=(format!("forget_{}", r.rom)) aria-label=(format!("forget {}", r.rom));
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    @if hat && !rows.is_empty() {
                        p { a href="/settings/sensors/calibrate" { "Calibrate the probes" } " in ice water and hot water: CoSTOS works out gain and offset." }
                    }
                    p class="hint" {
                        "A reading is multiplied by the gain (1 = none, 0.9 to 1.1), then the offset is added (positive = the probe reads low, at most ±20 K). "
                        "Both stay with the probe, not the slot: a new probe in an old slot starts at 1 and 0. "
                        "They apply from the next second; a changed slot is read when CoSTOS starts, so applying it restarts CoSTOS by itself. "
                        "Without a probe in S2 (store bottom) the pump stays off."
                    }
                    details class="guide" {
                        summary { "Add a probe by its ROM ID" }
                        label { "ROM ID" input name="new_rom" placeholder="28-0123456789ab" autocomplete="off"; }
                        label { "Slot"
                            select name="new_slot" {
                                option value="" { "– not used" }
                                @for (n, what) in SLOT_NAMES { option value=(n) { "S" (n) " " (what) } }
                            }
                        }
                        p class="hint" { code { "costos-bringup onewire" } " lists the ROM IDs on the buses." }
                    }
                    button type="submit" { "Save as draft and review" }
                }
                section class="card form" {
                    h2 { "S1 collector (Pt1000)" }
                    label { "Offset, K (positive = it reads low; the reference installation's sits in the insulation and reads about 8 K low)"
                        input name="s1_offset" value=(s1_offset) inputmode="decimal" size="5"; }
                    p class="hint" { "Saved with the probes above, as one draft." }
                }
            }
            section class="card form" {
                h2 { "The check: genuine or clone?" }
                p {
                    "Most DS18B20 probes sold online carry clones of very different quality: offsets of several kelvin, noise, "
                    "a stuck power-on value. Chris Petrich surveyed them and documented how to tell the families apart: "
                    a href="https://github.com/cpetrich/counterfeit_DS18B20" rel="noopener" { "counterfeit_DS18B20" } "."
                }
                p class="hint" {
                    "CoSTOS applies the part that needs only harmless reads (the ROM ID and the scratchpad). "
                    span class="chip ok" { "likely genuine" } " everything checked matches the genuine part; "
                    span class="chip warn" { "suspect" } " it passes, but in a way a known clone imitates, or couldn't be checked; "
                    span class="chip bad" { "clone" } " a test fails (hover for the family and why). "
                    "Harmless reads can't prove a probe genuine; buying from an authorised distributor does. "
                    "A clone can still serve once it is calibrated."
                }
            }
        },
    )
}

/// One probe on the calibration page.
#[derive(Clone, Debug)]
pub struct CalRow {
    /// ROM ID.
    pub rom: String,
    /// Its slot in the settings.
    pub slot: Option<u8>,
    /// Its last minute, raw.
    pub now: Option<crate::calibrate::Average>,
    /// The points taken.
    pub points: crate::calibrate::Points,
    /// Ticked as being in the bath (all at first, then as sent).
    pub ticked: bool,
}

/// Keeps the values on the calibration page current: every 2 s the page
/// is fetched again and only the cells marked `data-live` are replaced, so
/// ticks and typed numbers stay. Without JavaScript: reload the page.
const CAL_JS: &str = "(function(){function t(){fetch(location.pathname,{credentials:'same-origin'}).then(function(r){return r.ok?r.text():null;}).then(function(h){if(!h)return;var d=new DOMParser().parseFromString(h,'text/html');document.querySelectorAll('[data-live]').forEach(function(e){var n=d.querySelector('[data-live=\"'+e.getAttribute('data-live')+'\"]');if(n)e.innerHTML=n.innerHTML;});}).catch(function(){});}setInterval(t,2000);})();";

/// The guided calibration of the 1-Wire probes ([`crate::calibrate`]):
/// all probes in one bath, the reference temperature typed in, a point
/// taken; then the other bath; then the result as a draft. `reference` is
/// what was typed when a point was refused. `drives`: CoSTOS drives the
/// pump, so a probe out of its sleeve would mislead the control.
#[must_use]
pub fn calibrate(
    who: Who<'_>,
    rows: &[CalRow],
    reference: &str,
    drives: bool,
    msg: Option<(bool, &str)>,
) -> Html {
    let point = |p: crate::calibrate::Point| format!("{:.2} in {:.1} °C", p.read, p.reference);
    let any = rows
        .iter()
        .any(|r| r.points.low.is_some() || r.points.high.is_some());
    frame(
        "settings · calibrate",
        Page::Settings,
        Some(who),
        &html! {
            p class="crumbs" { a href="/settings" { "Settings" } " › " a href="/settings/sensors" { "Sensors" } " › Calibrate" }
            (message(msg))
            @if drives {
                p class="msg err" role="alert" {
                    "CoSTOS drives the pump. With a probe out of its sleeve the control sees wrong temperatures: set "
                    a href="/settings/manual" { "Manual mode" }
                    " to “off” first, on a day without sun."
                }
            }
            section class="card form" {
                h2 { "How it works" }
                ol {
                    li { strong { "Ice water: " } "crushed ice and a little water in a thermos flask, stirred: 0.0 °C. All probes in together, for 5 minutes." }
                    li { "Tick them below, enter the temperature, " strong { "take the low point" } "." }
                    li { strong { "Hot water: " } "the hotter the better, but all in one pot, stirred, with a good reference thermometer beside them. Boiling water works without one: 100.0 °C at sea level, 98.3 °C at 500 m, 96.7 °C at 1 000 m (± 0.3 K with the weather). PVC cables are good to about 100 °C, silicone to more: only the metal tip goes in." }
                    li { "Enter that temperature, " strong { "take the high point" } ", then save the result." }
                }
                p class="hint" { "Only one bath? Then CoSTOS corrects the offset alone. S4 and S5 matter most: the heat quantity depends on their difference." }
            }
            form method="post" action="/settings/sensors/calibrate" {
                (csrf_field(who))
                section class="card form wide" {
                    h2 { "The probes, uncorrected" }
                    @if rows.is_empty() {
                        p { "No probe is seen on a bus." }
                    } @else {
                        div class="twrap" {
                            table class="probes" {
                                thead { tr { th { "In it" } th { "Probe" } th { "Last minute" } th { "Points and result" } } }
                                tbody {
                                    @for r in rows {
                                        tr {
                                            td { input type="checkbox" name="rom" value=(r.rom) checked[r.ticked] aria-label=(format!("{} is in the bath", r.rom)); }
                                            td { @if let Some(s) = r.slot { strong { "S" (s) } br; } code { (r.rom) } }
                                            td data-live=(r.rom) {
                                                @if let Some(a) = r.now {
                                                    (format!("{:.2} °C", a.mean)) br;
                                                    @if a.steady() { span class="chip ok" { "steady" } }
                                                    @else if a.count < crate::calibrate::MIN_READINGS { span class="chip off" { (a.count) " s" } }
                                                    @else { span class="chip warn" { "± " (format!("{:.2}", a.spread / 2.0)) " K" } }
                                                } @else { "–" }
                                            }
                                            td {
                                                @if r.points.low.is_none() && r.points.high.is_none() { "–" }
                                                @if let Some(p) = r.points.low { "low: " (point(p)) br; }
                                                @if let Some(p) = r.points.high { "high: " (point(p)) br; }
                                                @match r.points.correction() {
                                                    None => {}
                                                    Some(Ok(c)) => { strong { "× " (crate::doc::gain_text(c.gain)) ", " (format!("{:+.2} K", c.offset_k)) } }
                                                    Some(Err(e)) => { span class="chip bad" { (e) } }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        label { "Temperature of the bath, °C"
                            input name="reference" value=(reference) inputmode="decimal" size="6" autocomplete="off" placeholder="0.0"; }
                        p {
                            button type="submit" name="do" value="low" { "Take the low point" } " "
                            button type="submit" name="do" value="high" { "Take the high point" }
                        }
                    }
                    p class="hint" { "A point is the mean of the last minute, taken only when every ticked probe is steady. The points are kept until CoSTOS restarts." }
                }
                @if any {
                    section class="card form" {
                        h2 { "Use the result" }
                        p { "Gain and offset of every probe with a point go into the draft; what they had before is replaced." }
                        p {
                            button type="submit" name="do" value="save" { "Save as draft and review" } " "
                            button type="submit" name="do" value="clear" { "Start over" }
                        }
                    }
                }
            }
            script { (maud::Html::from_already_escaped_const(CAL_JS)) }
        },
    )
}

/// The text of `name` in a form (`None`: not in it, a switch that is off).
fn form_text<'a>(form: &'a [(String, String)], name: &str) -> Option<&'a str> {
    form.iter()
        .find(|(n, _)| n == name)
        .map(|(_, v)| v.as_str())
}

/// One field of the system page: its input in the page's unit, its help,
/// and the reference installation's value when the current one differs.
fn system_field(
    f: &crate::system::Field,
    name: &str,
    form: &[(String, String)],
    reference: &[(String, String)],
) -> Html {
    use crate::system::Kind;
    let text = form_text(form, name).unwrap_or_default();
    let refer = form_text(reference, name).unwrap_or_default();
    let unit = match f.kind {
        Kind::Num { unit, .. } | Kind::OptNum { unit, .. } | Kind::List { unit } => unit,
        _ => "",
    };
    let changed = text.trim() != refer;
    html! {
        @match f.kind {
            Kind::Bool => {
                label class="check" {
                    input type="checkbox" name=(name) checked[!text.is_empty()];
                    " " (f.label)
                }
            }
            _ => {
                label {
                    (f.label) @if !unit.is_empty() { ", " (unit) }
                    @match f.kind {
                        Kind::Num { min, max, step, .. } => {
                            input name=(name) type="number" inputmode="decimal" required
                                min=(min) max=(max) step=(step) value=(text);
                        }
                        Kind::OptNum { min, max, .. } => {
                            input name=(name) type="number" inputmode="decimal"
                                min=(min) max=(max) step="any" value=(text) placeholder="none";
                        }
                        Kind::Time => {
                            input name=(name) type="time" required value=(text);
                            // The UTC time in the reader's zone, today
                            // (time.js converts it like every time).
                            @if let Some(ms) = crate::timefmt::today_at_utc(text) {
                                span class="hint" { " today " (crate::timefmt::time(ms, crate::timefmt::Fmt::Hm)) " where you are" }
                            }
                        }
                        _ => {
                            input name=(name) required value=(text) autocomplete="off";
                        }
                    }
                }
            }
        }
        @if !f.help.is_empty() || changed {
            p class="hint" {
                (f.help)
                @if changed {
                    " " span class="chip" title="the reference installation's value" {
                        "reference: "
                        @match f.kind {
                            Kind::Bool => { @if refer.is_empty() { "off" } @else { "on" } }
                            _ => { @if refer.is_empty() { "none" } @else { (refer) } @if !unit.is_empty() { " " (unit) } }
                        }
                    }
                }
            }
        }
    }
}

/// Settings → System (W5): every control setting, by section, from the
/// table in [`crate::system`]. `form`: what the fields show (the editing
/// document, or what was typed when saving failed); `reference`: the
/// reference installation as a form, shown beside a field that differs.
#[must_use]
pub fn system(
    who: Who<'_>,
    form: &[(String, String)],
    reference: &[(String, String)],
    msg: Option<(bool, &str)>,
) -> Html {
    use crate::system::{Kind, SECTIONS, variant_name};
    let body = |sec: &crate::system::Section| {
        html! {
            p class="hint" { (sec.intro) }
            @for f in sec.fields {
                @if let Kind::Variant(vars) = f.kind {
                    @let kname = format!("{}.kind", f.path);
                    @let chosen = form_text(form, &kname).unwrap_or_default();
                    @let refer = form_text(reference, &kname).unwrap_or_default();
                    fieldset class="variants" {
                        legend { (f.label) }
                        @for v in vars {
                            div class="variant" {
                                label class="check" {
                                    input type="radio" name=(kname) value=(v.kind) checked[v.kind == chosen];
                                    " " (v.label)
                                    @if v.kind == refer && chosen != refer { " " span class="chip" { "reference" } }
                                }
                                @if !v.fields.is_empty() {
                                    div class="sub" {
                                        @for sub in v.fields {
                                            (system_field(sub, &variant_name(f, v.kind, sub), form, reference))
                                        }
                                    }
                                }
                            }
                        }
                        p class="hint" { (f.help) }
                    }
                } @else {
                    (system_field(f, f.path, form, reference))
                }
            }
        }
    };
    frame(
        "settings · system",
        Page::Settings,
        Some(who),
        &html! {
            p class="crumbs" { a href="/settings" { "Settings" } " › System" }
            (message(msg))
            form method="post" action="/settings/system" {
                (csrf_field(who))
                @for sec in SECTIONS {
                    @if sec.advanced {
                        details class="card form" {
                            summary { h2 { (sec.title) } }
                            (body(sec))
                        }
                    } @else {
                        section class="card form" {
                            h2 { (sec.title) }
                            (body(sec))
                        }
                    }
                }
                section class="card form" {
                    p class="hint" {
                        "Saving makes a draft; nothing changes before you apply it on the review page. "
                        "These settings take effect within a second of applying, without a restart. "
                        "A chip shows the reference installation's value where yours differs."
                    }
                    button type="submit" { "Save as draft and review" }
                }
            }
        },
    )
}

/// The alarms page (W3): what is active, what acknowledging clears, and
/// the button when something is latched. `snap` is `None` before the
/// first control second.
#[must_use]
pub fn alarms(who: Who<'_>, snap: Option<&Snapshot>, msg: Option<(bool, &str)>) -> Html {
    frame(
        "settings · alarms",
        Page::Settings,
        Some(who),
        &html! {
            p class="crumbs" { a href="/settings" { "Settings" } " › Alarms" }
            (message(msg))
            section class="card form" {
                h2 { "Alarms" }
                @match snap {
                    None => p { "CoSTOS is starting; no control second yet." },
                    Some(s) => {
                        @if s.alarms.is_empty() && !s.inhibit {
                            p { "No alarm is active." }
                        } @else {
                            ul class="sections" {
                                @for a in &s.alarms { li { (a) } }
                                @if s.inhibit { li { strong { "The pump is inhibited" } " by the plausibility checks." } }
                            }
                        }
                        @if s.latched {
                            p class="note" {
                                "Acknowledging clears the latched alarms (no circulation, ΔT too high, night circulation) "
                                "and releases the pump inhibit. Do it after the cause is found and fixed "
                                "(air in the loop, a closed valve, a sensor off its pipe): if it is still there, "
                                "the checks latch again." }
                            form method="post" action="/settings/alarms" {
                                (csrf_field(who))
                                button type="submit" { "Acknowledge" }
                            }
                        } @else if !s.alarms.is_empty() {
                            p class="hint" { "Nothing here is latched: sensor faults clear by themselves once the sensor reads plausibly again." }
                        }
                    }
                }
            }
        },
    )
}

/// The clock page (W3): the device's time beside this browser's, and the
/// confirmation that a clock set by hand is right, which releases the
/// held metric samples.
#[must_use]
pub fn clock(who: Who<'_>, snap: Option<&Snapshot>, msg: Option<(bool, &str)>) -> Html {
    frame(
        "settings · clock",
        Page::Settings,
        Some(who),
        &html! {
            p class="crumbs" { a href="/settings" { "Settings" } " › Clock" }
            (message(msg))
            section class="card form" {
                h2 { "Clock" }
                // Both clocks in the same zone (time.js), so they can be
                // compared directly; the difference is what matters.
                p {
                    "CoSTOS's clock: " strong {
                        @match snap { Some(s) => (crate::timefmt::time(s.t_ms, crate::timefmt::Fmt::Hms)), None => "–" }
                    }
                    br;
                    "This browser's: " strong id="browser-time" { "–" }
                    br;
                    span class="hint" { "Both in " span data-tz-name { (crate::timefmt::zone_name()) } "; CoSTOS itself works in UTC." }
                }
                script { (maud::Html::from_already_escaped_const("(function(){var e=document.getElementById('browser-time');function t(){var c=window.CoSTOS;e.textContent=c&&c.timeText?c.timeText(Date.now(),'hms'):new Date().toISOString().slice(11,19)+' UTC';}document.addEventListener('DOMContentLoaded',function(){t();setInterval(t,1000);});})();")) }
                @if snap.is_some_and(|s| s.clock_waiting) {
                    p class="note" {
                        "The device's clock isn't synchronized, so the metric samples are held (stamped from the boot) "
                        "rather than sent with a wrong time. Normally NTP fixes this within a minute after a boot; check the "
                        "NTP daemon (chronyc tracking). Without one: set the clock by hand on the device "
                        "(date -s \"YYYY-MM-DD HH:MM:SS\"), then confirm here. The held samples then move to real time and go out."
                    }
                    form method="post" action="/settings/clock" {
                        (csrf_field(who))
                        button type="submit" { "The clock is correct now" }
                    }
                } @else {
                    p class="hint" { "Nothing waits for the clock: it is synchronized (or no metrics are held)." }
                }
            }
        },
    )
}

/// One revision in the list.
#[derive(Clone, Debug)]
pub struct RevisionRow {
    /// Its number.
    pub n: u64,
    /// When, Unix seconds (0: unknown, a damaged revision).
    pub when: u64,
    /// Who.
    pub author: String,
    /// The note.
    pub note: String,
    /// The one in use.
    pub active: bool,
    /// Why it couldn't be read, if it couldn't.
    pub error: Option<String>,
}

/// The revisions page (W3): every revision kept, newest first, each with
/// a link to what it changed and a "restore" that makes it the draft.
#[must_use]
pub fn revisions(
    who: Who<'_>,
    rows: &[RevisionRow],
    draft: bool,
    msg: Option<(bool, &str)>,
) -> Html {
    frame(
        "settings · revisions",
        Page::Settings,
        Some(who),
        &html! {
            p class="crumbs" { a href="/settings" { "Settings" } " › Revisions" }
            (message(msg))
            section class="card form wide" {
                h2 { "Revisions" }
                p class="hint" {
                    "Every applied change is kept as a numbered revision (the newest 50). Restoring one makes its settings "
                    "the draft; the review then shows what that changes before it applies, as a new revision. Times in UTC."
                    @if draft { " " strong { "A draft waits: restoring replaces it." } }
                }
                div class="twrap" {
                    table class="probes" {
                        thead { tr { th { "#" } th { "When (UTC)" } th { "Who" } th { "Note" } th {} } }
                        tbody {
                            @for r in rows {
                                tr {
                                    td { a href=(format!("/settings/revisions/{}", r.n)) { (r.n) } }
                                    @if let Some(e) = &r.error {
                                        td colspan="3" { span class="chip bad" { "unreadable" } " " (e) }
                                        td {}
                                    } @else {
                                        td { @if r.when > 0 { (crate::timefmt::time(crate::timefmt::ms(r.when), crate::timefmt::Fmt::Dt)) } }
                                        td { (r.author) }
                                        td class="wrap" { (r.note) }
                                        td {
                                            @if r.active {
                                                span class="chip ok" { "in use" }
                                            } @else {
                                                form method="post" action="/settings/restore" {
                                                    (csrf_field(who))
                                                    input type="hidden" name="n" value=(r.n);
                                                    button type="submit" class="link" { "restore" }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        },
    )
}

/// One revision: who, when, why, and what it changed against the one
/// before it.
#[must_use]
pub fn revision(who: Who<'_>, r: &RevisionRow, changes: &[(String, String, String)]) -> Html {
    frame(
        "settings · revision",
        Page::Settings,
        Some(who),
        &html! {
            p class="crumbs" { a href="/settings" { "Settings" } " › " a href="/settings/revisions" { "Revisions" } " › " (r.n) }
            section class="card form" {
                h2 { "Revision " (r.n) @if r.active { " " span class="chip ok" { "in use" } } }
                p class="hint" { (crate::timefmt::time(crate::timefmt::ms(r.when), crate::timefmt::Fmt::Dt)) ", by " (r.author) ": " (r.note) }
                @if changes.is_empty() {
                    p { "No changes against the revision before it (or that one is no longer kept)." }
                } @else {
                    table class="changes" {
                        thead { tr { th { "Setting" } th { "Before" } th { "After" } } }
                        tbody { @for (f, a, b) in changes { tr { td { code { (f) } } td { (a) } td { (b) } } } }
                    }
                }
                @if !r.active {
                    form method="post" action="/settings/restore" {
                        (csrf_field(who))
                        input type="hidden" name="n" value=(r.n);
                        button type="submit" { "Restore (as a draft, to review)" }
                    }
                }
            }
        },
    )
}

/// One changed field on the review page.
#[derive(Clone, Debug)]
pub struct ReviewRow {
    /// The field's path (`installation.pwm_hz`).
    pub field: String,
    /// Before.
    pub from: String,
    /// After.
    pub to: String,
    /// Only applies at a restart.
    pub restart: bool,
}

/// What the review page shows.
#[derive(Clone, Debug)]
pub struct Review {
    /// A suggested note (restoring a revision), empty otherwise.
    pub note: String,
    /// The draft's author and when it was saved (text).
    pub by: String,
    /// The revision it was made from, and the newest one now.
    pub based_on: u64,
    /// The newest revision.
    pub newest: u64,
    /// The changes.
    pub rows: Vec<ReviewRow>,
}

/// The review page: the draft's changes against the settings in use,
/// a note, apply or discard. `None`: there is no draft.
#[must_use]
pub fn review(who: Who<'_>, r: Option<&Review>, msg: Option<(bool, &str)>) -> Html {
    frame(
        "settings · review",
        Page::Settings,
        Some(who),
        &html! {
            p class="crumbs" { a href="/settings" { "Settings" } " › Review" }
            (message(msg))
            @if let Some(r) = r {
                section class="card form" {
                    h2 { "Review the draft" }
                    p class="hint" { "Draft by " (r.by) ", made from revision " (r.based_on) "." }
                    @if r.based_on != r.newest {
                        p class="msg err" role="alert" {
                            "Revision " (r.newest) " was applied since this draft was made. "
                            "Applying it would overwrite that change, so it is refused: discard the draft and edit again."
                        }
                    }
                    @if r.rows.is_empty() {
                        p { "The draft changes nothing." }
                    } @else {
                        table class="changes" {
                            thead { tr { th { "Setting" } th { "Now" } th { "After" } } }
                            tbody {
                                @for row in &r.rows {
                                    tr {
                                        td {
                                            code { (row.field) }
                                            @if row.restart { " " span class="chip" title="read at the start" { "restart" } }
                                            @if let Some(l) = crate::system::label_of(&row.field) { br; span class="hint" { (l) } }
                                        }
                                        td { (row.from) }
                                        td { (row.to) }
                                    }
                                }
                            }
                        }
                    }
                    @if r.rows.iter().any(|x| x.restart) {
                        p class="note" {
                            "Changes marked " span class="chip" { "restart" } " are read when CoSTOS starts. "
                            "Applying saves everything and restarts CoSTOS by itself: about half a minute, the pump is off meanwhile. "
                            "The other changes apply from the next control second."
                        }
                    } @else if !r.rows.is_empty() {
                        p class="hint" { "Applies from the next control second, without a restart." }
                    }
                    form method="post" action="/settings/apply" {
                        (csrf_field(who))
                        label { "Note: what it changes and why (kept with the revision)"
                            input name="note" maxlength="200" autocomplete="off" value=(r.note); }
                        button type="submit" disabled[r.based_on != r.newest] { "Apply" }
                    }
                    form method="post" action="/settings/discard" {
                        (csrf_field(who))
                        button type="submit" class="link danger" { "Discard the draft" }
                    }
                }
            } @else {
                section class="card form" {
                    h2 { "Review" }
                    p { "There is no draft. Changes made on a settings page are saved as a draft and reviewed here before they apply." }
                }
            }
        },
    )
}

/// The users page (under Settings): the list (remove), a new user, the
/// own password.
#[must_use]
pub fn users(who: Who<'_>, names: &[String], msg: Option<(bool, &str)>) -> Html {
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

/// Settings → API tokens (ARCHITECTURE 7.5): one per integration, made
/// here, shown once, revocable. `new`: a token just made (name, token),
/// shown this one time.
#[must_use]
pub fn tokens(
    who: Who<'_>,
    list: &[crate::tokens::Listed],
    new: Option<(&str, &str)>,
    msg: Option<(bool, &str)>,
) -> Html {
    let when = |t: u64| crate::timefmt::time(crate::timefmt::ms(t), crate::timefmt::Fmt::Dt);
    frame(
        "settings · API tokens",
        Page::Settings,
        Some(who),
        &html! {
            p class="crumbs" { a href="/settings" { "Settings" } " › API tokens" }
            (message(msg))
            @if let Some((name, token)) = new {
                section class="card form" {
                    h2 { "New token: " (name) }
                    p class="note" { strong { "Copy it now: " } "it is shown only this once (CoSTOS keeps only a hash of it)." }
                    input class="token" readonly value=(token) onfocus="this.select()";
                }
            }
            section class="card form" {
                h2 { "API tokens" }
                p class="hint" {
                    "For integrations that do more than look: a token may read the settings in use "
                    "(" code { "GET /api/settings" } ") and acknowledge the latched alarms ("
                    code { "POST /api/alarms/acknowledge" } "), sent as " code { "Authorization: Bearer costos_…" } ". "
                    "Looking needs none: " code { "/api/status" } ", " code { "/api/history" } " and "
                    code { "/api/events" } " are open like the pages. Changing settings stays with this web interface."
                }
                @if list.is_empty() {
                    p { "No tokens yet." }
                } @else {
                    div class="twrap" {
                        table class="changes" {
                            thead { tr { th { "Name" } th { "Made (UTC)" } th { "Last used (UTC)" } th {} } }
                            tbody {
                                @for t in list {
                                    tr {
                                        td { (t.name) br; span class="hint" { "by " (t.by) } }
                                        td { (when(t.created)) }
                                        td { @match t.last_used { Some(u) => { (when(u)) } None => { span class="hint" { "not since the start" } } } }
                                        td {
                                            form method="post" action="/settings/tokens/revoke" {
                                                (csrf_field(who))
                                                input type="hidden" name="id" value=(t.id);
                                                button type="submit" class="link danger" { "revoke" }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            section class="card form" {
                h2 { "New token" }
                form method="post" action="/settings/tokens" {
                    (csrf_field(who))
                    label { "What it is for" input name="name" placeholder="Home Assistant" autocomplete="off" required maxlength="60"; }
                    button type="submit" { "Make a token" }
                }
            }
        },
    )
}

/// Settings → Backup: download a backup file, restore one
/// ([`crate::backup`]). `restored`: what a restore did, line by line.
#[must_use]
pub fn backup(who: Who<'_>, restored: &[(bool, String)], msg: Option<(bool, &str)>) -> Html {
    let check = |name: &str, text: &str| {
        html! { label class="check" { input type="checkbox" name=(name) checked; " " (text) } }
    };
    frame(
        "settings · backup",
        Page::Settings,
        Some(who),
        &html! {
            p class="crumbs" { a href="/settings" { "Settings" } " › Backup" }
            (message(msg))
            @if !restored.is_empty() {
                section class="card form" {
                    h2 { "Restored" }
                    ul class="sections" {
                        @for (ok, line) in restored {
                            li { @if *ok { "✓ " } @else { strong { "✗ " } } (line) }
                        }
                    }
                }
            }
            section class="card form" {
                h2 { "Download a backup" }
                p class="hint" {
                    "One file with the settings in use, the users and API tokens (as hashes, never "
                    "passwords) and the counters (heat, pump hours, starts). Keep one on another machine for "
                    "a dead SD card. To move to a new card or device, copying the Docker volume is easier "
                    "and takes everything (bring-up.md). Not in this file: earlier revisions, the "
                    "history, the events."
                }
                form method="get" action="/settings/backup/download" {
                    label class="check" {
                        input type="checkbox" name="secrets";
                        " Include the metrics token and the mail password (in clear: keep such a file like a password)"
                    }
                    button type="submit" { "Download" }
                }
            }
            section class="card form" {
                h2 { "Restore" }
                p class="hint" {
                    "The settings go into the draft: review and apply them as usual. The rest takes "
                    "effect at once: restoring the users logs everyone out (log in again with the old "
                    "passwords); the counters are taken by CoSTOS within a second."
                }
                form method="post" action="/settings/backup/restore" enctype="multipart/form-data" {
                    (csrf_field(who))
                    label { "Backup file" input type="file" name="file" accept=".json,application/json" required; }
                    (check("settings", "Settings (into the draft)"))
                    (check("users", "Users (replaces them)"))
                    (check("tokens", "API tokens (replaces them)"))
                    (check("secrets", "Metrics token and mail password, if the file has them"))
                    (check("counters", "Counters"))
                    button type="submit" { "Restore" }
                }
            }
        },
    )
}

/// The events page (overview slice 2): the log newest first, a filter
/// per kind, a link to older ones. Times are `<time>` elements
/// (`timefmt`), shown in the zone the display settings ask for.
#[must_use]
pub fn events(
    list: &[crate::events::Event],
    kind: Option<crate::events::Kind>,
    more: bool,
    who: Option<Who<'_>>,
) -> Html {
    use crate::events::{Kind, Level};
    let filter = |k: Option<Kind>, text: &str| {
        let href = k.map_or_else(
            || "/events".to_owned(),
            |k| format!("/events?kind={}", k.name()),
        );
        html! {
            @if k == kind { a class="chip on" href=(href) aria-current="true" { (text) } }
            @else { a class="chip" href=(href) { (text) } }
        }
    };
    html! {
        (DOCTYPE)
        html lang="en" {
            head {
                meta charset="utf-8";
                meta name="viewport" content="width=device-width, initial-scale=1";
                title { "CoSTOS – events" }
                (head_common())
            }
            body {
                header {
                    span class="brand" { "CoSTOS" }
                    span class="mode" { "events" }
                    (nav(Page::Events, who))
                }
                main class="events" {
                    section class="card" {
                        nav class="filters" aria-label="Kinds" {
                            (filter(None, "all"))
                            @for k in Kind::ALL { (filter(Some(k), k.name())) }
                        }
                        @if list.is_empty() {
                            p class="hint" { "No events yet." }
                        } @else {
                            div class="twrap" {
                                table class="events" {
                                    thead { tr { th { "Time" } th { "Kind" } th { "What" } } }
                                    tbody {
                                        @for e in list {
                                            @let level = match e.level { Level::Info => "info", Level::Warning => "warning", Level::Alarm => "alarm" };
                                            tr class=(level) {
                                                td class="when" {
                                                    (crate::timefmt::time(e.t_ms, crate::timefmt::Fmt::Dts))
                                                }
                                                td { span class=(format!("chip {level}")) { (e.kind.name()) } }
                                                td { (e.text) }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        @if more {
                            @if let Some(last) = list.last() {
                                @let href = match kind {
                                    Some(k) => format!("/events?kind={}&before={}", k.name(), last.seq),
                                    None => format!("/events?before={}", last.seq),
                                };
                                p { a href=(href) { "Older events" } }
                            }
                        }
                        p class="hint" {
                            "The newest 5000 are kept, also across restarts. As JSON: "
                            a href="/api/events" { "/api/events" } "."
                        }
                    }
                }
            }
        }
    }
}

/// The history page: the frame for `history.js`, which draws the charts
/// from `/api/history`. `capacity_s` is the history length kept
/// (`installation.history_days`), 0 = off. `long`: VictoriaMetrics is set
/// up, so the ranges beyond it (up to a year) come from there
/// (`/api/history/long`, [`crate::vmhistory`]).
#[must_use]
pub fn history(capacity_s: usize, long: bool, who: Option<Who<'_>>) -> Html {
    html! {
        (DOCTYPE)
        html lang="en" {
            head {
                meta charset="utf-8";
                meta name="viewport" content="width=device-width, initial-scale=1";
                title { "CoSTOS – history" }
                (head_common())
                script src="/assets/history.js" defer {}
            }
            body {
                header {
                    span class="brand" { "CoSTOS" }
                    span class="mode" {
                        @if long { "history, from memory and VictoriaMetrics" }
                        @else { "history, from memory" }
                    }
                    (nav(Page::History, who))
                }
                main id="history" data-capacity=(capacity_s) data-long=(if long { "1" } else { "0" }) {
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
pub fn overview(snap: Option<&Snapshot>, who: Option<Who<'_>>) -> Html {
    html! {
        (DOCTYPE)
        html lang="en" {
            head {
                meta charset="utf-8";
                meta name="viewport" content="width=device-width, initial-scale=1";
                title { "CoSTOS" }
                (head_common())
                script src="/assets/htmx.min.js" defer {}
                script src="/assets/sse.js" defer {}
                noscript { meta http-equiv="refresh" content="5"; }
                // On a phone the diagram scrolls sideways (style.css). The
                // live update replaces it every second, which would jump
                // back to the left each time: keep the position across the
                // swap, and start at the right-hand end (store and solar
                // loop, the part that matters most).
                script {
                    (maud::Html::from_already_escaped_const(SCROLL_JS))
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
                main id="live" hx-ext="sse" sse-connect="/live" sse-swap="live" {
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
        assert!(page.contains(r#"sse-connect="/live""#));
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

    /// The dark values are written twice in style.css (an explicit
    /// "dark", and "auto" on a dark device); they must stay identical, or
    /// the two ways to dark would differ.
    #[test]
    fn both_dark_blocks_match() {
        let css = include_str!("../assets/style.css");
        // The declarations inside the block that starts after `marker`.
        let block = |marker: &str| -> Vec<String> {
            let start = css.find(marker).unwrap() + marker.len();
            let end = start + css[start..].find('}').unwrap();
            css[start..end]
                .split(';')
                .map(str::trim)
                .filter(|d| d.starts_with("--"))
                .map(str::to_owned)
                .collect()
        };
        let explicit = block(":root[data-theme=\"dark\"] {");
        let auto = block(":root:not([data-theme=\"light\"]) {");
        assert!(explicit.len() >= 20, "{explicit:?}");
        assert_eq!(explicit, auto);
    }

    /// Every page applies the chosen theme before the first paint and
    /// has the switch, logged in or not.
    #[test]
    fn every_page_has_the_theme_switch() {
        let who = Who {
            user: "alex",
            csrf: "c",
        };
        let pages = [
            overview(Some(&Snapshot::example()), None).into_string(),
            history(60, false, None).into_string(),
            login(None, "/").into_string(),
            settings(who, &DocStatus::default(), None).into_string(),
            sensors(who, &[], "0", false, None).into_string(),
        ];
        for p in &pages {
            let head = &p[..p.find("</head>").unwrap()];
            assert!(head.contains("costos-theme"), "applied in <head>");
            // The inline script comes before the stylesheet: nothing is
            // painted with the wrong colours first.
            assert!(head.find("costos-theme").unwrap() < head.find("style.css").unwrap());
            assert!(p.contains(r#"data-theme-set="dark""#) && p.contains("/assets/theme.js"));
        }
    }
}
