//! Revision store: every applied settings document is a new numbered
//! file, plus at most one draft (ARCHITECTURE 7.3).
//!
//! ```text
//! /var/lib/costos/settings/
//!   rev-000001.json   ← first start: the reference installation (author "costosd")
//!   rev-000002.json   ← "ΔT on 6 K" (Alex, based on 1)
//!   rev-000003.json   ← "restore of revision 1" (Alex, based on 2)
//!   draft.json        ← edits not applied yet (based on 3)
//! ```
//!
//! Each revision file is a [`Revision`]: number, time, author, the
//! revision it was edited from, a short note and the whole [`Settings`]
//! document. Nothing is ever changed in place.
//!
//! **Draft → review → apply.** Edits are collected in the draft
//! ([`Store::save_draft`]), the review is the diff against the active
//! revision (`crate::diff`), and [`Store::apply_draft`] turns it into the
//! next revision. The running daemon notices a new revision within a
//! second and uses it from the next control cycle on, without a restart.
//! There is one draft at a time: saving a new one replaces it.
//!
//! **Concurrent edits.** A draft, and every save, names the revision it
//! was based on. If another revision was saved in the meantime (someone
//! else applied a change, or restored an old one), the save is refused
//! with [`StoreError::Stale`] instead of silently overwriting that change:
//! the caller reloads, looks at the new state and decides again.
//!
//! **Atomic write.** A file is written to a hidden temporary file in the
//! same directory, flushed (`fsync`) to the card, renamed to its final
//! name (atomic on Linux within one file system), and then the directory
//! itself is flushed so the rename survives a power cut. A reader (the
//! daemon, polling every second) never sees half a file.
//!
//! **Only valid documents are saved**, drafts included: [`Store::save`]
//! and [`Store::save_draft`] run the full validation first.
//!
//! **Falling back.** [`Store::latest_valid`] returns the newest revision
//! that reads and validates, and lists the newer ones it had to skip, so
//! the daemon can start with the last good settings and report the damage
//! instead of refusing to run the pump at all. (Refusing would not be
//! safer: with no control the collector stagnates.)
//!
//! **Pruning.** Only the newest `keep` revisions are kept; older ones are
//! deleted after a successful save. Each document is a few kB.

use std::fmt;
use std::fs::{self, File};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{ConfigError, Settings};

/// One saved revision.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Revision {
    /// Number, counting up from 1.
    pub revision: u64,
    /// When it was saved, Unix seconds.
    pub saved_at: u64,
    /// Who saved it: a user name (web interface, `--author`), or
    /// `costosd` for the first start.
    pub author: String,
    /// The revision it was edited from (0: none, the first one).
    pub based_on: u64,
    /// What changed and why, as given by whoever saved it.
    pub note: String,
    /// The settings.
    pub settings: Settings,
}

/// Edits not applied yet.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Draft {
    /// The revision it was edited from; applying checks that it is still
    /// the newest.
    pub based_on: u64,
    /// When the draft was saved, Unix seconds.
    pub saved_at: u64,
    /// Who made it.
    pub author: String,
    /// What it changes and why.
    pub note: String,
    /// The settings as they would be.
    pub settings: Settings,
}

/// Why a revision or draft could not be read or saved.
#[derive(Debug)]
pub enum StoreError {
    /// File system.
    Io(io::Error),
    /// Not a revision (or draft) document.
    Json(serde_json::Error),
    /// Reads, but the settings are not valid.
    Invalid(ConfigError),
    /// The number in the file is not the number in its name.
    WrongNumber {
        /// From the file name.
        expected: u64,
        /// From the content.
        found: u64,
    },
    /// Edited from `based_on`, but revision `latest` was saved since:
    /// reload and decide again.
    Stale {
        /// What the change was edited from.
        based_on: u64,
        /// The newest revision now.
        latest: u64,
    },
    /// There is no draft to apply.
    NoDraft,
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "file system: {e}"),
            Self::Json(e) => write!(f, "not a settings document: {e}"),
            Self::Invalid(e) => write!(f, "invalid settings: {e}"),
            Self::WrongNumber { expected, found } => {
                write!(f, "file of revision {expected} contains revision {found}")
            }
            Self::Stale { based_on, latest } => write!(
                f,
                "edited from revision {based_on}, but revision {latest} was saved since: \
                 reload and decide again"
            ),
            Self::NoDraft => write!(f, "there is no draft"),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<io::Error> for StoreError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

