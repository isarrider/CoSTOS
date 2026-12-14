//! Users, login and sessions (ARCHITECTURE 7.5).
//!
//! The status pages (overview, history, events) are public and read-only;
//! anything that changes something needs a logged-in user. One role
//! (admin); several users, so the log says who changed what.
//!
//! | Part | How | Why |
//! |---|---|---|
//! | Users | `users.json` in the state directory: name, Argon2id hash (PHC string), when created; written atomically | survives restarts and updates; the hash can't be turned back into the password |
//! | Hashing | Argon2id with the crate's defaults (19 MiB, 2 passes): some 20–60 ms here, a few hundred on a Pi 5, done outside the lock and off the async threads | slow on purpose, so a stolen file or a guessing script gets few tries a second |
//! | First user | with no users the start makes a one-time **setup code** (logged); `/setup` creates the first user only with it | whoever reaches the page first can't take the controller over: the code is only in the log of the device |
//! | Lost password | delete `users.json` (in Docker: in the volume), restart: a new setup code is logged | no command line needed, and only someone with access to the device can do it |
//! | Damaged `users.json` | renamed to `users.json.damaged`, then as without users (setup code) | the interface doesn't lock everyone out, and the file is kept to look at |
//! | Sessions | a random 256-bit token in a cookie (`HttpOnly`, `SameSite=Strict`, `Path=/`), kept in memory, ended after 30 days without use, at logout, when the user is removed, and by a restart | nothing secret on the card; a stolen cookie works only until then |
//! | CSRF | every session has its own random form token; every form carries it and every POST is refused without the right one | `SameSite=Strict` already stops other sites' forms; the token is the second lock |
//! | Guessing | per client address: from the 5th wrong password in a row, locked for 1 min, doubling each time up to 1 h; a success clears it. An unknown user name costs the same time as a wrong password | a script gets a handful of tries an hour; user names can't be found out by timing |
//! | Rules | names 1–32 of `A–Z a–z 0–9 . _ -`; passwords at least 8 characters; the last user can't be removed, nobody removes themselves | there is always a way in |
//!
//! Nothing here touches the control: logging in or out never changes what
//! the pumps do.

use std::collections::HashMap;
use std::fmt;
use std::fs::{self, File};
use std::io::{self, Write as _};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use argon2::{Argon2, PasswordHasher as _, PasswordVerifier as _};
use serde::{Deserialize, Serialize};

/// Sessions end after this long without a request.
pub const SESSION_IDLE: Duration = Duration::from_secs(30 * 24 * 3600);

/// Wrong passwords in a row (per client address) before the lock.
const FREE_TRIES: u32 = 5;

/// The first lock; it doubles with every further wrong password.
const FIRST_LOCK: Duration = Duration::from_secs(60);

/// The longest lock.
const MAX_LOCK: Duration = Duration::from_secs(3600);

/// The shortest password.
pub const MIN_PASSWORD: usize = 8;

/// The users file in the state directory.
pub const USERS_FILE: &str = "users.json";

/// One user.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct User {
    /// Login name.
    pub name: String,
    /// Argon2id hash as a PHC string (`$argon2id$v=19$m=…$salt$hash`).
    pub hash: String,
    /// When the user was made, Unix seconds.
    pub created: u64,
}

/// The users file.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct UsersFile {
    users: Vec<User>,
}

/// A logged-in browser.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Session {
    /// Who.
    pub user: String,
    /// The form token every POST of this session must carry.
    pub csrf: String,
}

/// Why something was refused, in words for the page.
#[derive(Debug, PartialEq, Eq)]
pub enum AuthError {
    /// Wrong name or password (never says which).
    Wrong,
    /// Too many wrong passwords from this address: try again in this long.
    Locked(Duration),
    /// The setup code is wrong, or there already are users.
    Setup,
    /// A rule was broken (name, password length, last user …).
    Rule(String),
    /// The file couldn't be written.
    Io(String),
}

impl fmt::Display for AuthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Wrong => write!(f, "wrong name or password"),
            Self::Locked(d) => write!(
                f,
                "too many wrong passwords: try again in {} min",
                d.as_secs().div_ceil(60).max(1)
            ),
            Self::Setup => write!(f, "wrong setup code"),
            Self::Rule(r) => write!(f, "{r}"),
            Self::Io(e) => write!(f, "couldn't save the users: {e}"),
        }
    }
}

/// Wrong passwords from one address.
#[derive(Clone, Copy, Debug)]
struct Failures {
    /// In a row.
    count: u32,
    /// Locked until then.
    until: Option<Instant>,
}

