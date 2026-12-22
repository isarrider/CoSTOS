//! A small MQTT 3.1.1 client that only publishes, over TCP or TLS
//! (ARCHITECTURE 6.8). `costosd`'s MQTT thread and the settings page's
//! connection test both use it, so the test tries exactly what the daemon
//! will do.
//!
//! **Why our own** (22 Dec 2026). Until then `costosd` used the crate
//! rumqttc. Its TLS feature brings in an old `rustls-webpki` with three
//! open advisories (RUSTSEC-2026-0049, -0098, -0099), and its newest
//! release still does. CoSTOS needs five packets of the protocol: CONNECT
//! (with a last will), PUBLISH, PINGREQ and DISCONNECT, and the answers to
//! them. That is this file; TLS comes from the `rustls` the alarm mails
//! use, with `ring`, nothing else new.
//!
//! | Choice | Why |
//! |---|---|
//! | TLS on: the certificate is always checked | a switch "accept any certificate" would give the password to whoever answers; an own CA is one paste away |
//! | the public CAs (Mozilla's list, built in) **or** the pasted CA, not both | with an own CA for the broker nobody else should be able to vouch for it |
//! | QoS 0 for values, QoS 1 for the last "offline" | a lost value is replaced by the next; the goodbye has no next |
//! | blocking, with timeouts | it lives in a thread of its own; nothing in the control loop waits for it |

use std::io::{self, ErrorKind, Read, Write};
use std::net::{TcpStream, ToSocketAddrs as _};
use std::sync::Arc;
use std::time::{Duration, Instant};

use costos_config::mqtt::Mqtt;
use rustls::pki_types::pem::PemObject as _;
use rustls::pki_types::{CertificateDer, ServerName};
use rustls::{CertificateError, ClientConfig, ClientConnection, RootCertStore, StreamOwned};

/// Seconds without a word after which the broker drops us (it allows
/// 1.5 times that); a ping goes out after half of it.
pub const KEEP_ALIVE: u16 = 30;
/// A ping without an answer for this long: the connection is dead.
const PING_TIMEOUT: Duration = Duration::from_secs(10);
/// How long [`Client::poll`] waits for news from the broker.
const POLL: Duration = Duration::from_millis(20);
/// The largest packet accepted from a broker; it only ever has to send
/// 2 to 4 bytes to a client that subscribes to nothing.
const MAX_INCOMING: usize = 1024;

/// The TLS settings for a pasted CA (PEM, one or more certificates), or
/// the public CAs if it is empty.
///
/// # Errors
///
/// No certificate in the text, or one that can't be read.
pub fn tls_config(ca: &str) -> Result<Arc<ClientConfig>, String> {
    let mut roots = RootCertStore::empty();
    if ca.trim().is_empty() {
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    } else {
        for c in CertificateDer::pem_slice_iter(ca.as_bytes()) {
            let c = c.map_err(|e| format!("the CA certificate can't be read: {e}"))?;
            roots
                .add(c)
                .map_err(|e| format!("the CA certificate can't be used: {e}"))?;
        }
        if roots.is_empty() {
            return Err("the CA certificate: no -----BEGIN CERTIFICATE----- in it".into());
        }
    }
    // Deprecated for lacking post-quantum key exchange: that protects
    // recorded traffic against computers that don't exist yet, which
    // doesn't matter for temperatures. The alternative, aws-lc-rs, is a
    // large C and assembly library to cross-compile.
    #[allow(deprecated)]
    // The provider named, not the process default: nothing else in the
    // program can change it, and it can't be missing.
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let c = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(Arc::new(c))
}

/// The connection, with or without TLS.
enum Stream {
    Plain(TcpStream),
    Tls(Box<StreamOwned<ClientConnection, TcpStream>>),
}

impl Stream {
    fn socket(&self) -> &TcpStream {
        match self {
            Self::Plain(s) => s,
            Self::Tls(s) => &s.sock,
        }
    }
}

impl Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Plain(s) => s.read(buf),
            Self::Tls(s) => s.read(buf),
        }
    }
}

impl Write for Stream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Self::Plain(s) => s.write(buf),
            Self::Tls(s) => s.write(buf),
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::Plain(s) => s.flush(),
            Self::Tls(s) => s.flush(),
        }
    }
}

