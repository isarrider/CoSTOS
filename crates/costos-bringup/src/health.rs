//! `costos-bringup health`: asks the running costosd whether its control
//! loop runs, for Docker's `HEALTHCHECK` (the image has no shell, curl or
//! wget: it is built `FROM scratch`).
//!
//! One `GET /healthz` over a plain socket, with 3 s for connecting and
//! for the answer; exit code 0 for HTTP 200, 1 for anything else (503
//! `starting` / `stalled`, no answer, refused). The answer's body is
//! printed, so `docker inspect` shows why.
//!
//! **Where it asks** ([`address`]): `--port N` on `127.0.0.1` if given;
//! else the address costosd noted when it opened the web interface (the
//! file `web-address` in the state directory: with a port taken it isn't
//! the settings' one); else the web address in the settings in use (`installation.web`, W2),
//! read from the state directory (`--state-dir`, default `/data` as in
//! the image): an address bound to every interface (`0.0.0.0:8080`) is
//! asked on the loopback, a specific one (`192.168.1.5:8080`) there.
//! Without settings yet (a first start still running): `127.0.0.1:8080`.
//! No answer there: `127.0.0.1:8080` once more ([`FALLBACK`]), where
//! costosd listens when it can't open the settings' address.
//!
//! | `/healthz` says | When | Docker shows |
//! |---|---|---|
//! | 200 `ok` | control seconds arrive | `healthy` |
//! | 503 `starting` | before the first (the HAT's self-test, about 20 s) | `starting` (within the start period) |
//! | 503 `stalled: …` | none for 10 s: the loop or its backend hangs | `unhealthy` after 3 failed checks |
//! | no answer | costosd isn't running, or its web interface couldn't be opened at all | `unhealthy` |
//!
//! Docker itself doesn't restart an unhealthy container; the state is for
//! `docker ps`, monitors (Uptime Kuma …) and a watchdog container if one
//! is wanted. The process exiting is what `--restart unless-stopped`
//! catches.

use std::io::{Read as _, Write as _};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::path::Path;
use std::time::Duration;

use costos_config::installation::WEB_ADDRESS_FILE;

/// The port of the web interface when the settings don't say.
pub const DEFAULT_PORT: u16 = 8080;

/// Where costosd's web interface is when the settings' address can't be
/// opened (`costosd` `install::FALLBACK_WEB`), asked on the loopback.
pub const FALLBACK: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), DEFAULT_PORT);

/// The state directory in the Docker image.
pub const DEFAULT_STATE_DIR: &str = "/data";

/// Where to ask (module docs): `port` if given, else the settings' web
/// address, else `127.0.0.1:8080`.
pub fn address(port: Option<u16>, state_dir: &Path) -> Result<SocketAddr, String> {
    if let Some(p) = port {
        return Ok(SocketAddr::from(([127, 0, 0, 1], p)));
    }
    // Where costosd really opened it, if it said so.
    let noted = std::fs::read_to_string(state_dir.join(WEB_ADDRESS_FILE))
        .ok()
        .and_then(|s| s.trim().parse::<SocketAddr>().ok());
    if let Some(a) = noted {
        return Ok(reachable(a));
    }
    let dir = state_dir.join("settings");
    // Opening the store would create the directory: only look at one
    // that is there.
    if !dir.is_dir() {
        return Ok(SocketAddr::from(([127, 0, 0, 1], DEFAULT_PORT)));
    }
    let store = costos_config::store::Store::open(&dir, 1)
        .map_err(|e| format!("{}: {e}", dir.display()))?;
    let web = match store.latest_valid() {
        Ok((Some(rev), _)) => rev.settings.installation.web,
        _ => return Ok(SocketAddr::from(([127, 0, 0, 1], DEFAULT_PORT))),
    };
    let a: SocketAddr = web
        .parse()
        .map_err(|e| format!("installation.web {web}: {e}"))?;
    Ok(reachable(a))
}

/// The address to ask for one the server is bound to: every interface →
/// the loopback of the same family.
fn reachable(a: SocketAddr) -> SocketAddr {
    let ip = match a.ip() {
        IpAddr::V4(v) if v.is_unspecified() => IpAddr::V4(Ipv4Addr::LOCALHOST),
        IpAddr::V6(v) if v.is_unspecified() => IpAddr::V6(Ipv6Addr::LOCALHOST),
        ip => ip,
    };
    SocketAddr::new(ip, a.port())
}

