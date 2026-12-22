//! Shadow comparison: CoSTOS's decision against the BX Plus's, every second.
//!
//! The exit criterion of shadow mode (ARCHITECTURE 9) is "decisions match,
//! or every difference is understood". This module finds the differences
//! and says when they started, how long they lasted and what CoSTOS's
//! control was doing at the start, so each one can be understood.
//!
//! **Per second** the pair of decisions falls into one class:
//!
//! | Class | CoSTOS | BX | Meaning |
//! |---|---|---|---|
//! | `BothOff` | off | off | agree |
//! | `BothOn` | on | on | agree on/off; the speeds are compared too |
//! | `OnlyCostos` | on | off | CoSTOS would run, the BX doesn't (e.g. CoSTOS's anti-seize run, or the S1 offset making CoSTOS's ΔT larger) |
//! | `OnlyBx` | off | on | the BX runs, CoSTOS wouldn't (e.g. the BX's longer run-on) |
//! | `NoReference` | — | unknown | vbus2influx gave no usable BX state |
//!
//! **Episodes.** A change from agreeing to one of the `Only…` classes
//! starts an episode (logged with CoSTOS's reason); the return ends it
//! (logged with its length). So the log holds one pair of lines per
//! difference, not one per second.
//!
//! **Totals** per day (reported and reset at midnight UTC, 01:00 CET or
//! 02:00 CEST: no solar run crosses it) and since the
//! start: seconds per class and, while both run, the mean speed difference
//! (CoSTOS − BX).

use costos_core::Seconds;

use crate::backend::Reference;

/// What one second's pair of decisions was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    /// Both off.
    BothOff,
    /// Both on.
    BothOn,
    /// CoSTOS on, BX off.
    OnlyCostos,
    /// CoSTOS off, BX on.
    OnlyBx,
    /// No BX state this second.
    NoReference,
}

impl Class {
    /// Classifies one second.
    #[must_use]
    pub const fn of(costos_on: bool, bx: Option<Reference>) -> Self {
        match (costos_on, bx) {
            (_, None) => Self::NoReference,
            (false, Some(Reference { pump_on: false, .. })) => Self::BothOff,
            (true, Some(Reference { pump_on: true, .. })) => Self::BothOn,
            (true, Some(_)) => Self::OnlyCostos,
            (false, Some(_)) => Self::OnlyBx,
        }
    }

    const fn is_difference(self) -> bool {
        matches!(self, Self::OnlyCostos | Self::OnlyBx)
    }

    const fn index(self) -> usize {
        match self {
            Self::BothOff => 0,
            Self::BothOn => 1,
            Self::OnlyCostos => 2,
            Self::OnlyBx => 3,
            Self::NoReference => 4,
        }
    }
}

/// Seconds per class and the speed difference while both run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Totals {
    /// Seconds per [`Class`], in the order of the enum.
    pub seconds: [u64; 5],
    /// Sum of (CoSTOS − BX) speed over the `BothOn` seconds, %·s.
    pub speed_diff: i64,
    /// Number of difference episodes started.
    pub episodes: u64,
}

impl Totals {
    fn add(&mut self, class: Class, speed_diff: i64) {
        if let Some(s) = self.seconds.get_mut(class.index()) {
            *s = s.saturating_add(1);
        }
        if class == Class::BothOn {
            self.speed_diff = self.speed_diff.saturating_add(speed_diff);
        }
    }

    fn get(&self, class: Class) -> u64 {
        self.seconds.get(class.index()).copied().unwrap_or(0)
    }

    /// Agreement on on/off over the seconds with BX data, % (100 when
    /// there were none yet).
    #[must_use]
    pub fn agree_percent(&self) -> f64 {
        let agree = self
            .get(Class::BothOff)
            .saturating_add(self.get(Class::BothOn));
        let known = agree
            .saturating_add(self.get(Class::OnlyCostos))
            .saturating_add(self.get(Class::OnlyBx));
        #[allow(clippy::cast_precision_loss)]
        if known == 0 {
            100.0
        } else {
            agree as f64 * 100.0 / known as f64
        }
    }

    /// Mean speed difference CoSTOS − BX over the seconds both ran, %.
    #[must_use]
    pub fn mean_speed_diff(&self) -> Option<f64> {
        let on = self.get(Class::BothOn);
        #[allow(clippy::cast_precision_loss)]
        (on > 0).then(|| self.speed_diff as f64 / on as f64)
    }

