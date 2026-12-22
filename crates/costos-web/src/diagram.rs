//! The system diagram: an SVG rendered by the server (ARCHITECTURE 7.4).
//!
//! **Layout** (the store's shape from the settings, W6; the rest of
//! the plant as in the reference installation):
//!
//! ```text
//!  House ◄──┐                                ┌── flow ── collector ●S1
//!   │  (S7) └──── ┌────────┐ upper coil       │          ╱▔▔▔▔▔▔▔╱
//!  (S8)    ┌────► │ ~~~~~~ │ (heat pump)      │         ╱_______╱
//!   │  (S6)│      │ ~coil~ │◄────(S4)─────────┘             ▲
//!  Heat pump      │ ~coil~ │ lower coil (solar)             │
//!                 │        │─────(S5)───────(pump)►─────────┘ return
//!                 └────────┘   S3, S2 at their heights
//! ```
//!
//! Above the store the fresh-water coil's connections at the top (cold
//! water in with S9 on the left, hot water out with S10 on the right);
//! only measured, drawn without animation, "–" without the HAT.
//!
//! Heating circuit on the left (heat pump → S6 → upper coil → S7 →
//! house → S8 → heat pump), the store in the middle with both coils, the
//! solar loop on the right, so the solar pump points the way the fluid
//! goes, from the store towards the collector. The heating circuit is only
//! measured (S6–S8), so it is drawn without flow animation; its sensors
//! (and S9/S10)
//! show "–" where they aren't available (the simulator has none).
//!
//! The store is drawn to scale from the settings' `store` section
//! (Settings → System → Store; the reference: 1845 mm high, Ø 790 mm,
//! solar coil 300–810 mm, heat-pump coil 1060–1380 mm, S2/S3 at their
//! sleeves, installation.md): always 300 units high, its width from the
//! diameter in the same scale but kept between `MIN_W` and `MAX_W` so
//! a slim or squat store still leaves room for the pipes and badges (`Geo`).
//! Without a second coil the heating circuit (heat pump, house, S6–S8) is
//! left out. Its fill is a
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

/// Store drawing: left edge, top and bottom in SVG units. The width
/// follows the diameter (`Geo`).
const ST_X: f64 = 400.0;
const ST_TOP: f64 = 50.0;
const ST_BOTTOM: f64 = 350.0;
/// Narrowest and widest store drawing: wider would push the badges on
/// its right into the collector, narrower leaves no room for the coils.
const MIN_W: f64 = 70.0;
const MAX_W: f64 = 140.0;

/// The store's drawing, from its shape in the settings.
struct Geo {
    /// Height in mm (the drawing's 300 units).
    height_mm: f64,
    /// Width in SVG units.
    w: f64,
}

impl Geo {
    fn of(store: &costos_config::Store) -> Self {
        let height_mm = f64::from(store.height_mm.max(1));
        let w =
            (f64::from(store.diameter_mm) * (ST_BOTTOM - ST_TOP) / height_mm).clamp(MIN_W, MAX_W);
        Self { height_mm, w }
    }