/// Why the TLS handshake failed, in words that say what to do.
fn tls_words(e: &io::Error, host: &str) -> String {
    let Some(e) = e.get_ref().and_then(|e| e.downcast_ref::<rustls::Error>()) else {
        return match e.kind() {
            ErrorKind::UnexpectedEof | ErrorKind::ConnectionReset => {
                "it closed the connection during the TLS handshake (is this its TLS port? usually 8883)".into()
            }
            ErrorKind::WouldBlock | ErrorKind::TimedOut => {
                "no TLS answer (is this its TLS port? usually 8883)".into()
            }
            _ => format!("TLS: {e}"),
        };
    };
    use rustls::Error as E;
    match e {
        E::InvalidCertificate(c) => match c {
            CertificateError::UnknownIssuer | CertificateError::BadSignature => {
                "its certificate isn't signed by a CA CoSTOS trusts here (an own CA? paste its certificate into the settings)".into()
            }
            CertificateError::NotValidForName | CertificateError::NotValidForNameContext { .. } => format!(
                "its certificate isn't for \"{host}\" (use the name in the certificate, or make one with this name, or IP address, as a subject alternative name)"
            ),
            CertificateError::Expired | CertificateError::ExpiredContext { .. } => {
                "its certificate has expired (or CoSTOS's clock is wrong)".into()
            }
            CertificateError::NotValidYet | CertificateError::NotValidYetContext { .. } => {
                "its certificate isn't valid yet (is CoSTOS's clock right?)".into()
            }
            c if format!("{c:?}").contains("CaUsedAsEndEntity") => {
                "it uses a CA certificate as its own (made with \"openssl req -x509\"?): make a server certificate signed by the CA".into()
            }
            c => format!("its certificate isn't valid: {c}"),
        },
        E::InvalidMessage(_) => {
            "the answer isn't TLS (is this its TLS port? usually 8883)".into()
        }
        e => format!("TLS: {e}"),
    }
}

/// Connects to the broker: every address of its name in turn, then the
/// TLS handshake if it is on.
fn open(m: &Mqtt, timeout: Duration) -> Result<Stream, String> {
    let host = m.host.trim();
    if host.is_empty() {
        return Err("no broker set".into());
    }
    let at = format!("{host}:{}", m.port);
    let addrs = (host, m.port)
        .to_socket_addrs()
        .map_err(|e| format!("{host}: {e}"))?;
    let mut last = format!("{host}: no address");
    let mut sock = None;
    for a in addrs {
        match TcpStream::connect_timeout(&a, timeout) {
            Ok(s) => {
                sock = Some(s);
                break;
            }
            Err(e) => last = format!("{at}: {e}"),
        }
    }
    let sock = sock.ok_or(last)?;
    let io = |e: io::Error| format!("{at}: {e}");
    sock.set_read_timeout(Some(timeout)).map_err(io)?;
    sock.set_write_timeout(Some(timeout)).map_err(io)?;
    // Small packets, each at once.
    sock.set_nodelay(true).map_err(io)?;
    if !m.tls {
        return Ok(Stream::Plain(sock));
    }
    let name = ServerName::try_from(host.to_owned())
        .map_err(|_| format!("{host}: not a host name or IP address"))?;
    let conn = ClientConnection::new(tls_config(&m.ca)?, name).map_err(|e| e.to_string())?;
    let mut s = StreamOwned::new(conn, sock);
    // The handshake now, so its failure is said as such.
    while s.conn.is_handshaking() {
        s.conn
            .complete_io(&mut s.sock)
            .map_err(|e| format!("{at}: {}", tls_words(&e, host)))?;
    }
    Ok(Stream::Tls(Box::new(s)))
}

/// MQTT's variable-length "remaining length".
fn remaining_length(mut n: usize, out: &mut Vec<u8>) {
    loop {
        let mut b = u8::try_from(n % 128).unwrap_or(0);
        n /= 128;
        if n > 0 {
            b |= 0x80;
        }
        out.push(b);
        if n == 0 {
            break;
        }
    }
}

/// A UTF-8 string field: 2-byte length, the bytes.
fn field(s: &str, out: &mut Vec<u8>) {
    let b = s.as_bytes();
    let n = u16::try_from(b.len()).unwrap_or(u16::MAX);
    out.extend_from_slice(&n.to_be_bytes());
    out.extend_from_slice(b.get(..usize::from(n)).unwrap_or(b));
}

