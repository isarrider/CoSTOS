//! Log lines with a priority the journal understands.
//!
//! Under systemd the daemon's output goes to the journal, and systemd sets
//! `JOURNAL_STREAM`. The journal reads a leading `<N>` on a line as its
//! syslog priority (`SyslogLevelPrefix=`, on by default), so
//! `journalctl -u costosd -p warning` shows exactly the lines worth
//! looking at. Elsewhere (Docker, a terminal) no prefix is written.
//!
//! | Macro | Priority | Used for |
//! |---|---|---|
//! | `log_err!` | 3 err | the watchdog self-test failed or out of range, PWM readback mismatch, PWM write errors, the daemon stopping on an error |
//! | `log_warn!` | 4 warning | sensor-side problems (no first reading, 1-Wire without bulk conversion), alarms raised or restored, settings or time zone problems |
//! | `log_notice!` | 5 notice | safety interventions of the supervisor |
//! | `eprintln!` | 6 info (the journal's default) | everything else |
//!
//! No logging framework: these few lines need nothing more.

/// The prefix for a syslog priority, or nothing outside the journal.
#[must_use]
pub fn prefix(priority: u8) -> &'static str {
    static JOURNAL: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*JOURNAL.get_or_init(|| std::env::var_os("JOURNAL_STREAM").is_some()) {
        return "";
    }
    match priority {
        0..=3 => "<3>",
        4 => "<4>",
        5 => "<5>",
        _ => "<6>",
    }
}

/// An error: something is wrong that needs a person (priority 3).
macro_rules! log_err {
    ($($t:tt)*) => { eprintln!("{}{}", $crate::log::prefix(3), format_args!($($t)*)) };
}

/// A warning: worth looking at (priority 4).
macro_rules! log_warn {
    ($($t:tt)*) => { eprintln!("{}{}", $crate::log::prefix(4), format_args!($($t)*)) };
}

/// A notice: normal but significant, e.g. a safety intervention
/// (priority 5).
macro_rules! log_notice {
    ($($t:tt)*) => { eprintln!("{}{}", $crate::log::prefix(5), format_args!($($t)*)) };
}
