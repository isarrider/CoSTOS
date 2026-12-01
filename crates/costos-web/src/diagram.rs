//! The system diagram: an SVG rendered by the server (ARCHITECTURE 7.4).
//!
//! **Layout** (first version: the reference installation, fixed):
//!
//! ```text
//!                                  ┌── flow ── collector ●S1
//!  S3 (1270 mm) → ┌────────┐      │          ╱▔▔▔▔▔▔▔╱
//!  S2 (560 mm)  → │ ~coil~ │◄(S4)─┘         ╱_______╱
//!                 │ ~coil~ │                    ▲
//!                 │        │──(S5)───(pump)►────┘ return
//!                 └────────┘
//! ```
//!
//! The store stands on the left, the collector on the right, so the pump
//! on the return points the way the fluid goes: from the store towards
//! the collector.
//!
//! The store is drawn to scale (1845 mm high, Ø 790 mm, solar coil
//! 300–810 mm, sensors at their sleeves, installation.md); later the
//! shape comes from the settings (Settings → System). Its fill is a
//! vertical gradient from S2's colour up to S3's, so stratification is
//! visible at a glance. Temperatures are coloured on a cool-warm scale,
//! blue (10 °C) through grey (50 °C) to red (90 °C); a faulty sensor is
//! grey with a dashed badge and the fault named.
//!
//! **While the pump runs** the pipes carry moving dashes in the direction
//! of flow. The diagram is replaced every second by the live stream; one
//! dash period is exactly one second of animation, so the restart at each
//! replacement lands where the dashes already were and nothing jumps.
//!
//! Colours and fonts come from the page's stylesheet (classes), so the
//! diagram follows light and dark mode.

use maud::{Markup, html};

use crate::snapshot::{Sensor, Snapshot};

/// Store geometry of the reference installation, mm (installation.md).
const STORE_MM: f64 = 1845.0;
const S2_MM: f64 = 560.0;
const S3_MM: f64 = 1270.0;
const COIL_TOP_MM: f64 = 810.0;
const COIL_BOTTOM_MM: f64 = 300.0;

/// Store drawing: x, width, top and bottom in SVG units.
const ST_X: f64 = 150.0;
const ST_W: f64 = 130.0;
const ST_TOP: f64 = 50.0;
const ST_BOTTOM: f64 = 350.0;

/// SVG y of a height in the store, mm above the floor.
fn y_of(mm: f64) -> f64 {
    ST_BOTTOM - mm * (ST_BOTTOM - ST_TOP) / STORE_MM
}

/// The temperature scale: a cool-warm diverging scale (Moreland), blue
/// through a neutral grey to red, so it never passes through green (a
/// store at 45 °C should look lukewarm, not "OK-green").
const SCALE: [(f64, [f64; 3]); 5] = [
    (10.0, [59.0, 76.0, 192.0]),
    (30.0, [141.0, 176.0, 254.0]),
    (50.0, [221.0, 220.0, 220.0]),
    (70.0, [244.0, 154.0, 123.0]),
    (90.0, [180.0, 4.0, 38.0]),
];

/// Colour of a temperature on the cool-warm scale (clamped to 10–90 °C); a missing
/// value is the fault colour.
#[must_use]
pub fn colour(celsius: Option<f32>) -> String {
    let Some(c) = celsius else {
        return "var(--fault)".into();
    };
    let t = f64::from(c).clamp(10.0, 90.0);
    let mut rgb = [180.0, 4.0, 38.0];
    for w in SCALE.windows(2) {
        if let [(t0, c0), (t1, c1)] = w {
            if t <= *t1 {
                let f = (t - t0) / (t1 - t0);
                for (k, out) in rgb.iter_mut().enumerate() {
                    let a = c0.get(k).copied().unwrap_or(0.0);
                    let b = c1.get(k).copied().unwrap_or(0.0);
                    *out = a + (b - a) * f;
                }
                break;
            }
        }
    }
    let [r, g, b] = rgb;
    format!("rgb({r:.0} {g:.0} {b:.0})")
}