/// A packet: its first byte, the length, the body.
fn packet(first: u8, body: &[u8]) -> Vec<u8> {
    let mut out = vec![first];
    remaining_length(body.len(), &mut out);
    out.extend_from_slice(body);
    out
}

/// A CONNECT packet (clean session). `will`: (topic, payload) the broker
/// publishes, retained and with QoS 1, if we vanish without a word.
#[must_use]
pub fn connect_packet(
    client_id: &str,
    user: &str,
    password: Option<&str>,
    will: Option<(&str, &str)>,
) -> Vec<u8> {
    let mut body = Vec::new();
    field("MQTT", &mut body);
    body.push(4); // protocol level 3.1.1
    let mut flags = 0x02_u8; // clean session
    if will.is_some() {
        flags |= 0x04 | 0x08 | 0x20; // will, its QoS 1, retained
    }
    if !user.is_empty() {
        flags |= 0x80;
        if password.is_some() {
            flags |= 0x40;
        }
    }
    body.push(flags);
    body.extend_from_slice(&KEEP_ALIVE.to_be_bytes());
    field(client_id, &mut body);
    if let Some((topic, payload)) = will {
        field(topic, &mut body);
        field(payload, &mut body);
    }
    if !user.is_empty() {
        field(user, &mut body);
        if let Some(p) = password {
            field(p, &mut body);
        }
    }
    packet(0x10, &body)
}

/// What a CONNACK return code means, in words.
#[must_use]
pub fn connack_words(code: u8) -> &'static str {
    match code {
        0 => "accepted",
        1 => "refused: the broker doesn't speak MQTT 3.1.1",
        2 => "refused: the client id is not allowed (change it, or another device uses it)",
        3 => "refused: the broker is unavailable",
        4 => "refused: wrong user name or password",
        5 => "refused: not authorized (the user may not connect)",
        _ => "refused: an unknown reason",
    }
}

/// The first whole packet in `buf`: (first byte, body, bytes it takes).
/// `Ok(None)`: not all there yet.
fn parse(buf: &[u8]) -> io::Result<Option<(u8, &[u8], usize)>> {
    let bad = |m: &str| Err(io::Error::new(ErrorKind::InvalidData, m.to_owned()));
    let Some((&first, rest)) = buf.split_first() else {
        return Ok(None);
    };
    let (mut len, mut used) = (0_usize, 1_usize);
    for (i, b) in rest.iter().enumerate() {
        if i >= 4 {
            return bad("the broker sent a broken packet");
        }
        let part = usize::from(b & 0x7f) << (7_usize.saturating_mul(i));
        len = len.saturating_add(part);
        used = used.saturating_add(1);
        if b & 0x80 == 0 {
            if len > MAX_INCOMING {
                return bad("the broker sent an unexpectedly large packet");
            }
            let end = used.saturating_add(len);
            return Ok(buf.get(used..end).map(|body| (first, body, end)));
        }
    }
    if rest.len() >= 4 {
        return bad("the broker sent a broken packet");
    }
    Ok(None)
}

/// A connection the broker has accepted.
pub struct Client {
    stream: Stream,
    /// Bytes received, not yet a whole packet.
    incoming: Vec<u8>,
    /// The last ping (or the connect).
    last_ping: Instant,
    /// It hasn't been answered yet.
    waiting: bool,
}

impl Client {
    /// Connects and logs in as `client_id`, leaving `will` with the
    /// broker. Takes at most about three times `timeout`.
    ///
    /// # Errors
    ///
    /// Not reachable, the certificate isn't right, or refused; the words
    /// say which, starting with `host:port`.
    pub fn connect(
        m: &Mqtt,
        client_id: &str,
        password: Option<&str>,
        will: Option<(&str, &str)>,
        timeout: Duration,
    ) -> Result<Self, String> {
        let at = format!("{}:{}", m.host.trim(), m.port);
        let hint = if m.tls {
            "is it an MQTT broker?"
        } else {
            "is it an MQTT broker, and not its TLS port?"
        };
        let mut c = Self {
            stream: open(m, timeout)?,
            incoming: Vec::new(),
            last_ping: Instant::now(),
            waiting: false,
        };
        c.send(&connect_packet(client_id, &m.user, password, will))
            .map_err(|e| format!("{at}: sending: {e}"))?;
        let (first, body) = c
            .next_packet(timeout)
            .map_err(|e| format!("{at}: {e} ({hint})"))?
            .ok_or_else(|| format!("{at}: no answer from the broker ({hint})"))?;
        if first != 0x20 || body.len() != 2 {
            return Err(format!("{at}: the answer is not MQTT ({hint})"));
        }
        match body.get(1).copied().unwrap_or(0xff) {
            0 => {
                c.stream
                    .socket()
                    .set_read_timeout(Some(POLL))
                    .map_err(|e| format!("{at}: {e}"))?;
                Ok(c)
            }
            code => Err(format!("{at} {}", connack_words(code))),
        }
    }