impl From<serde_json::Error> for StoreError {
    fn from(e: serde_json::Error) -> Self {
        Self::Json(e)
    }
}

/// Revisions that were skipped while looking for the latest valid one,
/// newest first, each with the reason.
pub type Skipped = Vec<(u64, StoreError)>;

/// The draft's file name.
const DRAFT: &str = "draft.json";

/// The directory of revisions.
#[derive(Clone, Debug)]
pub struct Store {
    dir: PathBuf,
    keep: usize,
}

/// `rev-000042.json` → 42. Anything else (the draft, temporary files,
/// other files a person put there) is ignored.
fn number_of(name: &str) -> Option<u64> {
    let digits = name.strip_prefix("rev-")?.strip_suffix(".json")?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

fn file_name(revision: u64) -> String {
    format!("rev-{revision:06}.json")
}

impl Store {
    /// Opens (and creates, if needed) the directory. `keep` is how many
    /// revisions survive pruning; at least 1.
    pub fn open(dir: impl Into<PathBuf>, keep: usize) -> io::Result<Self> {
        let dir = dir.into();
        fs::create_dir_all(&dir)?;
        Ok(Self {
            dir,
            keep: keep.max(1),
        })
    }

    /// The directory.
    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// All revision numbers on disk, oldest first.
    pub fn revisions(&self) -> io::Result<Vec<u64>> {
        let mut out = Vec::new();
        for entry in fs::read_dir(&self.dir)? {
            let entry = entry?;
            if let Some(n) = entry.file_name().to_str().and_then(number_of) {
                out.push(n);
            }
        }
        out.sort_unstable();
        Ok(out)
    }

    /// The highest revision number on disk (0: none), valid or not: what a
    /// new change must be based on. Cheap (one directory listing), so the
    /// daemon asks it every second.
    pub fn newest(&self) -> io::Result<u64> {
        Ok(self.revisions()?.last().copied().unwrap_or(0))
    }

    /// Reads one revision and validates its settings.
    pub fn load(&self, revision: u64) -> Result<Revision, StoreError> {
        let text = fs::read_to_string(self.dir.join(file_name(revision)))?;
        let rev: Revision = serde_json::from_str(&text)?;
        if rev.revision != revision {
            return Err(StoreError::WrongNumber {
                expected: revision,
                found: rev.revision,
            });
        }
        rev.settings
            .to_cycle_config()
            .map_err(StoreError::Invalid)?;
        Ok(rev)
    }

    /// The newest revision that reads and validates, if any, and the newer
    /// ones that had to be skipped (newest first) with the reason.
    pub fn latest_valid(&self) -> io::Result<(Option<Revision>, Skipped)> {
        let mut skipped = Vec::new();
        for n in self.revisions()?.into_iter().rev() {
            match self.load(n) {
                Ok(rev) => return Ok((Some(rev), skipped)),
                Err(e) => skipped.push((n, e)),
            }
        }
        Ok((None, skipped))
    }

    /// Refuses a change based on anything but the newest revision.
    fn check_base(&self, based_on: u64) -> Result<(), StoreError> {
        let latest = self.newest()?;
        if based_on == latest {
            Ok(())
        } else {
            Err(StoreError::Stale { based_on, latest })
        }
    }

    /// Writes `text` to `name` in the directory, atomically (module docs).
    fn write_atomic(&self, name: &str, text: &str) -> io::Result<()> {
        let tmp = self.dir.join(format!(".{name}.tmp"));
        {
            let mut f = File::create(&tmp)?;
            f.write_all(text.as_bytes())?;
            // On the card before the rename makes it visible.
            f.sync_all()?;
        }
        fs::rename(&tmp, self.dir.join(name))?;
        // The rename itself is an entry in the directory: flush that too.
        File::open(&self.dir)?.sync_all()
    }

    /// Saves `settings` as the next revision (after validating them and
    /// checking that `based_on` is still the newest revision), then
    /// prunes. `now` is Unix seconds (passed in, so tests are repeatable).
    pub fn save(
        &self,
        settings: &Settings,
        based_on: u64,
        author: &str,
        note: &str,
        now: u64,
    ) -> Result<Revision, StoreError> {
        settings.to_cycle_config().map_err(StoreError::Invalid)?;
        self.check_base(based_on)?;
        let rev = Revision {
            revision: based_on.saturating_add(1),
            saved_at: now,
            author: author.to_owned(),
            based_on,
            note: note.to_owned(),
            settings: settings.clone(),
        };
        let mut text = serde_json::to_string_pretty(&rev)?;
        text.push('\n');
        self.write_atomic(&file_name(rev.revision), &text)?;
        self.prune()?;
        Ok(rev)
    }

    /// Saves an earlier revision's settings again as a new revision: the
    /// way back, without losing the history in between.
    pub fn restore(
        &self,
        revision: u64,
        based_on: u64,
        author: &str,
        now: u64,
    ) -> Result<Revision, StoreError> {
        let old = self.load(revision)?;
        self.save(
            &old.settings,
            based_on,
            author,
            &format!("restore of revision {revision}"),
            now,
        )
    }

    /// Saves (or replaces) the draft, after validating it. It is not
    /// checked against the newest revision here: that happens when it is
    /// applied, so a draft can wait while someone else applies a change,
    /// and is then refused instead of overwriting it.
    pub fn save_draft(
        &self,
        settings: &Settings,
        based_on: u64,
        author: &str,
        note: &str,
        now: u64,
    ) -> Result<Draft, StoreError> {
        settings.to_cycle_config().map_err(StoreError::Invalid)?;
        let d = Draft {
            based_on,
            saved_at: now,
            author: author.to_owned(),
            note: note.to_owned(),
            settings: settings.clone(),
        };
        let mut text = serde_json::to_string_pretty(&d)?;
        text.push('\n');
        self.write_atomic(DRAFT, &text)?;
        Ok(d)
    }

    /// The draft, if there is one.
    pub fn draft(&self) -> Result<Option<Draft>, StoreError> {
        match fs::read_to_string(self.dir.join(DRAFT)) {
            Ok(text) => Ok(Some(serde_json::from_str(&text)?)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// Applies the draft: it becomes the next revision (if it is still
    /// based on the newest one) and is removed. The running daemon uses
    /// it from its next control cycle on.
    pub fn apply_draft(&self, now: u64) -> Result<Revision, StoreError> {
        let d = self.draft()?.ok_or(StoreError::NoDraft)?;
        let rev = self.save(&d.settings, d.based_on, &d.author, &d.note, now)?;
        self.discard_draft()?;
        Ok(rev)
    }

    /// Removes the draft (fine if there is none).
    pub fn discard_draft(&self) -> io::Result<()> {
        match fs::remove_file(self.dir.join(DRAFT)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    /// Deletes all but the newest `keep` revisions.
    fn prune(&self) -> io::Result<()> {
        let all = self.revisions()?;
        let excess = all.len().saturating_sub(self.keep);
        for n in all.into_iter().take(excess) {
            fs::remove_file(self.dir.join(file_name(n)))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// A fresh, empty directory per test (no tempfile dependency).
    fn temp_store(keep: usize) -> Store {
        static N: AtomicU32 = AtomicU32::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("costos-config-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        Store::open(dir, keep).unwrap()
    }

    #[test]
    fn save_load_and_count_up() {
        let st = temp_store(10);
        assert_eq!(st.latest_valid().unwrap().0, None);
        assert_eq!(st.newest().unwrap(), 0);
        let a = st
            .save(&Settings::reference(), 0, "costosd", "initial", 100)
            .unwrap();
        let mut changed = Settings::reference();
        changed.delta_t.on_k = 6.0;
        let b = st.save(&changed, 1, "alex", "ΔT on 6 K", 200).unwrap();
        assert_eq!((a.revision, b.revision), (1, 2));
        assert_eq!((b.author.as_str(), b.based_on), ("alex", 1));
        assert_eq!(st.revisions().unwrap(), vec![1, 2]);
        let (latest, skipped) = st.latest_valid().unwrap();
        assert_eq!(latest.unwrap(), b);
        assert!(skipped.is_empty());
        assert_eq!(st.load(1).unwrap(), a);
    }

    #[test]
    fn invalid_settings_are_not_saved() {
        let st = temp_store(10);
        let mut bad = Settings::reference();
        bad.store_max.max_c = 99.0;
        assert!(matches!(
            st.save(&bad, 0, "a", "x", 1),
            Err(StoreError::Invalid(_))
        ));
        assert!(matches!(
            st.save_draft(&bad, 0, "a", "x", 1),
            Err(StoreError::Invalid(_))
        ));
        assert!(st.revisions().unwrap().is_empty());
        assert_eq!(st.draft().unwrap(), None);
    }

    /// A change edited from an older revision is refused, so nobody
    /// overwrites a change they haven't seen.
    #[test]
    fn stale_changes_are_refused() {
        let st = temp_store(10);
        st.save(&Settings::reference(), 0, "costosd", "first", 1)
            .unwrap();
        st.save(&Settings::reference(), 1, "a", "second", 2)
            .unwrap();
        let e = st
            .save(&Settings::generic(), 1, "b", "late", 3)
            .unwrap_err();
        assert!(
            matches!(
                e,
                StoreError::Stale {
                    based_on: 1,
                    latest: 2
                }
            ),
            "{e}"
        );
        assert!(e.to_string().contains("reload"));
        assert!(matches!(
            st.save(&Settings::generic(), 5, "b", "future", 3),
            Err(StoreError::Stale { .. })
        ));
        assert_eq!(st.newest().unwrap(), 2);
    }

    /// Draft → apply: the draft becomes the next revision with its author
    /// and note, and is gone; a draft overtaken by another change is
    /// refused and kept, so its edits aren't lost.
    #[test]
    fn draft_then_apply() {
        let st = temp_store(10);
        st.save(&Settings::reference(), 0, "costosd", "first", 1)
            .unwrap();
        assert!(matches!(st.apply_draft(2), Err(StoreError::NoDraft)));
        let mut s = Settings::reference();
        s.delta_t.on_k = 7.0;
        let d = st.save_draft(&s, 1, "alex", "ΔT on 7 K", 5).unwrap();
        assert_eq!(st.draft().unwrap(), Some(d));
        assert_eq!(st.revisions().unwrap(), vec![1], "a draft is no revision");
        let r = st.apply_draft(9).unwrap();
        assert_eq!(
            (
                r.revision,
                r.based_on,
                r.author.as_str(),
                r.note.as_str(),
                r.saved_at
            ),
            (2, 1, "alex", "ΔT on 7 K", 9)
        );
        assert_eq!(st.draft().unwrap(), None);

        // Overtaken: someone restores revision 1 while a draft waits.
        st.save_draft(&s, 2, "alex", "again", 10).unwrap();
        st.restore(1, 2, "sam", 11).unwrap();
        assert!(matches!(
            st.apply_draft(12),
            Err(StoreError::Stale {
                based_on: 2,
                latest: 3
            })
        ));
        assert!(st.draft().unwrap().is_some(), "kept for a second look");
        st.discard_draft().unwrap();
        st.discard_draft().unwrap();
        assert_eq!(st.draft().unwrap(), None);
    }

    /// A damaged newest file (here: cut off) is skipped and reported; the
    /// previous revision is used.
    #[test]
    fn falls_back_past_a_damaged_revision() {
        let st = temp_store(10);
        st.save(&Settings::reference(), 0, "a", "good", 1).unwrap();
        st.save(&Settings::generic(), 1, "a", "will be damaged", 2)
            .unwrap();
        let path = st.dir().join(file_name(2));
        let text = fs::read_to_string(&path).unwrap();
        fs::write(&path, &text[..text.len() / 2]).unwrap();

        let (latest, skipped) = st.latest_valid().unwrap();
        assert_eq!(latest.unwrap().revision, 1);
        assert_eq!(skipped.len(), 1);
        assert_eq!(skipped[0].0, 2);
        // The next save is based on the highest number on disk.
        assert_eq!(
            st.save(&Settings::reference(), 2, "a", "fix", 3)
                .unwrap()
                .revision,
            3
        );
    }

    #[test]
    fn restore_and_prune() {
        let st = temp_store(3);
        for i in 0..5_u64 {
            let mut s = Settings::reference();
            s.delta_t.on_k = 5.0 + i as f32;
            st.save(&s, i, "a", "step", i).unwrap();
        }
        assert_eq!(st.revisions().unwrap(), vec![3, 4, 5]);
        let r = st.restore(3, 5, "sam", 99).unwrap();
        assert_eq!(r.revision, 6);
        assert_eq!(r.note, "restore of revision 3");
        assert_eq!(r.author, "sam");
        assert!((r.settings.delta_t.on_k - 7.0).abs() < 1e-6);
        assert_eq!(st.revisions().unwrap(), vec![4, 5, 6]);
    }

    #[test]
    fn other_files_are_ignored() {
        let st = temp_store(3);
        fs::write(st.dir().join("README"), "x").unwrap();
        fs::write(st.dir().join(".rev-000009.json.tmp"), "half").unwrap();
        fs::write(st.dir().join("rev-abc.json"), "x").unwrap();
        st.save_draft(&Settings::reference(), 0, "a", "d", 1)
            .unwrap();
        assert!(st.revisions().unwrap().is_empty());
    }
}
