//! `costos-bringup health`: asks the running costosd whether its control
//! loop runs, for Docker's `HEALTHCHECK` (the image has no shell, curl or
//! wget: it is built `FROM scratch`).
//!
//! One `GET /healthz` to `127.0.0.1:PORT` (default 8080) over a plain
//! socket, with 3 s for connecting and for the answer; exit code 0 for
//! HTTP 200, 1 for anything else (503 `starting` / `stalled`, no answer,
//! refused). The answer's body is printed, so `docker inspect` shows why.
//!
//! | `/healthz` says | When | Docker shows |
//! |---|---|---|
//! | 200 `ok` | control seconds arrive | `healthy` |
//! | 503 `starting` | before the first (the HAT's self-test, about 20 s) | `starting` (within the start period) |
//! | 503 `stalled: …` | none for 10 s: the loop or its backend hangs | `unhealthy` after 3 failed checks |
//! | no answer | costosd isn't running or the web interface is off | `unhealthy` |
//!
//! Docker itself doesn't restart an unhealthy container; the state is for
//! `docker ps`, monitors (Uptime Kuma …) and a watchdog container if one
//! is wanted. The process exiting is what `--restart unless-stopped`
//! catches.

use std::io::{Read as _, Write as _};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

/// The port of the web interface when none is given.
pub const DEFAULT_PORT: u16 = 8080;

/// For connecting, and for the whole answer.
const TIMEOUT: Duration = Duration::from_secs(3);

/// The status code and body of one `GET /healthz` on `127.0.0.1:port`.
pub fn check(port: u16) -> Result<(u16, String), String> {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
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
        assert_eq!(check(p).unwrap(), (200, "ok".into()));
        let p =
            serve("HTTP/1.1 503 Service Unavailable\r\n\r\nstalled: no control second for 12 s");
        let (code, body) = check(p).unwrap();
        assert_eq!(code, 503);
        assert!(body.starts_with("stalled"));
        // Nothing listening: an error, not a hang.
        let free = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        assert!(check(free).is_err());
    }
}