    fn send(&mut self, p: &[u8]) -> io::Result<()> {
        self.stream.write_all(p)?;
        self.stream.flush()
    }

    /// The next packet from the broker within `wait`; `None` if none came.
    fn next_packet(&mut self, wait: Duration) -> io::Result<Option<(u8, Vec<u8>)>> {
        let t0 = Instant::now();
        loop {
            if let Some((first, body, used)) = parse(&self.incoming)? {
                let body = body.to_vec();
                self.incoming.drain(..used);
                return Ok(Some((first, body)));
            }
            let mut buf = [0_u8; 256];
            match self.stream.read(&mut buf) {
                Ok(0) => {
                    return Err(io::Error::new(
                        ErrorKind::UnexpectedEof,
                        "the broker closed the connection",
                    ));
                }
                Ok(n) => self.incoming.extend_from_slice(buf.get(..n).unwrap_or(&[])),
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
            if self.incoming.is_empty() && t0.elapsed() >= wait {
                return Ok(None);
            }
            // Half a packet that never gets finished.
            if t0.elapsed() >= wait.saturating_add(PING_TIMEOUT) {
                return Err(io::Error::new(
                    ErrorKind::TimedOut,
                    "the broker stopped in the middle of a packet",
                ));
            }
        }
    }

    /// Publishes one retained message, QoS 0.
    ///
    /// # Errors
    ///
    /// The connection is lost.
    pub fn publish(&mut self, topic: &str, payload: &str) -> io::Result<()> {
        let mut body = Vec::with_capacity(payload.len().saturating_add(64));
        field(topic, &mut body);
        body.extend_from_slice(payload.as_bytes());
        self.send(&packet(0x31, &body))
    }

    /// Once a second: takes what the broker sent and keeps the connection
    /// alive.
    ///
    /// # Errors
    ///
    /// The connection is lost: closed, broken, or no answer to a ping.
    pub fn poll(&mut self) -> io::Result<()> {
        while let Some((first, _)) = self.next_packet(Duration::ZERO)? {
            // PINGRESP; nothing else is expected, and whatever else comes
            // is ignored.
            if first == 0xd0 {
                self.waiting = false;
            }
        }
        let since = self.last_ping.elapsed();
        if self.waiting && since >= PING_TIMEOUT {
            return Err(io::Error::new(
                ErrorKind::TimedOut,
                "the broker doesn't answer",
            ));
        }
        // At a fixed pace, also while values go out every second: sending
        // works for minutes into a dead connection, only an answer shows
        // that somebody is there.
        if !self.waiting && since >= Duration::from_secs(u64::from(KEEP_ALIVE) / 2) {
            self.send(&[0xc0, 0])?;
            self.last_ping = Instant::now();
            self.waiting = true;
        }
        Ok(())
    }

    /// The last message, QoS 1: waits until the broker has it (at most
    /// `wait`), then says goodbye, so the broker doesn't send the will.
    pub fn close(mut self, last: Option<(&str, &str)>, wait: Duration) {
        if let Some((topic, payload)) = last {
            let mut body = Vec::new();
            field(topic, &mut body);
            body.extend_from_slice(&1_u16.to_be_bytes());
            body.extend_from_slice(payload.as_bytes());
            if self.send(&packet(0x33, &body)).is_ok() {
                let t0 = Instant::now();
                while t0.elapsed() < wait {
                    match self.next_packet(POLL) {
                        Ok(Some((0x40, _))) | Err(_) => break,
                        Ok(_) => {}
                    }
                }
            }
        }
        let _ = self.send(&[0xe0, 0]);
        if let Stream::Tls(s) = &mut self.stream {
            s.conn.send_close_notify();
            let _ = s.flush();
        }
        let _ = self.stream.socket().shutdown(std::net::Shutdown::Both);
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    fn cfg(port: u16) -> Mqtt {
        Mqtt {
            enabled: true,
            host: "127.0.0.1".into(),
            port,
            ..Mqtt::default()
        }
    }

    const T: Duration = Duration::from_secs(5);

    /// The CONNECT packet byte by byte, from the MQTT 3.1.1 standard
    /// (3.1): with a will, a user and a password, and the shortest one.
    #[test]
    fn connect_bytes() {
        let p = connect_packet("c", "u", Some("p"), Some(("t", "off")));
        let mut want = vec![0x10, 0, 0, 4];
        want.extend(b"MQTT");
        want.extend([4, 0x02 | 0x04 | 0x08 | 0x20 | 0x80 | 0x40, 0, 30]);
        for f in ["c", "t", "off", "u", "p"] {
            want.extend([0, u8::try_from(f.len()).unwrap()]);
            want.extend(f.as_bytes());
        }
        want[1] = u8::try_from(want.len() - 2).unwrap();
        assert_eq!(p, want);
        let p = connect_packet("c", "", Some("ignored"), None);
        assert_eq!(p, [0x10, 13, 0, 4, 77, 81, 84, 84, 4, 2, 0, 30, 0, 1, 99]);
        // Over 127 bytes the length takes two.
        let p = connect_packet("c", "u", Some(&"x".repeat(200)), None);
        assert!(p[1] & 0x80 != 0);
        assert_eq!(
            usize::from(p[1] & 0x7f) + 128 * usize::from(p[2]),
            p.len() - 3
        );
    }

    /// The reader: nothing, half a packet, one and a half, and the
    /// broken lengths a stranger could send.
    #[test]
    fn parses_packets() {
        assert_eq!(parse(&[]).unwrap(), None);
        for n in 1..4 {
            assert_eq!(parse(&[0x20, 2, 0, 0][..n]).unwrap(), None, "{n} bytes");
        }
        assert_eq!(
            parse(&[0x20, 2, 0, 5, 0xd0]).unwrap(),
            Some((0x20, &[0, 5][..], 4))
        );
        assert_eq!(parse(&[0xd0, 0]).unwrap(), Some((0xd0, &[][..], 2)));
        let mut long = vec![0x30, 0x80 | 72, 1];
        long.extend([7; 200]);
        assert_eq!(parse(&long).unwrap().unwrap().2, 203);
        assert!(
            parse(&[0x30, 0xff, 0xff, 0xff, 0xff]).is_err(),
            "length without end"
        );
        assert!(parse(&[0x30, 0xff, 0x7f]).is_err(), "16 kB announced");
        assert_eq!(parse(&[0x30, 0xff, 0xff]).unwrap(), None);
    }

    /// A broker's side of the conversation, scripted: `answer` gets each
    /// connection.
    fn serve(answer: impl Fn(TcpStream) + Send + 'static) -> u16 {
        // Every address, for the test that comes in as 127.0.0.2.
        let l = TcpListener::bind("0.0.0.0:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for c in l.incoming().flatten() {
                answer(c);
            }
        });
        port
    }