/// For connecting, and for the whole answer.
const TIMEOUT: Duration = Duration::from_secs(3);

/// The status code and body of one `GET /healthz` at `addr`.
pub fn check(addr: SocketAddr) -> Result<(u16, String), String> {
    let mut s = TcpStream::connect_timeout(&addr, TIMEOUT).map_err(|e| format!("{addr}: {e}"))?;
    s.set_read_timeout(Some(TIMEOUT))
        .map_err(|e| e.to_string())?;
    s.set_write_timeout(Some(TIMEOUT))
        .map_err(|e| e.to_string())?;
    // HTTP/1.0 with Connection: close: the server ends the answer by
    // closing, so reading to the end is all the parsing needed.
    s.write_all(b"GET /healthz HTTP/1.0\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .map_err(|e| e.to_string())?;
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&raw);
    // "HTTP/1.1 200 OK"
    let code = text
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|c| c.parse::<u16>().ok())
        .ok_or_else(|| format!("not an HTTP answer: {}", text.lines().next().unwrap_or("")))?;
    let body = text
        .split_once("\r\n\r\n")
        .map_or("", |(_, b)| b)
        .trim()
        .to_owned();
    Ok((code, body))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    /// A one-shot server answering with `reply`; returns its port.
    fn serve(reply: &'static str) -> u16 {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let (mut c, _) = l.accept().unwrap();
            let mut buf = [0_u8; 512];
            let _ = c.read(&mut buf);
            c.write_all(reply.as_bytes()).unwrap();
        });
        port
    }

    #[test]
    fn ok_stalled_and_nothing() {
        let p = serve("HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\nok");
        assert_eq!(check(lo(p)).unwrap(), (200, "ok".into()));
        let p =
            serve("HTTP/1.1 503 Service Unavailable\r\n\r\nstalled: no control second for 12 s");
        let (code, body) = check(lo(p)).unwrap();
        assert_eq!(code, 503);
        assert!(body.starts_with("stalled"));
        // Nothing listening: an error, not a hang.
        let free = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        assert!(check(lo(free)).is_err());
    }

    fn lo(p: u16) -> SocketAddr {
        SocketAddr::from(([127, 0, 0, 1], p))
    }

    /// The address costosd noted wins over the settings (8080 was taken);
    /// an unreadable note is ignored.
    #[test]
    fn the_noted_address_first() {
        let dir = std::env::temp_dir().join(format!("costos-health-note-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let note = dir.join(WEB_ADDRESS_FILE);
        std::fs::write(&note, "0.0.0.0:8083").unwrap();
        assert_eq!(address(None, &dir).unwrap(), lo(8083));
        assert_eq!(address(Some(9), &dir).unwrap(), lo(9));
        std::fs::write(&note, "half an addr").unwrap();
        assert_eq!(address(None, &dir).unwrap(), FALLBACK);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// `--port` first, then the settings (every interface → loopback, a
    /// specific address as it is, off → an error), then the default.
    #[test]
    fn where_it_asks() {
        let dir = std::env::temp_dir().join(format!("costos-health-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(address(None, &dir).unwrap(), lo(8080), "no settings yet");
        assert_eq!(address(Some(9000), &dir).unwrap(), lo(9000));

        let store = costos_config::store::Store::open(dir.join("settings"), 5).unwrap();
        let mut s = costos_config::Settings::reference();
        s.installation.web = "0.0.0.0:8181".into();
        store.save(&s, 0, "t", "", 1).unwrap();
        assert_eq!(address(None, &dir).unwrap(), lo(8181));
        s.installation.web = "192.168.1.5:8080".into();
        store.save(&s, 1, "t", "", 2).unwrap();
        assert_eq!(
            address(None, &dir).unwrap(),
            "192.168.1.5:8080".parse().unwrap()
        );
        s.installation.web = "[::]:8080".into();
        store.save(&s, 2, "t", "", 3).unwrap();
        assert_eq!(address(None, &dir).unwrap(), "[::1]:8080".parse().unwrap());
        assert_eq!(
            address(Some(9000), &dir).unwrap(),
            lo(9000),
            "--port still wins"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