/// `68.4 °C`, or the fault, or `–` for an unconfigured sensor.
#[must_use]
pub fn value_text(s: &Sensor) -> String {
    match (s.celsius, &s.fault, s.configured) {
        (_, _, false) => "–".into(),
        (Some(c), _, _) => format!("{c:.1} °C"),
        (None, Some(f), _) => f.clone(),
        (None, None, _) => "no value".into(),
    }
}

/// A sensor: a dot at its position and a badge with label and value.
fn sensor(s: &Sensor, dot: (f64, f64), badge: (f64, f64)) -> Markup {
    let faulty = s.configured && s.celsius.is_none();
    let class = if faulty { "badge fault" } else { "badge" };
    html! {
        g class=(class) data-sensor=(s.label) {
            title { (s.label) " " (s.role) ": " (value_text(s)) }
            circle class="dot" cx=(dot.0) cy=(dot.1) r="5" fill=(colour(s.celsius)) {}
            rect x=(badge.0) y=(badge.1) width="118" height="44" rx="7" {}
            text class="lbl" x=(badge.0 + 9.0) y=(badge.1 + 17.0) { (s.label) " · " (s.role) }
            text class="val" x=(badge.0 + 9.0) y=(badge.1 + 37.0) { (value_text(s)) }
        }
    }
}