    /// SVG y of a height in the store, mm above the floor.
    fn y(&self, mm: u32) -> f64 {
        ST_BOTTOM - f64::from(mm) * (ST_BOTTOM - ST_TOP) / self.height_mm
    }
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
        if let [(t0, c0), (t1, c1)] = w
            && t <= *t1
        {
            let f = (t - t0) / (t1 - t0);
            for (k, out) in rgb.iter_mut().enumerate() {
                let a = c0.get(k).copied().unwrap_or(0.0);
                let b = c1.get(k).copied().unwrap_or(0.0);
                *out = a + (b - a) * f;
            }
            break;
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

/// A zigzag coil inside the store, entering and leaving on side `x0`
/// (the vessel edge) between heights `y_a` (where the fluid comes in) and
/// `y_b` (where it leaves).
fn coil(x0: f64, width: f64, inward: f64, y_a: f64, y_b: f64, turns: u32) -> String {
    let far = x0 + inward * (width - 14.0);
    let near = x0 + inward * 14.0;
    let mut d = format!("M{x0} {y_a:.1}");
    for i in 1..=turns {
        let y = y_a + (y_b - y_a) * f64::from(i) / f64::from(turns);
        let x = if i % 2 == 1 { far } else { near };
        d.push_str(&format!(" L{x:.1} {y:.1}"));
    }
    d.push_str(&format!(" L{x0} {y_b:.1}"));
    d
}

/// A labelled box (heat pump, house).
fn unit(class: &str, x: f64, y: f64, label: &str) -> Markup {
    html! {
        g class=(format!("unit {class}")) {
            rect x=(x) y=(y) width="110" height="50" rx="8" {}
            text class="name" x=(x + 55.0) y=(y + 30.0) text-anchor="middle" { (label) }
        }
    }
}

/// The diagram for one snapshot.
#[must_use]
pub fn render(snap: &Snapshot) -> Markup {
    let [s1, s2, s3, s4, s5] = &snap.sensors;
    let [s6, s7, s8, s9, s10] = &snap.extra;
    let running = snap.pump.percent > 0;
    let run = if running { " run" } else { "" };
    let st = &snap.store;
    let g = Geo::of(st);
    let st_w = g.w;
    let st_r = ST_X + st_w;
    let (y_in, y_out) = (g.y(st.solar_coil.top_mm), g.y(st.solar_coil.bottom_mm));
    // The second coil, if any: the heating circuit is drawn with it.
    let heating = match st.heating_coil {
        costos_config::HeatingCoil::Coil { bottom_mm, top_mm } => {
            Some((g.y(bottom_mm), g.y(top_mm)))
        }
        costos_config::HeatingCoil::None => None,
    };
    let (y_hp_in, y_hp_out) = heating.unwrap_or((0.0, 0.0));
    let (y_s2, y_s3) = (g.y(st.s2_mm), g.y(st.s3_mm));
    let rx = (st_w / 4.0).min(28.0);
    let off = |y: f64| (y - ST_TOP) / (ST_BOTTOM - ST_TOP);

    // Solar (right): collector outlet → flow → lower coil inlet (810 mm);
    // coil outlet (300 mm) → return → pump → collector inlet.
    let flow = format!("M720 50 H690 V{y_in:.1} H{st_r}");
    let ret = format!("M{st_r} {y_out:.1} H860 V110");
    // Heating (left): heat pump → S6 → upper coil inlet (1060 mm); coil
    // outlet (1380 mm) → S7 → house → S8 → back to the heat pump.
    let to_store = format!("M130 275 H250 V{y_hp_in:.1} H{ST_X}");
    let to_house = format!("M{ST_X} {y_hp_out:.1} H250 V45 H130");
    let house_return = "M75 70 V250";
    // Fresh water (top): cold in on the left, hot out on the right, both
    // at the store top (installation.md: KW/WW ¾" at the top), clear of
    // the rounded corners (rx 28).
    let inset = (st_w / 4.0).min(32.0);
    let (x_cold, x_hot, y_fw) = (ST_X + inset, ST_X + st_w - inset, -10.0);
    let cold_in = format!("M300 {y_fw} H{x_cold} V{ST_TOP}");
    let hot_out = format!("M{x_hot} {ST_TOP} V{y_fw} H560");

    html! {
        svg class="diagram" viewBox="0 -64 960 444" role="img"
            aria-label="Solar loop, heating circuit and fresh water: collector, heat pump, house, pipes, pump and store with live temperatures" {
            defs {
                linearGradient id="store-fill" x1="0" y1="0" x2="0" y2="1" {
                    stop offset="0" stop-color=(colour(s3.celsius)) {}
                    stop offset=(format!("{:.3}", off(y_s3))) stop-color=(colour(s3.celsius)) {}
                    stop offset=(format!("{:.3}", off(y_s2))) stop-color=(colour(s2.celsius)) {}
                    stop offset="1" stop-color=(colour(s2.celsius)) {}
                }
            }
            // Heating circuit: drawn for orientation; S6–S8 are only
            // measured, nothing in it is controlled (installation.md).
            @if heating.is_some() { g class="heating" {
                path class="pipe warm" d=(to_store) {}
                path class="pipe warm" d=(to_house) {}
                path class="pipe cool" d=(house_return) {}
                (unit("house", 20.0, 20.0, "House"))
                (unit("heat-pump", 20.0, 250.0, "Heat pump"))
            } }
            // Fresh water: drawn for orientation, only measured (S9, S10).
            g class="fresh-water" {
                path class="pipe cool" d=(cold_in) {}
                path class="pipe warm" d=(hot_out) {}
            }
            // Collector: a tilted panel of tubes.
            g class="collector" {
                path class="panel" d="M720 40 H900 L880 110 H700 Z" {}
                @for i in 0..8 {
                    @let x = 730.0 + 20.0 * f64::from(i);
                    path class="tube" d=(format!("M{x} 44 L{:.1} 106", x - 18.0)) {}
                }
                text class="name" x="790" y="132" text-anchor="middle" { "Collector" }
            }
            // Solar pipes, with moving dashes while the pump runs.
            path class=(format!("pipe hot{run}")) d=(flow) {}
            path class=(format!("pipe cold{run}")) d=(ret) {}
            // Store, to scale, with its stratification and both coils.
            g class="store" {
                rect class="vessel" x=(ST_X) y=(ST_TOP) width=(st_w) height=(ST_BOTTOM - ST_TOP)
                    rx=(format!("{rx:.1}")) fill="url(#store-fill)" {}
                @if heating.is_some() {
                    path class="coil upper" d=(coil(ST_X, st_w, 1.0, y_hp_in, y_hp_out, 5)) {}
                }
                path class="coil" d=(coil(st_r, st_w, -1.0, y_in, y_out, 7)) {}
                text class="name" x=(ST_X + st_w / 2.0) y=(ST_BOTTOM + 22.0) text-anchor="middle" {
                    "Store " (format!("{:.0}", st.volume_l)) " l"
                }
                @if snap.control.store_max_reached {
                    // Inside the vessel's top: above it run the fresh-water
                    // pipes.
                    text class="warn" x=(ST_X + st_w / 2.0) y=(ST_TOP + 20.0) text-anchor="middle" {
                        "store max " (format!("{:.0}", snap.control.store_max_c)) " °C"
                    }
                }
            }
            // Solar pump on the return, pointing the way the fluid goes.
            g class=(if running { "pump on" } else { "pump" }) {
                title { "Solar pump: " (snap.pump.percent) " %" }
                circle cx="760" cy=(y_out) r="16" {}
                path d=(format!("M753 {:.1} L770 {y_out:.1} L753 {:.1} Z", y_out - 9.0, y_out + 9.0)) {}
                text class="val" x="760" y=(y_out + 40.0) text-anchor="middle" {
                    @if running { (snap.pump.percent) " %" } @else { "off" }
                }
            }
            // Solar sensors: S1 at the collector outlet, S4/S5 at the
            // lower coil's connections.
            (sensor(s1, (720.0, 50.0), (580.0, -2.0)))
            (sensor(s4, (st_r + 22.0, y_in), (st_r + 22.0, y_in - 48.0)))
            (sensor(s5, (st_r + 22.0, y_out), (st_r + 22.0, y_out + 10.0)))
            // Store sensors (left-hand sleeves; badges on the right, where
            // there is room between the solar connections).
            (sensor(s3, (st_r - 12.0, y_s3), (st_r + 22.0, y_s3 - 30.0)))
            (sensor(s2, (st_r - 12.0, y_s2), (st_r + 22.0, y_s2 - 22.0)))
            // Heating sensors: S6 before the upper coil, S7 after it, S8
            // on the way back from the house.
            @if heating.is_some() {
                (sensor(s6, (250.0, 225.0), (262.0, 203.0)))
                (sensor(s7, (250.0, 90.0), (262.0, 68.0)))
                (sensor(s8, (75.0, 160.0), (87.0, 138.0)))
            }
            // Fresh-water sensors on the pipes close to the coil's
            // connections; badges above the pipes.
            (sensor(s9, (340.0, y_fw), (281.0, y_fw - 52.0)))
            (sensor(s10, (520.0, y_fw), (461.0, y_fw - 52.0)))
            @let (iso, f) = crate::timefmt::attrs(snap.t_ms, crate::timefmt::Fmt::Hms);
            text class="clock" x="954" y="376" text-anchor="end" data-time=(iso) data-f=(f) {
                (crate::timefmt::text(snap.t_ms, crate::timefmt::Fmt::Hms))
            }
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
        // S9/S10 drawn with their values, "–" when not configured.
        assert!(svg.contains("S9 · cold water") && svg.contains("48.3 °C"));
        s.extra[4].configured = false;
        s.extra[4].celsius = None;
        assert!(render(&s).into_string().contains("S10 · hot water"));
    }

    #[test]
    fn store_to_scale() {
        let g = Geo::of(&costos_config::Store::default());
        // 560 mm of 1845 mm from the bottom.
        assert!((g.y(560) - (350.0 - 560.0 * 300.0 / 1845.0)).abs() < 1e-9);
        assert!(g.y(1270) < g.y(560));
        // Ø 790 of 1845 mm: 128.5 units wide, to scale.
        assert!((g.w - 790.0 * 300.0 / 1845.0).abs() < 1e-9);
        // A squat store is kept narrow enough for the badges.
        let squat = costos_config::Store {
            height_mm: 1000,
            diameter_mm: 1200,
            ..costos_config::Store::default()
        };
        assert!((Geo::of(&squat).w - MAX_W).abs() < 1e-9);
    }

    /// The shape follows the settings: another volume in the label, the
    /// coils at their heights, no heating circuit without a second coil.
    #[test]
    fn shape_from_the_settings() {
        let mut s = Snapshot::example();
        let svg = render(&s).into_string();
        assert!(svg.contains("Store 800 l") && svg.contains("class=\"heating\""));
        assert!(svg.contains("S6 · "));
        s.store.volume_l = 500.0;
        s.store.heating_coil = costos_config::HeatingCoil::None;
        let svg = render(&s).into_string();
        assert!(svg.contains("Store 500 l"));
        assert!(!svg.contains("class=\"heating\"") && !svg.contains("coil upper"));
        assert!(
            !svg.contains("S6 · "),
            "S6-S8 belong to the heating circuit"
        );
        // The solar coil moved: its inlet is drawn at the new height.
        s.store.solar_coil.top_mm = 1000;
        let y = Geo::of(&s.store).y(1000);
        assert!(render(&s).into_string().contains(&format!("V{y:.1}")));
    }
}