    fn err(m: &Mqtt) -> String {
        match Client::connect(m, "c", None, None, Duration::from_millis(400)) {
            Ok(_) => panic!("connected"),
            Err(e) => e,
        }
    }

    /// Strange answers end in words, never in a hang or a panic.
    #[test]
    fn strangers_on_the_port() {
        let say = |bytes: &'static [u8]| {
            serve(move |mut c| {
                let mut b = [0; 256];
                let _ = c.read(&mut b);
                let _ = c.write_all(bytes);
                std::thread::sleep(Duration::from_millis(600));
            })
        };
        let e = err(&cfg(say(b"HTTP/1.1 400 Bad Request\r\n\r\n")));
        assert!(e.contains("MQTT broker"), "{e}");
        let e = err(&cfg(say(&[0x20, 2, 0, 5])));
        assert!(e.contains("not authorized"), "{e}");
        let e = err(&cfg(say(&[])));
        assert!(e.contains("no answer"), "{e}");
        let e = err(&cfg(serve(drop)));
        assert!(e.contains("closed") || e.contains("reset"), "{e}");
        let m = Mqtt {
            tls: true,
            ..cfg(say(b"plain text, not TLS"))
        };
        assert!(err(&m).contains("isn't TLS"), "{}", err(&m));
        let m = Mqtt {
            tls: true,
            ..cfg(say(&[]))
        };
        assert!(err(&m).contains("no TLS answer"), "{}", err(&m));
        assert!(
            err(&Mqtt {
                host: " ".into(),
                ..cfg(1)
            })
            .contains("no broker")
        );
    }

    /// A broker that stops answering pings is noticed although sending
    /// still works.
    #[test]
    fn a_silent_broker_is_noticed() {
        let port = serve(|mut c| {
            let mut b = [0; 256];
            let _ = c.read(&mut b);
            let _ = c.write_all(&[0x20, 2, 0, 0]);
            // Pings are read and answered once, then never again.
            let mut answered = false;
            while let Ok(n) = c.read(&mut b) {
                if n == 0 {
                    return;
                }
                if b[..n].contains(&0xc0) && !answered {
                    let _ = c.write_all(&[0xd0, 0]);
                    answered = true;
                }
            }
        });
        let mut c = Client::connect(&cfg(port), "c", None, None, T).unwrap();
        let ago = |s: u64| Instant::now().checked_sub(Duration::from_secs(s)).unwrap();
        c.poll().unwrap();
        assert!(!c.waiting, "no ping yet");
        c.last_ping = ago(15);
        c.poll().unwrap();
        assert!(c.waiting);
        std::thread::sleep(Duration::from_millis(100));
        c.poll().unwrap();
        assert!(!c.waiting, "answered");
        c.last_ping = ago(15);
        c.poll().unwrap();
        c.last_ping = ago(9);
        c.poll().unwrap();
        c.last_ping = ago(10);
        assert!(c.publish("t", "x").is_ok(), "sending still works");
        assert!(c.poll().unwrap_err().to_string().contains("doesn't answer"));
    }

    // --- TLS, with certificates made on the spot ----------------------------

    /// Runs openssl in `dir`; the certificates are made fresh, so no key
    /// is in the repository.
    fn openssl(dir: &Path, args: &str) {
        let out = Command::new("openssl")
            .args(args.split(' '))
            .current_dir(dir)
            .output()
            .expect("the TLS tests need the openssl command");
        assert!(
            out.status.success(),
            "openssl {args}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    /// `ca.crt`, and `srv.crt` for localhost and 127.0.0.1 signed by it.
    fn certificates(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("costos-mqtt-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let ec = "-newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes";
        openssl(
            &d,
            &format!("req -x509 {ec} -keyout ca.key -out ca.crt -days 30 -subj /CN=test-ca"),
        );
        openssl(
            &d,
            &format!("req {ec} -keyout srv.key -out srv.csr -subj /CN=localhost"),
        );
        std::fs::write(d.join("ext"), "subjectAltName=DNS:localhost,IP:127.0.0.1\n").unwrap();
        openssl(
            &d,
            "x509 -req -in srv.csr -CA ca.crt -CAkey ca.key -CAcreateserial -out srv.crt -days 30 -extfile ext",
        );
        d
    }

    /// A TLS broker with `cert` and `key` that accepts every login, then
    /// reads until the end; returns its port and what arrived.
    fn tls_broker(dir: &Path, cert: &str, key: &str) -> (u16, Arc<std::sync::Mutex<Vec<u8>>>) {
        use rustls::pki_types::PrivateKeyDer;
        let certs: Vec<_> = CertificateDer::pem_file_iter(dir.join(cert))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        let key = PrivateKeyDer::from_pem_file(dir.join(key)).unwrap();
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let sc = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(certs, key)
            .unwrap();
        let sc = Arc::new(sc);
        let got = Arc::new(std::sync::Mutex::new(Vec::new()));
        let g = Arc::clone(&got);
        let port = serve(move |c| {
            let conn = rustls::ServerConnection::new(Arc::clone(&sc)).unwrap();
            let mut s = StreamOwned::new(conn, c);
            let mut b = [0; 512];
            let Ok(n) = s.read(&mut b) else { return };
            g.lock().unwrap().extend_from_slice(&b[..n]);
            let _ = s.write_all(&[0x20, 2, 0, 0]);
            while let Ok(n) = s.read(&mut b) {
                if n == 0 {
                    return;
                }
                g.lock().unwrap().extend_from_slice(&b[..n]);
                if b[0] == 0x33 {
                    let _ = s.write_all(&[0x40, 2, 0, 1]);
                }
            }
        });
        (port, got)
    }

    /// The whole way with an own CA: login, a value, the goodbye. By IP
    /// address and by name.
    #[test]
    fn tls_with_an_own_ca() {
        let d = certificates("ok");
        let ca = std::fs::read_to_string(d.join("ca.crt")).unwrap();
        let (port, got) = tls_broker(&d, "srv.crt", "srv.key");
        for host in ["127.0.0.1", "localhost"] {
            got.lock().unwrap().clear();
            let m = Mqtt {
                tls: true,
                ca: ca.clone(),
                host: host.into(),
                ..cfg(port)
            };
            let mut c = Client::connect(&m, "c", None, None, T).unwrap();
            c.poll().unwrap();
            c.publish("t", "42").unwrap();
            c.close(Some(("s", "offline")), T);
            let want = b"\x31\x05\x00\x01t42\x33\x0c\x00\x01s\x00\x01offline\xe0\x00";
            let t0 = Instant::now();
            while !got.lock().unwrap().ends_with(want) && t0.elapsed() < T {
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(
                got.lock().unwrap().ends_with(want),
                "{host}: {:?}",
                got.lock().unwrap()
            );
        }
        std::fs::remove_dir_all(d).unwrap();
    }

    /// Every wrong certificate is refused, in words that say what to do,
    /// and the login never leaves.
    #[test]
    fn tls_refuses_and_says_why() {
        let d = certificates("bad");
        let other = certificates("other");
        let read = |p: PathBuf| std::fs::read_to_string(p).unwrap();
        let ca = read(d.join("ca.crt"));
        let (port, got) = tls_broker(&d, "srv.crt", "srv.key");
        let own = Mqtt {
            tls: true,
            ca: ca.clone(),
            user: "alex".into(),
            ..cfg(port)
        };
        // The public CAs, and somebody else's CA of the same name.
        let e = err(&Mqtt {
            ca: String::new(),
            ..own.clone()
        });
        assert!(e.contains("isn't signed by a CA"), "{e}");
        let e = err(&Mqtt {
            ca: read(other.join("ca.crt")),
            ..own.clone()
        });
        assert!(e.contains("isn't signed by a CA"), "{e}");
        // Another name for the same machine.
        let e = err(&Mqtt {
            host: "127.0.0.2".into(),
            ..own.clone()
        });
        assert!(e.contains("isn't for \"127.0.0.2\""), "{e}");
        // Expired, and the CA used as the broker's own certificate.
        // An expired one. `x509 -days -1` no longer works: newer OpenSSL
        // (CI's) refuses an end before the start. `openssl ca` takes both
        // dates and every version knows it, for a small configuration.
        std::fs::write(d.join("index"), "").unwrap();
        std::fs::write(d.join("serial"), "01\n").unwrap();
        std::fs::write(
            d.join("ca.cnf"),
            "[ca]\ndefault_ca=c\n[c]\ndatabase=index\nserial=serial\nnew_certs_dir=.\n\
             default_md=sha256\npolicy=p\n[p]\ncommonName=supplied\n",
        )
        .unwrap();
        openssl(
            &d,
            "ca -batch -config ca.cnf -cert ca.crt -keyfile ca.key -in srv.csr \
             -out old.crt -notext -startdate 200101000000Z -enddate 200102000000Z -extfile ext",
        );
        let (p2, _) = tls_broker(&d, "old.crt", "srv.key");
        let e = err(&Mqtt {
            port: p2,
            ..own.clone()
        });
        assert!(e.contains("expired"), "{e}");
        let (p3, _) = tls_broker(&d, "ca.crt", "ca.key");
        let e = err(&Mqtt {
            port: p3,
            ..own.clone()
        });
        assert!(e.contains("uses a CA certificate as its own"), "{e}");
        assert!(got.lock().unwrap().is_empty(), "no login was sent");
        // Not TLS on our side: the broker's port says something else.
        let e = err(&Mqtt { tls: false, ..own });
        assert!(e.contains("TLS port"), "{e}");
        for x in [d, other] {
            std::fs::remove_dir_all(x).unwrap();
        }
    }

    #[test]
    fn ca_texts() {
        assert!(tls_config("").is_ok() && tls_config(" \n").is_ok());
        assert!(
            tls_config("hello")
                .unwrap_err()
                .contains("BEGIN CERTIFICATE")
        );
        let broken = "-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n";
        assert!(tls_config(broken).unwrap_err().contains("can't be used"));
    }
}