/// The diagram for one snapshot.
#[must_use]
pub fn render(snap: &Snapshot) -> Markup {
    let [s1, s2, s3, s4, s5] = &snap.sensors;
    let running = snap.pump.percent > 0;
    let run = if running { " run" } else { "" };
    let (y_in, y_out) = (y_of(COIL_TOP_MM), y_of(COIL_BOTTOM_MM));
    let (y_s2, y_s3) = (y_of(S2_MM), y_of(S3_MM));
    let off = |y: f64| (y - ST_TOP) / (ST_BOTTOM - ST_TOP);

    // Solar coil: zigzag from the inlet (top, right side, where the pipes
    // come in) down to the outlet.
    let st_r = ST_X + ST_W;
    let mut coil = format!("M{st_r} {y_in:.1}");
    let turns = 7;
    for i in 1..=turns {
        let y = y_in + (y_out - y_in) * f64::from(i) / f64::from(turns);
        let x = if i % 2 == 1 { ST_X + 14.0 } else { st_r - 14.0 };
        coil.push_str(&format!(" L{x:.1} {y:.1}"));
    }
    coil.push_str(&format!(" L{st_r} {y_out:.1}"));

    // Flow: collector outlet (top left of the panel) → store coil inlet.
    let flow = format!("M470 50 H435 V{y_in:.1} H{st_r}");
    // Return: coil outlet → pump → collector inlet (bottom right).
    let ret = format!("M{st_r} {y_out:.1} H610 V110");

    html! {
        svg class="diagram" viewBox="0 -12 690 392" role="img"
            aria-label="Solar loop: collector, pipes, pump and store with live temperatures" {
            defs {
                linearGradient id="store-fill" x1="0" y1="0" x2="0" y2="1" {
                    stop offset="0" stop-color=(colour(s3.celsius)) {}
                    stop offset=(format!("{:.3}", off(y_s3))) stop-color=(colour(s3.celsius)) {}
                    stop offset=(format!("{:.3}", off(y_s2))) stop-color=(colour(s2.celsius)) {}
                    stop offset="1" stop-color=(colour(s2.celsius)) {}
                }
            }
            // Collector: a tilted panel of tubes.
            g class="collector" {
                path class="panel" d="M470 40 H650 L630 110 H450 Z" {}
                @for i in 0..8 {
                    @let x = 480.0 + 20.0 * f64::from(i);
                    path class="tube" d=(format!("M{x} 44 L{:.1} 106", x - 18.0)) {}
                }
                text class="name" x="540" y="132" text-anchor="middle" { "Collector" }
            }
            // Pipes, with moving dashes while the pump runs.
            path class=(format!("pipe hot{run}")) d=(flow) {}
            path class=(format!("pipe cold{run}")) d=(ret) {}
            // Store, to scale, with its stratification.
            g class="store" {
                rect class="vessel" x=(ST_X) y=(ST_TOP) width=(ST_W) height=(ST_BOTTOM - ST_TOP)
                    rx="28" fill="url(#store-fill)" {}
                path class="coil" d=(coil) {}
                text class="name" x=(ST_X + ST_W / 2.0) y=(ST_BOTTOM + 22.0) text-anchor="middle" { "Store 800 l" }
                @if snap.control.store_max_reached {
                    text class="warn" x=(ST_X + ST_W / 2.0) y=(ST_TOP - 10.0) text-anchor="middle" {
                        "store max " (format!("{:.0}", snap.control.store_max_c)) " °C"
                    }
                }
            }
            // Pump on the return.
            g class=(if running { "pump on" } else { "pump" }) {
                title { "Solar pump: " (snap.pump.percent) " %" }
                circle cx="500" cy=(y_out) r="16" {}
                path d=(format!("M493 {:.1} L510 {y_out:.1} L493 {:.1} Z", y_out - 9.0, y_out + 9.0)) {}
                text class="val" x="500" y=(y_out + 40.0) text-anchor="middle" {
                    @if running { (snap.pump.percent) " %" } @else { "off" }
                }
            }
            // Sensors.
            (sensor(s1, (470.0, 50.0), (330.0, -2.0)))
            // S4 and S5 sit at the store (installation.md), so they are
            // drawn just in front of the coil's inlet and outlet, one above
            // the other.
            (sensor(s4, (st_r + 22.0, y_in), (st_r + 22.0, y_in - 52.0)))
            (sensor(s5, (st_r + 22.0, y_out), (st_r + 22.0, y_out + 10.0)))
            // S2 and S3 sit in the left-hand sleeves (installation.md).
            (sensor(s2, (ST_X + 10.0, y_s2), (ST_X - 130.0, y_s2 - 22.0)))
            (sensor(s3, (ST_X + 10.0, y_s3), (ST_X - 130.0, y_s3 - 22.0)))
            text class="clock" x="684" y="376" text-anchor="end" { (snap.time) }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours() {
        assert_eq!(colour(Some(10.0)), "rgb(59 76 192)");
        assert_eq!(colour(Some(50.0)), "rgb(221 220 220)");
        assert_eq!(colour(Some(90.0)), "rgb(180 4 38)");
        assert_eq!(colour(Some(200.0)), "rgb(180 4 38)");
        assert_eq!(colour(Some(-5.0)), "rgb(59 76 192)");
        assert_eq!(colour(Some(40.0)), "rgb(181 198 237)");
        assert_eq!(colour(None), "var(--fault)");
    }

    #[test]
    fn diagram_shows_values_and_state() {
        let mut s = Snapshot::example();
        let svg = render(&s).into_string();
        assert!(svg.starts_with("<svg"));
        assert!(svg.contains("68.4 °C"));
        assert!(svg.contains("pipe hot run"));
        assert!(svg.contains("42 %"));
        s.pump.percent = 0;
        s.sensors[0].celsius = None;
        s.sensors[0].fault = Some("OpenCircuit".into());
        let svg = render(&s).into_string();
        assert!(!svg.contains(" run\""));
        assert!(svg.contains(">off<"));
        assert!(svg.contains("badge fault"));
        assert!(svg.contains("OpenCircuit"));
    }

    #[test]
    fn store_to_scale() {
        // 560 mm of 1845 mm from the bottom.
        assert!((y_of(560.0) - (350.0 - 560.0 * 300.0 / 1845.0)).abs() < 1e-9);
        assert!(y_of(1270.0) < y_of(560.0));
    }
}
