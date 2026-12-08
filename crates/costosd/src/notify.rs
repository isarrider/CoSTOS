//! systemd notifications (`Type=notify`, `WatchdogSec=`), without
//! libsystemd: one datagram per message to `$NOTIFY_SOCKET`
//! (sd_notify(3)'s protocol).
//!
//! | Message | When | What systemd does |
//! |---|---|---|
//! | `READY=1` | the first control second ran | the unit is "active"; `systemctl start` returns |
//! | `WATCHDOG=1` | after a control second, at most every 2 s | with `WatchdogSec=` it restarts the daemon when these stop: a hung loop |
//! | `STATUS=…` | with the watchdog message | shown by `systemctl status` |
//! | `STOPPING=1` | on SIGTERM, before saving | |
//!
//! Outside systemd (Docker, a terminal) `NOTIFY_SOCKET` isn't set and
//! nothing is sent. The HAT's own watchdog is independent of this: it
//! switches the outputs off within 5–14 s whatever systemd does
//! (HAT-1wire 4.6); systemd's brings the daemon back.

use std::os::unix::net::UnixDatagram;
use std::time::{Duration, Instant};

/// The connection to systemd, if there is one.
pub struct Notify {
    sock: Option<(UnixDatagram, std::os::unix::net::SocketAddr)>,
    last_watchdog: Option<Instant>,
}

/// The socket address from `NOTIFY_SOCKET`: a path, or an abstract name
/// (leading `@`).
fn address(var: &str) -> Option<std::os::unix::net::SocketAddr> {
    if let Some(name) = var.strip_prefix('@') {
        use std::os::linux::net::SocketAddrExt;
        std::os::unix::net::SocketAddr::from_abstract_name(name.as_bytes()).ok()
    } else if var.starts_with('/') {
        std::os::unix::net::SocketAddr::from_pathname(var).ok()
    } else {
        None
    }
}

impl Notify {
    /// From the environment; a no-op outside systemd.
    #[must_use]
    pub fn from_env() -> Self {
        let sock = std::env::var("NOTIFY_SOCKET")
            .ok()
            .and_then(|v| address(&v))
            .and_then(|a| UnixDatagram::unbound().ok().zip(Some(a)));
        Self {
            sock,
            last_watchdog: None,
        }
    }

    /// Whether systemd is listening.
    #[must_use]
    pub const fn active(&self) -> bool {
        self.sock.is_some()
    }

    fn send(&self, msg: &str) {
        if let Some((s, a)) = &self.sock {
            // Best effort: systemd not answering must never stop the loop.
            let _ = s.send_to_addr(msg.as_bytes(), a);
        }
    }

    /// The daemon is up (after its first control second).
    pub fn ready(&self) {
        self.send("READY=1");
    }

    /// A control second finished: feeds systemd's watchdog (at most every
    /// 2 s) with a one-line status (only built when it is sent).
    pub fn alive(&mut self, status: impl FnOnce() -> String) {
        if self.sock.is_none()
            || self
                .last_watchdog
                .is_some_and(|t| t.elapsed() < Duration::from_secs(2))
        {
            return;
        }
        let status = status();
        self.last_watchdog = Some(Instant::now());
        // Newlines would end the STATUS field early.
        let status = status.replace('\n', " ");
        self.send(&format!("WATCHDOG=1\nSTATUS={status}"));
    }

    /// The daemon is stopping.
    pub fn stopping(&self) {
        self.send("STOPPING=1");
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn talks_the_protocol() {
        let dir = std::env::temp_dir().join(format!("costosd-notify-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("notify.sock");
        let server = UnixDatagram::bind(&path).unwrap();
        server
            .set_read_timeout(Some(Duration::from_secs(1)))
            .unwrap();
        let mut n = Notify {
            sock: Some((
                UnixDatagram::unbound().unwrap(),
                address(path.to_str().unwrap()).unwrap(),
            )),
            last_watchdog: None,
        };
        let mut buf = [0_u8; 256];
        let mut recv = || {
            let k = server.recv(&mut buf).unwrap();
            String::from_utf8_lossy(&buf[..k]).into_owned()
        };
        n.ready();
        assert_eq!(recv(), "READY=1");
        n.alive(|| "S1 61.5\nS2 40".into());
        assert_eq!(recv(), "WATCHDOG=1\nSTATUS=S1 61.5 S2 40");
        // Rate-limited: the second one within 2 s isn't sent.
        n.alive(|| "again".into());
        n.stopping();
        assert_eq!(recv(), "STOPPING=1");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn addresses() {
        assert!(address("@/org/freedesktop/systemd1/notify").is_some());
        assert!(address("/run/systemd/notify").is_some());
        assert!(address("relative").is_none());
        assert!(
            !Notify {
                sock: None,
                last_watchdog: None
            }
            .active()
        );
    }
}
