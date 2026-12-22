//! The Diagnostics page's data (Settings → Diagnostics, `/api/diagnostics`).
//!
//! `costosd` collects it every few seconds (its `diag` module: version,
//! uptime, the watchdog and the HAT's own counters, the clock, the metrics
//! buffer, MQTT, the process) and hands it over with
//! [`crate::Web::set_diagnostics`]. This crate only shows it: groups of
//! rows, each with a name, a value in words and a rating. Keeping the
//! rows generic means a new counter in the daemon needs no change here.
//!
//! The ratings are the daemon's judgement ("1-Wire faults on S3: 12" is a
//! warning, "watchdog self-test: failed" is bad); the page colours them
//! and puts a group with anything bad or a warning open at the top.

use serde::Serialize;

/// How a row is to be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Rating {
    /// Just a fact (a version, a count that has no "good" value).
    Info,
    /// As it should be.
    Ok,
    /// Worth a look; nothing stops.
    Warn,
    /// Something is wrong (the same thing usually also has a banner).
    Bad,
}

impl Rating {
    /// The mark shown in front of the value.
    #[must_use]
    pub const fn mark(self) -> &'static str {
        match self {
            Self::Info => "",
            Self::Ok => "🟢",
            Self::Warn => "🟡",
            Self::Bad => "🔴",
        }
    }
}

/// One line: name, value, rating.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Row {
    /// What it is ("Watchdog self-test").
    pub name: String,
    /// Its value in words ("passed 3 h ago, timeout 1.62 s").
    pub value: String,
    /// How to read it.
    pub rating: Rating,
}

/// A titled group of rows ("Watchdog and HAT", "Metrics" …).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Group {
    /// The group's heading.
    pub title: String,
    /// Its rows, in the daemon's order.
    pub rows: Vec<Row>,
}

impl Group {
    /// An empty group.
    #[must_use]
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            rows: Vec::new(),
        }
    }

    /// Adds a row (builder style, for the daemon's collector).
    pub fn row(&mut self, name: impl Into<String>, value: impl Into<String>, rating: Rating) {
        self.rows.push(Row {
            name: name.into(),
            value: value.into(),
            rating,
        });
    }

    /// The worst rating in the group (Info counts as Ok).
    #[must_use]
    pub fn worst(&self) -> Rating {
        let rank = |r: Rating| match r {
            Rating::Info | Rating::Ok => 0,
            Rating::Warn => 1,
            Rating::Bad => 2,
        };
        self.rows
            .iter()
            .map(|r| r.rating)
            .max_by_key(|r| rank(*r))
            .map_or(Rating::Ok, |r| if rank(r) == 0 { Rating::Ok } else { r })
    }
}

/// Everything the page shows.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Diagnostics {
    /// When it was collected, Unix milliseconds (UTC; shown in the display
    /// zone).
    pub collected_ms: i64,
    /// The groups, in the daemon's order.
    pub groups: Vec<Group>,
}

impl Diagnostics {
    /// The worst rating over all groups.
    #[must_use]
    pub fn worst(&self) -> Rating {
        let mut w = Rating::Ok;
        for g in &self.groups {
            match g.worst() {
                Rating::Bad => return Rating::Bad,
                Rating::Warn => w = Rating::Warn,
                _ => {}
            }
        }
        w
    }

    /// The whole page as plain text, to paste into an issue or a mail:
    /// one `name: value` line per row under each heading.
    #[must_use]
    pub fn as_text(&self) -> String {
        let mut s = format!(
            "CoSTOS diagnostics, {}\n",
            crate::timefmt::text(self.collected_ms, crate::timefmt::Fmt::Dts)
        );
        for g in &self.groups {
            s.push('\n');
            s.push_str(&g.title);
            s.push('\n');
            for r in &g.rows {
                let m = r.rating.mark();
                let sep = if m.is_empty() { "" } else { " " };
                s.push_str(&format!("  {}: {m}{sep}{}\n", r.name, r.value));
            }
        }
        s
    }

    /// A small example (tests, and the page before the first collection).
    #[must_use]
    pub fn example() -> Self {
        let mut a = Group::new("CoSTOS");
        a.row("Version", "0.1.0", Rating::Info);
        a.row("Running for", "3 h 12 min", Rating::Info);
        let mut b = Group::new("Watchdog and HAT");
        b.row("Watchdog self-test", "passed", Rating::Ok);
        b.row("1-Wire faults S3", "12", Rating::Warn);
        Self {
            // 2026-12-21 12:00:00 UTC.
            collected_ms: 1_797_854_400_000,
            groups: vec![a, b],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worst_of_groups_and_page() {
        let d = Diagnostics::example();
        assert_eq!(d.groups[0].worst(), Rating::Ok, "info only counts as ok");
        assert_eq!(d.groups[1].worst(), Rating::Warn);
        assert_eq!(d.worst(), Rating::Warn);
        let mut bad = d.clone();
        bad.groups[0].row("Watchdog", "failed", Rating::Bad);
        assert_eq!(bad.worst(), Rating::Bad);
        assert_eq!(Group::new("empty").worst(), Rating::Ok);
    }

    #[test]
    fn text_has_every_row() {
        let t = Diagnostics::example().as_text();
        assert!(t.starts_with("CoSTOS diagnostics, 2026-12-21 "), "{t}");
        assert!(t.contains("\nCoSTOS\n  Version: 0.1.0\n"), "{t}");
        assert!(t.contains("  1-Wire faults S3: 🟡 12\n"), "{t}");
    }

    #[test]
    fn json_shape() {
        let v = serde_json::to_value(Diagnostics::example()).unwrap();
        assert_eq!(v["groups"][1]["rows"][1]["rating"], "warn");
        assert_eq!(v["groups"][0]["title"], "CoSTOS");
    }
}