    /// The day's totals as metrics series (`costos_` + name): agreement
    /// in %, number of differences, minutes per difference class, mean
    /// speed difference while both run. Reset at midnight UTC, so in
    /// Grafana the last value before it is the day's verdict.
    #[must_use]
    pub fn series(&self) -> Vec<(&'static str, f64)> {
        #[allow(clippy::cast_precision_loss)]
        let mut v = vec![
            ("shadow_agree_today_percent", self.agree_percent()),
            ("shadow_differences_today", self.episodes as f64),
            (
                "shadow_only_costos_today_minutes",
                self.get(Class::OnlyCostos) as f64 / 60.0,
            ),
            (
                "shadow_only_bx_today_minutes",
                self.get(Class::OnlyBx) as f64 / 60.0,
            ),
            (
                "shadow_no_bx_data_today_minutes",
                self.get(Class::NoReference) as f64 / 60.0,
            ),
        ];
        if let Some(d) = self.mean_speed_diff() {
            v.push(("shadow_speed_diff_today_percent", d));
        }
        v
    }

    /// One line: agreement in %, the differences in minutes, the mean
    /// speed difference.
    #[must_use]
    pub fn summary(&self) -> String {
        let agree = self
            .get(Class::BothOff)
            .saturating_add(self.get(Class::BothOn));
        let known = agree
            .saturating_add(self.get(Class::OnlyCostos))
            .saturating_add(self.get(Class::OnlyBx));
        #[allow(clippy::cast_precision_loss)]
        let pct = if known == 0 {
            100.0
        } else {
            agree as f64 * 100.0 / known as f64
        };
        let on = self.get(Class::BothOn);
        #[allow(clippy::cast_precision_loss)]
        let speed = if on == 0 {
            String::from("-")
        } else {
            format!("{:+.1} %", self.speed_diff as f64 / on as f64)
        };
        format!(
            "agree {pct:.1} %, CoSTOS only {} min, BX only {} min, {} differences, \
             both on {} min (speed CoSTOS−BX {speed}), no BX data {} min",
            self.get(Class::OnlyCostos) / 60,
            self.get(Class::OnlyBx) / 60,
            self.episodes,
            on / 60,
            self.get(Class::NoReference) / 60,
        )
    }
}

/// Something worth a log line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// A difference started; `reason` is what CoSTOS's control was doing.
    Started {
        /// `OnlyCostos` or `OnlyBx`.
        class: Class,
        /// CoSTOS's statuses at the start.
        reason: String,
    },
    /// A difference ended after `seconds`.
    Ended {
        /// `OnlyCostos` or `OnlyBx`.
        class: Class,
        /// How long it lasted.
        seconds: u64,
    },
    /// Local midnight: the day's totals (then reset).
    Day(Totals),
}

/// The running comparison.
#[derive(Clone, Debug, Default)]
pub struct Comparison {
    /// Since the start.
    pub total: Totals,
    /// Since midnight UTC (the day by `Tick::date`).
    pub day: Totals,
    /// The difference in progress: class and start.
    current: Option<(Class, Seconds)>,
    /// The highest date seen (UTC days since 1970): the day only rolls
    /// over when the date goes above it, never on a clock stepped back.
    max_date: Option<u32>,
}

