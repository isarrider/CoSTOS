//! API tokens (ARCHITECTURE 7.5): one per integration (Home Assistant, a
//! script), revocable, for the few API calls that go beyond looking.
//!
//! **What a token may do** ([`crate::router`]): read the settings in use
//! (`GET /api/settings`) and acknowledge the latched alarms
//! (`POST /api/alarms/acknowledge`, logged with the token's name). The
//! read-only endpoints (`/api/status`, `/api/history`, `/api/events`) need
//! none, like the pages that only show. Changing settings stays with the
//! web interface (draft, review, apply).
//!
//! **How it is sent**: `Authorization: Bearer costos_…`. There is no
//! cookie and no form token, so a token works from any client, and a page
//! in a browser can't use it by accident.
//!
//! **Kept** in `tokens.json` in the state directory, as a SHA-256 hash: a
//! token is 32 random bytes, so a fast hash suffices (nothing to guess),
//! and the file never holds a usable token. The token itself is shown
//! once, when it is made. Revoking removes the entry; it stops working at
//! once. "Last used" is kept in memory (a restart forgets it) so a busy
//! integration doesn't write to the SD card on every call.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

/// The file in the state directory.
pub const FILE: &str = "tokens.json";

/// Every token starts with this, so it is recognisable in a config file
/// (and by secret scanners).
pub const PREFIX: &str = "costos_";

/// At most this many tokens.
pub const MAX: usize = 20;

/// One token as kept.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stored {
    /// Short random id, for revoking (never the token).
    pub id: String,
    /// What it is for ("Home Assistant").
    pub name: String,
    /// Who made it.
    pub by: String,
    /// When, Unix seconds.
    pub created: u64,
    /// SHA-256 of the token, hex.
    pub hash: String,
}

#[derive(Serialize, Deserialize, Default)]
struct TokensFile {
    tokens: Vec<Stored>,
}

/// A token as the page lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    /// For revoking.
    pub id: String,
    /// What it is for.
    pub name: String,
    /// Who made it.
    pub by: String,
    /// When, Unix seconds.
    pub created: u64,
    /// Last used since the start, Unix seconds.
    pub last_used: Option<u64>,
}

/// The tokens.
#[derive(Debug)]
pub struct Tokens {
    path: Option<PathBuf>,
    inner: Mutex<(Vec<Stored>, HashMap<String, u64>)>,
}

fn hash(token: &str) -> String {
    Sha256::digest(token.as_bytes())
        .iter()
        .fold(String::with_capacity(64), |mut s, b| {
            use std::fmt::Write as _;
            let _ = write!(s, "{b:02x}");
            s
        })
}

/// Equal without telling by its timing where two strings first differ.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0_u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

/// `n` random bytes, base64url without padding.
fn random_b64(n: usize) -> String {
    const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut buf = vec![0_u8; n];
    // As for sessions (auth.rs): a failing random source must not give a
    // guessable token.
    #[allow(clippy::expect_used)]
    getrandom::fill(&mut buf).expect("the operating system's random source failed");
    let mut out = String::with_capacity(n.saturating_mul(2));
    let mut acc = 0_u32;
    let mut bits = 0_u32;
    for b in buf {
        acc = (acc << 8) | u32::from(b);
        bits = bits.saturating_add(8);
        while bits >= 6 {
            bits = bits.saturating_sub(6);
            let i = usize::try_from((acc >> bits) & 63).unwrap_or(0);
            out.push(char::from(A.get(i).copied().unwrap_or(b'A')));
        }
    }
    if bits > 0 {
        let i = usize::try_from((acc << (6_u32.saturating_sub(bits))) & 63).unwrap_or(0);
        out.push(char::from(A.get(i).copied().unwrap_or(b'A')));
    }
    out
}

impl Tokens {
    /// The tokens kept in `state_dir`. A damaged file is an error: the
    /// caller starts without the API (tokens are never silently lost or
    /// accepted).
    ///
    /// # Errors
    ///
    /// The file can't be read or isn't a tokens file.
    pub fn open(state_dir: &Path) -> io::Result<Self> {
        let path = state_dir.join(FILE);
        let tokens = match fs::read_to_string(&path) {
            Ok(t) => {
                serde_json::from_str::<TokensFile>(&t)
                    .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?
                    .tokens
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(e),
        };
        Ok(Self {
            path: Some(path),
            inner: Mutex::new((tokens, HashMap::new())),
        })
    }

    /// No file (tests).
    #[must_use]
    pub fn in_memory() -> Self {
        Self {
            path: None,
            inner: Mutex::new((Vec::new(), HashMap::new())),
        }
    }

    fn save(&self, tokens: &[Stored]) -> Result<(), String> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let err = |e: io::Error| format!("{}: {e}", path.display());
        let mut text = serde_json::to_string_pretty(&TokensFile {
            tokens: tokens.to_vec(),
        })
        .map_err(|e| e.to_string())?;
        text.push('\n');
        let tmp = path.with_extension("json.tmp");
        {
            let mut f = File::create(&tmp).map_err(err)?;
            f.write_all(text.as_bytes()).map_err(err)?;
            f.sync_all().map_err(err)?;
        }
        fs::rename(&tmp, path).map_err(err)
    }