/// Everything behind the lock.
#[derive(Debug, Default)]
struct Inner {
    users: Vec<User>,
    /// Token → session and its last use.
    sessions: HashMap<String, (Session, Instant)>,
    /// While there are no users: the code `/setup` asks for.
    setup_code: Option<String>,
    failures: HashMap<IpAddr, Failures>,
}

/// Users, sessions and the guessing guard.
#[derive(Debug)]
pub struct Auth {
    /// `users.json`; `None` keeps users in memory only (tests, and a
    /// web interface started without a state directory).
    path: Option<PathBuf>,
    inner: Mutex<Inner>,
    /// A hash to verify against for unknown names, so they take as long
    /// as wrong passwords.
    dummy_hash: String,
}

/// `n` random bytes as lowercase hex.
fn random_hex(n: usize) -> String {
    let mut buf = vec![0_u8; n];
    // The OS random source failing is beyond recovery for a login; a
    // token of zeros would be guessable, so refuse loudly instead.
    #[allow(clippy::expect_used)]
    getrandom::fill(&mut buf).expect("the operating system's random source failed");
    buf.iter()
        .fold(String::with_capacity(n.saturating_mul(2)), |mut s, b| {
            use std::fmt::Write as _;
            let _ = write!(s, "{b:02x}");
            s
        })
}

/// A setup code people can type: `xxxx-xxxx-xxxx` from 0–9 a–z without
/// the look-alikes (0/o, 1/l), about 60 bits.
fn setup_code() -> String {
    const ALPHABET: &[u8] = b"23456789abcdefghijkmnpqrstuvwxyz";
    let mut buf = [0_u8; 12];
    #[allow(clippy::expect_used)] // as in `random_hex`
    getrandom::fill(&mut buf).expect("the operating system's random source failed");
    let mut out = String::with_capacity(14);
    for (i, b) in buf.iter().enumerate() {
        if i > 0 && i % 4 == 0 {
            out.push('-');
        }
        // 32 letters: the low 5 bits pick one evenly.
        let c = ALPHABET.get(usize::from(b & 31)).copied().unwrap_or(b'x');
        out.push(char::from(c));
    }
    out
}

/// Argon2id hash of `password`, as a PHC string.
fn hash(password: &str) -> Result<String, AuthError> {
    Argon2::default()
        .hash_password(password.as_bytes())
        .map(|h| h.to_string())
        .map_err(|e| AuthError::Io(format!("hashing: {e}")))
}

/// Whether `password` matches the PHC string `hash`.
fn verify(password: &str, hash: &str) -> bool {
    Argon2::default()
        .verify_password(password.as_bytes(), hash)
        .is_ok()
}

/// The name rule (module docs).
fn check_name(name: &str) -> Result<(), AuthError> {
    let ok = !name.is_empty()
        && name.len() <= 32
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    if ok {
        Ok(())
    } else {
        Err(AuthError::Rule(
            "a name is 1 to 32 letters, digits, dots, dashes or underscores".into(),
        ))
    }
}

/// The password rule (module docs).
fn check_password(password: &str) -> Result<(), AuthError> {
    if password.chars().count() >= MIN_PASSWORD {
        Ok(())
    } else {
        Err(AuthError::Rule(format!(
            "a password has at least {MIN_PASSWORD} characters"
        )))
    }
}

/// Unix seconds now.
fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

impl Auth {
    /// Reads `users.json` in `state_dir`. Without users there is a setup
    /// code ([`Self::setup_code`]); the caller logs it. A damaged file is
    /// renamed (module docs); the second value says so, for the log.
    pub fn open(state_dir: &Path) -> io::Result<(Self, Option<String>)> {
        let path = state_dir.join(USERS_FILE);
        let mut note = None;
        let users = match fs::read_to_string(&path) {
            Ok(text) => match serde_json::from_str::<UsersFile>(&text) {
                Ok(f) => f.users,
                Err(e) => {
                    let damaged = path.with_extension("json.damaged");
                    fs::rename(&path, &damaged)?;
                    note = Some(format!(
                        "{} is damaged ({e}); moved to {}, a new first user can be made",
                        path.display(),
                        damaged.display()
                    ));
                    Vec::new()
                }
            },
            Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(e),
        };
        Ok((Self::with_users(Some(path), users), note))
    }

    /// Users in memory only (tests; no state directory).
    #[must_use]
    pub fn in_memory() -> Self {
        Self::with_users(None, Vec::new())
    }