impl Comparison {
    /// Takes one second. `reason` is only built when an episode starts.
    /// Returns up to two events (a day rollover and an episode change can
    /// fall on the same second).
    pub fn observe(
        &mut self,
        now: Seconds,
        date: u32,
        costos_speed: u8,
        bx: Option<Reference>,
        reason: impl FnOnce() -> String,
    ) -> Vec<Event> {
        let mut events = Vec::new();
        if self.max_date.is_some_and(|m| date > m) {
            events.push(Event::Day(self.day));
            self.day = Totals::default();
        }
        self.max_date = Some(self.max_date.map_or(date, |m| m.max(date)));

        let class = Class::of(costos_speed > 0, bx);
        let diff = bx.map_or(0, |r| {
            i64::from(costos_speed).saturating_sub(i64::from(r.speed_percent))
        });
        self.total.add(class, diff);
        self.day.add(class, diff);

        match self.current {
            Some((c, since)) if c != class => {
                events.push(Event::Ended {
                    class: c,
                    seconds: now.get().saturating_sub(since.get()),
                });
                self.current = None;
            }
            _ => {}
        }
        if class.is_difference() && self.current.is_none() {
            self.current = Some((class, now));
            self.total.episodes = self.total.episodes.saturating_add(1);
            self.day.episodes = self.day.episodes.saturating_add(1);
            events.push(Event::Started {
                class,
                reason: reason(),
            });
        }
        events
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bx(on: bool, speed: u8) -> Option<Reference> {
        Some(Reference {
            pump_on: on,
            speed_percent: speed,
        })
    }

    #[test]
    fn classes() {
        assert_eq!(Class::of(false, bx(false, 0)), Class::BothOff);
        assert_eq!(Class::of(true, bx(true, 30)), Class::BothOn);
        assert_eq!(Class::of(true, bx(false, 0)), Class::OnlyCostos);
        assert_eq!(Class::of(false, bx(true, 30)), Class::OnlyBx);
        assert_eq!(Class::of(true, None), Class::NoReference);
    }

    /// CoSTOS starts 2 minutes before the BX, then both run with CoSTOS
    /// 5 % faster: one episode of 120 s, speed difference +5 %.
    #[test]
    fn episode_and_speed() {
        let mut c = Comparison::default();
        let mut log = Vec::new();
        for t in 0..600_u64 {
            let (costos, b) = match t {
                0..100 => (0, bx(false, 0)),
                100..220 => (40, bx(false, 0)),
                _ => (40, bx(true, 35)),
            };
            log.extend(c.observe(Seconds::new(t), 100, costos, b, || "ΔT on".into()));
        }
        assert_eq!(
            log,
            vec![
                Event::Started {
                    class: Class::OnlyCostos,
                    reason: "ΔT on".into()
                },
                Event::Ended {
                    class: Class::OnlyCostos,
                    seconds: 120
                },
            ]
        );
        assert_eq!(c.total.get(Class::OnlyCostos), 120);
        assert_eq!(c.total.get(Class::BothOn), 380);
        assert_eq!(c.total.speed_diff, 5 * 380);
        assert!(c.total.summary().contains("speed CoSTOS−BX +5.0 %"));
        let s = c.total.series();
        assert!(
            s.iter()
                .any(|(n, v)| *n == "shadow_only_costos_today_minutes" && (*v - 2.0).abs() < 1e-9)
        );
        assert!(
            s.iter()
                .any(|(n, v)| *n == "shadow_speed_diff_today_percent" && (*v - 5.0).abs() < 1e-9)
        );
    }

    /// A direct switch from one difference to the other ends the first and
    /// starts the second.
    #[test]
    fn direct_switch_between_differences() {
        let mut c = Comparison::default();
        let a = c.observe(Seconds::new(0), 100, 50, bx(false, 0), || "a".into());
        let b = c.observe(Seconds::new(1), 100, 0, bx(true, 30), || "b".into());
        assert_eq!(a.len(), 1);
        assert_eq!(
            b,
            vec![
                Event::Ended {
                    class: Class::OnlyCostos,
                    seconds: 1
                },
                Event::Started {
                    class: Class::OnlyBx,
                    reason: "b".into()
                },
            ]
        );
    }

    #[test]
    fn day_rollover() {
        let mut c = Comparison::default();
        let _ = c.observe(Seconds::new(0), 100, 0, bx(false, 0), String::new);
        let e = c.observe(Seconds::new(1), 101, 0, bx(false, 0), String::new);
        assert!(matches!(e.as_slice(), [Event::Day(t)] if t.get(Class::BothOff) == 1));
        assert_eq!(c.day.get(Class::BothOff), 1);
        assert_eq!(c.total.get(Class::BothOff), 2);
    }

    /// A clock stepped back, even over midnight into yesterday and forward
    /// again, never starts a day twice: only a date above the highest seen
    /// rolls over.
    #[test]
    fn clock_steps_back_never_roll_the_day() {
        let mut c = Comparison::default();
        let mut days = 0;
        // Day 100, back to day 99 (a wrong clock corrected), day 100
        // again, then day 101: one rollover, at 101.
        for (t, date) in [(0, 100), (1, 100), (2, 99), (3, 99), (4, 100), (5, 101)] {
            let e = c.observe(Seconds::new(t), date, 0, bx(false, 0), String::new);
            days += e.iter().filter(|e| matches!(e, Event::Day(_))).count();
        }
        assert_eq!(days, 1);
        assert_eq!(c.day.get(Class::BothOff), 1, "only day 101's second");
        assert_eq!(c.total.get(Class::BothOff), 6);
    }
}