    /// Makes a token named `name` (by `by`, at `now`); returns it. The only
    /// time it can be seen.
    ///
    /// # Errors
    ///
    /// No name, the name taken, too many tokens, the file not written.
    pub fn create(&self, name: &str, by: &str, now: u64) -> Result<String, String> {
        let name = name.trim();
        if name.is_empty() || name.len() > 60 || name.chars().any(char::is_control) {
            return Err("a name of 1-60 characters, e.g. Home Assistant".into());
        }
        let token = format!("{PREFIX}{}", random_b64(32));
        let mut g = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        if g.0.iter().any(|t| t.name == name) {
            return Err(format!("a token named \"{name}\" exists already"));
        }
        if g.0.len() >= MAX {
            return Err(format!("at most {MAX} tokens; revoke one first"));
        }
        let mut next = g.0.clone();
        next.push(Stored {
            id: random_b64(6),
            name: name.to_owned(),
            by: by.to_owned(),
            created: now,
            hash: hash(&token),
        });
        self.save(&next)?;
        g.0 = next;
        Ok(token)
    }

    /// Revokes the token `id`; returns its name.
    ///
    /// # Errors
    ///
    /// No such token, the file not written.
    pub fn revoke(&self, id: &str) -> Result<String, String> {
        let mut g = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(pos) = g.0.iter().position(|t| t.id == id) else {
            return Err("no such token (revoked already?)".into());
        };
        let mut next = g.0.clone();
        let gone = next.remove(pos);
        self.save(&next)?;
        g.0 = next;
        g.1.remove(&gone.id);
        Ok(gone.name)
    }

    /// Replaces every token with those of a backup (`tokens.json` as it
    /// was); returns how many.
    ///
    /// # Errors
    ///
    /// Not a tokens file, the file not written.
    pub fn replace(&self, file: &serde_json::Value) -> Result<usize, String> {
        let f: TokensFile = serde_json::from_value(file.clone())
            .map_err(|e| format!("the backup's API tokens: {e}"))?;
        let mut g = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        self.save(&f.tokens)?;
        let n = f.tokens.len();
        g.0 = f.tokens;
        g.1.clear();
        Ok(n)
    }

    /// The token's name if `token` is a valid one (and notes the use).
    #[must_use]
    pub fn check(&self, token: &str, now: u64) -> Option<String> {
        if !token.starts_with(PREFIX) {
            return None;
        }
        let h = hash(token);
        let mut g = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        // Every entry is compared, so the time doesn't depend on which.
        let found = g.0.iter().fold(None, |hit, t| {
            if same(&t.hash, &h) {
                Some(t.clone())
            } else {
                hit
            }
        })?;
        g.1.insert(found.id.clone(), now);
        Some(found.name)
    }

    /// The tokens for the page, oldest first.
    #[must_use]
    pub fn list(&self) -> Vec<Listed> {
        let g = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        g.0.iter()
            .map(|t| Listed {
                id: t.id.clone(),
                name: t.name.clone(),
                by: t.by.clone(),
                created: t.created,
                last_used: g.1.get(&t.id).copied(),
            })
            .collect()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    /// Made, checked, kept across a restart as a hash only, revoked.
    #[test]
    fn life_of_a_token() {
        let dir = std::env::temp_dir().join(format!("costos-tokens-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let t = Tokens::open(&dir).unwrap();
        let token = t.create("Home Assistant", "alex", 100).unwrap();
        assert!(
            token.starts_with(PREFIX) && token.len() == PREFIX.len() + 43,
            "{token}"
        );
        assert_eq!(t.check(&token, 200).as_deref(), Some("Home Assistant"));
        assert_eq!(t.check("costos_wrong", 200), None);
        assert_eq!(t.check("", 200), None);
        assert_eq!(t.list()[0].last_used, Some(200));
        let file = fs::read_to_string(dir.join(FILE)).unwrap();
        assert!(
            !file.contains(&token[PREFIX.len()..]),
            "only the hash is kept"
        );
        // A restart: still valid, last use forgotten.
        let t = Tokens::open(&dir).unwrap();
        assert_eq!(t.check(&token, 300).as_deref(), Some("Home Assistant"));
        assert!(
            t.create("Home Assistant", "alex", 1).is_err(),
            "names are unique"
        );
        assert!(t.create(" ", "alex", 1).is_err());
        let id = t.list()[0].id.clone();
        assert_eq!(t.revoke(&id).unwrap(), "Home Assistant");
        assert_eq!(t.check(&token, 400), None, "revoked at once");
        assert!(t.revoke(&id).is_err());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn helpers() {
        assert!(same("abc", "abc") && !same("abc", "abd") && !same("ab", "abc"));
        assert_eq!(random_b64(32).len(), 43);
        assert_ne!(random_b64(32), random_b64(32));
        assert_eq!(
            hash("x"),
            "2d711642b726b04401627ca9fbac32f5c8530fb1903cc4db02258717921a4881"
        );
    }
}