    fn with_users(path: Option<PathBuf>, users: Vec<User>) -> Self {
        let setup_code = users.is_empty().then(setup_code);
        Self {
            path,
            inner: Mutex::new(Inner {
                users,
                setup_code,
                ..Inner::default()
            }),
            // Any valid hash will do; its password is never used.
            dummy_hash: hash(&random_hex(16)).unwrap_or_default(),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        // A panic while holding the lock leaves valid maps behind.
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The setup code, while there are no users.
    #[must_use]
    pub fn setup_code(&self) -> Option<String> {
        self.lock().setup_code.clone()
    }

    /// Whether there are no users yet (the pages offer `/setup`).
    #[must_use]
    pub fn needs_setup(&self) -> bool {
        self.lock().users.is_empty()
    }

    /// Replaces every user with those of a backup (`users.json` as it
    /// was): saved, every session ends (everyone logs in again, with the
    /// old passwords), the setup code goes.
    ///
    /// # Errors
    ///
    /// Not a users file, no users in it, the file not written.
    pub fn replace_users(&self, file: &serde_json::Value) -> Result<usize, AuthError> {
        let f: UsersFile = serde_json::from_value(file.clone())
            .map_err(|e| AuthError::Rule(format!("the backup's users: {e}")))?;
        if f.users.is_empty() {
            return Err(AuthError::Rule("the backup has no users".into()));
        }
        self.save(&f.users)?;
        let n = f.users.len();
        let mut g = self.lock();
        g.users = f.users;
        g.sessions.clear();
        g.setup_code = None;
        Ok(n)
    }

    /// The user names, in the order they were made.
    #[must_use]
    pub fn user_names(&self) -> Vec<String> {
        self.lock().users.iter().map(|u| u.name.clone()).collect()
    }

    /// Writes the users (atomically: temporary file, flush, rename).
    fn save(&self, users: &[User]) -> Result<(), AuthError> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let io_err = |e: io::Error| AuthError::Io(e.to_string());
        let mut text = serde_json::to_string_pretty(&UsersFile {
            users: users.to_vec(),
        })
        .map_err(|e| AuthError::Io(e.to_string()))?;
        text.push('\n');
        let tmp = path.with_extension("json.tmp");
        {
            let mut f = File::create(&tmp).map_err(io_err)?;
            f.write_all(text.as_bytes()).map_err(io_err)?;
            f.sync_all().map_err(io_err)?;
        }
        fs::rename(&tmp, path).map_err(io_err)
    }

    /// A new session for `user`; returns its cookie token.
    fn new_session(&self, user: &str) -> String {
        let token = random_hex(32);
        let s = Session {
            user: user.to_owned(),
            csrf: random_hex(16),
        };
        self.lock()
            .sessions
            .insert(token.clone(), (s, Instant::now()));
        token
    }

    /// Makes the first user with the setup code, logs them in; returns the
    /// session token.
    pub fn setup(&self, code: &str, name: &str, password: &str) -> Result<String, AuthError> {
        check_name(name)?;
        check_password(password)?;
        {
            let inner = self.lock();
            let ok = inner.users.is_empty()
                && inner
                    .setup_code
                    .as_deref()
                    .is_some_and(|c| c.eq_ignore_ascii_case(code.trim()));
            if !ok {
                return Err(AuthError::Setup);
            }
        }
        let user = User {
            name: name.to_owned(),
            hash: hash(password)?,
            created: unix_now(),
        };
        {
            let mut inner = self.lock();
            // Someone else may have finished the setup meanwhile.
            if !inner.users.is_empty() {
                return Err(AuthError::Setup);
            }
            self.save(std::slice::from_ref(&user))?;
            inner.users.push(user);
            inner.setup_code = None;
        }
        Ok(self.new_session(name))
    }

    /// Checks name and password from `ip`; returns a session token.
    pub fn login(&self, ip: IpAddr, name: &str, password: &str) -> Result<String, AuthError> {
        let stored = {
            let inner = self.lock();
            if let Some(until) = inner.failures.get(&ip).and_then(|f| f.until) {
                let now = Instant::now();
                if until > now {
                    return Err(AuthError::Locked(until.saturating_duration_since(now)));
                }
            }
            inner
                .users
                .iter()
                .find(|u| u.name == name)
                .map(|u| u.hash.clone())
        };
        // Hashing outside the lock; an unknown name is verified against the
        // dummy hash, so it takes as long as a wrong password.
        let ok = match &stored {
            Some(h) => verify(password, h),
            None => {
                let _ = verify(password, &self.dummy_hash);
                false
            }
        };
        let mut inner = self.lock();
        if ok {
            inner.failures.remove(&ip);
            drop(inner);
            return Ok(self.new_session(name));
        }
        let f = inner.failures.entry(ip).or_insert(Failures {
            count: 0,
            until: None,
        });
        f.count = f.count.saturating_add(1);
        if f.count >= FREE_TRIES {
            // 1 min at the 5th, doubling after, at most an hour.
            let doublings = f.count.saturating_sub(FREE_TRIES).min(10);
            let lock = FIRST_LOCK.saturating_mul(1_u32 << doublings).min(MAX_LOCK);
            f.until = Some(
                Instant::now()
                    .checked_add(lock)
                    .unwrap_or_else(Instant::now),
            );
            return Err(AuthError::Locked(lock));
        }
        Err(AuthError::Wrong)
    }

    /// The session for a cookie token, if it is alive (and marks it used).
    #[must_use]
    pub fn session(&self, token: &str) -> Option<Session> {
        let mut inner = self.lock();
        let now = Instant::now();
        // Drop sessions idle too long, of users that are gone, … lazily.
        let alive = match inner.sessions.get_mut(token) {
            Some((_, last)) if now.saturating_duration_since(*last) < SESSION_IDLE => {
                *last = now;
                true
            }
            _ => false,
        };
        if !alive {
            inner.sessions.remove(token);
            return None;
        }
        inner.sessions.get(token).map(|(s, _)| s.clone())
    }

    /// Ends a session.
    pub fn logout(&self, token: &str) {
        self.lock().sessions.remove(token);
    }

    /// Adds a user (by a logged-in user).
    pub fn add_user(&self, name: &str, password: &str) -> Result<(), AuthError> {
        check_name(name)?;
        check_password(password)?;
        if self.lock().users.iter().any(|u| u.name == name) {
            return Err(AuthError::Rule(format!("{name} exists already")));
        }
        let user = User {
            name: name.to_owned(),
            hash: hash(password)?,
            created: unix_now(),
        };
        let mut inner = self.lock();
        if inner.users.iter().any(|u| u.name == name) {
            return Err(AuthError::Rule(format!("{name} exists already")));
        }
        let mut users = inner.users.clone();
        users.push(user);
        self.save(&users)?;
        inner.users = users;
        Ok(())
    }

    /// Removes a user (not oneself, not the last one) and ends their
    /// sessions.
    pub fn remove_user(&self, by: &str, name: &str) -> Result<(), AuthError> {
        if by == name {
            return Err(AuthError::Rule("you can't remove yourself".into()));
        }
        let mut inner = self.lock();
        if !inner.users.iter().any(|u| u.name == name) {
            return Err(AuthError::Rule(format!("there is no user {name}")));
        }
        if inner.users.len() <= 1 {
            return Err(AuthError::Rule("the last user can't be removed".into()));
        }
        let users: Vec<User> = inner
            .users
            .iter()
            .filter(|u| u.name != name)
            .cloned()
            .collect();
        self.save(&users)?;
        inner.users = users;
        inner.sessions.retain(|_, (s, _)| s.user != name);
        Ok(())
    }

    /// Changes `name`'s password after checking the current one; the
    /// other sessions of that user end (the one making the change, `keep`,
    /// stays).
    pub fn change_password(
        &self,
        name: &str,
        current: &str,
        new: &str,
        keep: &str,
    ) -> Result<(), AuthError> {
        check_password(new)?;
        let stored = self
            .lock()
            .users
            .iter()
            .find(|u| u.name == name)
            .map(|u| u.hash.clone())
            .ok_or(AuthError::Wrong)?;
        if !verify(current, &stored) {
            return Err(AuthError::Wrong);
        }
        let new_hash = hash(new)?;
        let mut inner = self.lock();
        let mut users = inner.users.clone();
        if let Some(u) = users.iter_mut().find(|u| u.name == name) {
            u.hash = new_hash;
        }
        self.save(&users)?;
        inner.users = users;
        inner
            .sessions
            .retain(|t, (s, _)| s.user != name || t == keep);
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    fn ip(n: u8) -> IpAddr {
        IpAddr::V4(Ipv4Addr::new(192, 168, 1, n))
    }

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("costos-auth-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    /// The first user needs the setup code; then the code is gone, the
    /// user is saved (hashed) and survives a reopen.
    #[test]
    fn setup_then_login_after_reopen() {
        let d = dir("setup");
        let (a, note) = Auth::open(&d).unwrap();
        assert!(note.is_none());
        assert!(a.needs_setup());
        let code = a.setup_code().unwrap();
        assert_eq!(code.len(), 14);
        assert_eq!(
            a.setup("wrong-code-0000", "alex", "longenough"),
            Err(AuthError::Setup)
        );
        assert!(matches!(
            a.setup(&code, "alex", "short"),
            Err(AuthError::Rule(_))
        ));
        assert!(matches!(
            a.setup(&code, "a lex", "longenough"),
            Err(AuthError::Rule(_))
        ));
        let token = a.setup(&code.to_uppercase(), "alex", "longenough").unwrap();
        assert_eq!(a.session(&token).unwrap().user, "alex");
        assert_eq!(a.setup_code(), None);
        assert_eq!(a.setup(&code, "eve", "longenough"), Err(AuthError::Setup));
        let text = fs::read_to_string(d.join(USERS_FILE)).unwrap();
        assert!(text.contains("$argon2id$") && !text.contains("longenough"));

        let (b, _) = Auth::open(&d).unwrap();
        assert!(!b.needs_setup());
        assert_eq!(b.session(&token), None, "sessions don't survive a restart");
        let t2 = b.login(ip(1), "alex", "longenough").unwrap();
        assert_ne!(t2, token);
        fs::remove_dir_all(&d).unwrap();
    }

    /// A damaged users file is moved aside and setup starts again.
    #[test]
    fn damaged_file_is_moved_aside() {
        let d = dir("damaged");
        fs::write(d.join(USERS_FILE), "{ half").unwrap();
        let (a, note) = Auth::open(&d).unwrap();
        assert!(note.unwrap().contains("damaged"));
        assert!(a.needs_setup());
        assert!(d.join("users.json.damaged").exists());
        fs::remove_dir_all(&d).unwrap();
    }

    /// Wrong passwords: four free, the fifth locks, others aren't locked,
    /// unknown names fail the same way, a success clears the count.
    #[test]
    fn guessing_is_slowed_down() {
        let a = Auth::in_memory();
        let code = a.setup_code().unwrap();
        a.setup(&code, "alex", "longenough").unwrap();
        for _ in 0..4 {
            assert_eq!(a.login(ip(9), "alex", "nope-nope"), Err(AuthError::Wrong));
        }
        assert_eq!(
            a.login(ip(9), "nobody", "x"),
            Err(AuthError::Locked(FIRST_LOCK))
        );
        assert!(
            matches!(
                a.login(ip(9), "alex", "longenough"),
                Err(AuthError::Locked(_))
            ),
            "even the right password waits"
        );
        assert!(
            a.login(ip(2), "alex", "longenough").is_ok(),
            "another address"
        );
        assert_eq!(
            a.login(ip(3), "nobody", "longenough"),
            Err(AuthError::Wrong)
        );
        assert!(AuthError::Locked(FIRST_LOCK).to_string().contains("1 min"));
    }

    /// Users: add, the rules, remove (ending their sessions), change a
    /// password (ending the other sessions); logout.
    #[test]
    fn users_and_sessions() {
        let a = Auth::in_memory();
        let code = a.setup_code().unwrap();
        let alex = a.setup(&code, "alex", "longenough").unwrap();
        a.add_user("sam", "password2").unwrap();
        assert!(matches!(
            a.add_user("sam", "password2"),
            Err(AuthError::Rule(_))
        ));
        assert_eq!(a.user_names(), ["alex", "sam"]);
        let sam = a.login(ip(1), "sam", "password2").unwrap();
        assert!(matches!(
            a.remove_user("sam", "sam"),
            Err(AuthError::Rule(_))
        ));
        a.remove_user("alex", "sam").unwrap();
        assert_eq!(a.session(&sam), None, "removed users are logged out");
        assert!(
            matches!(a.remove_user("x", "alex"), Err(AuthError::Rule(_))),
            "the last one"
        );

        let other = a.login(ip(1), "alex", "longenough").unwrap();
        assert_eq!(
            a.change_password("alex", "wrong-pass", "newpassword", &alex),
            Err(AuthError::Wrong)
        );
        a.change_password("alex", "longenough", "newpassword", &alex)
            .unwrap();
        assert!(a.session(&alex).is_some(), "the changing session stays");
        assert_eq!(a.session(&other), None, "the other one ends");
        assert!(a.login(ip(1), "alex", "newpassword").is_ok());
        a.logout(&alex);
        assert_eq!(a.session(&alex), None);
        assert_ne!(
            a.session(&a.login(ip(1), "alex", "newpassword").unwrap())
                .unwrap()
                .csrf,
            String::new()
        );
    }
}
