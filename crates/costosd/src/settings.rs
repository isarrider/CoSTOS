//! The settings in use, changed while running (ARCHITECTURE 7.3, M1).
//!
//! **Live.** The daemon starts with the newest valid revision
//! ([`load`]). Once a control second, before the cycle runs, [`Live::poll`]
//! looks at the revision store: a newer valid revision takes effect from
//! that cycle on. No restart, and never in the middle of a cycle: the
//! control step gets one configuration for the whole second. What
//! changed is logged field by field (`costos_config::diff`), the web
//! interface's footer and the metrics' `costos_settings_revision` follow.
//!
//! Switching the configuration under running control is safe because
//! nothing in the cycle's state belongs to a configuration: ΔT state,
//! speed controller, anti-seize timer and the latched alarms carry on,
//! and the new limits apply from the next decision (a lowered store
//! maximum stops the pump in that second, a raised ΔT on waits for the
//! new difference). The installation section (addresses, the 1-Wire
//! map, the PWM frequency) is the exception: read only at the start, so a
//! revision that changes it makes the daemon restart itself (`main.rs`,
//! `install.rs`), which also switches the outputs off meanwhile.
//!
//! **Checking every second** costs one directory listing of the store
//! (at most [`KEEP_REVISIONS`] small files, in the page cache): nothing
//! is read unless the newest number changed. A damaged newest revision is
//! reported once and skipped; the daemon keeps what it has.
//!
//! **Changing them**: on the web interface (Settings → Installation and
//! Sensors, W2; `costos_web::doc`), or with the commands of [`command`],
//! run as a second `costosd` process on the same state directory (in Docker: `docker exec costos /costosd --state-dir /data
//! …`). The store's atomic writes make that safe while the daemon runs.
//!
//! | Command | What it does |
//! |---|---|
//! | `--list-settings` | the revisions (number, time, author, based on, note) and the draft |
//! | `--export-settings` | the settings in use, as JSON |
//! | `--draft-settings FILE` | validates FILE and saves it as the draft; prints what it would change |
//! | `--show-draft` | the review: the draft's changes against the settings in use |
//! | `--apply-draft` | the draft becomes the next revision; the daemon uses it from its next second |
//! | `--discard-draft` | removes the draft |
//! | `--import-settings FILE` | draft and apply in one step |
//! | `--restore-settings N` | revision N's settings again, as the next revision |
//!
//! `--author NAME` (default: the user, `$SUDO_USER` or `$USER`, else
//! `cli`) and `--note TEXT` go with the commands that save. A change that
//! someone else overtook (another revision saved since the draft was
//! made) is refused with "reload and decide again"; nothing is silently
//! overwritten.

use std::path::{Path, PathBuf};

use costos_config::Settings;
use costos_config::diff::{Change, diff};
use costos_config::store::{Revision, Store};
use costos_cycle::CycleConfig;

/// How many settings revisions are kept.
pub const KEEP_REVISIONS: usize = 50;

/// The settings in use.
#[derive(Clone, Debug)]
pub struct Active {
    /// What the control runs on.
    pub config: CycleConfig,
    /// The document itself (for the parts the control doesn't use, like
    /// the store volume, and for the diff of the next change).
    pub settings: Settings,
    /// Revision number.
    pub revision: u64,
    /// `revision N (note, author)`, for the interface.
    pub label: String,
}

impl Active {
    /// From a revision the store has validated.
    fn from_revision(rev: Revision) -> Result<Self, String> {
        let config = rev
            .settings
            .to_cycle_config()
            .map_err(|e| format!("settings: revision {}: {e}", rev.revision))?;
        Ok(Self {
            config,
            label: format!("revision {} ({}, {})", rev.revision, rev.note, rev.author),
            settings: rev.settings,
            revision: rev.revision,
        })
    }
}

/// Opens the store in the state directory.
pub fn open(state_dir: &Path) -> Result<Store, String> {
    Store::open(state_dir.join("settings"), KEEP_REVISIONS).map_err(|e| format!("settings: {e}"))
}

/// The settings to start with: the newest valid revision, or the
/// reference installation saved as revision 1 on a first start. The
/// daemon `announce`s them in its log; the commands don't.
pub fn load(store: &Store, now: u64, announce: bool) -> Result<Active, String> {
    let (latest, skipped) = store
        .latest_valid()
        .map_err(|e| format!("{}: {e}", store.dir().display()))?;
    for (n, e) in &skipped {
        log_warn!("settings: revision {n} skipped: {e}");
    }
    let rev = match latest {
        Some(rev) => rev,
        None if skipped.is_empty() => {
            let rev = store
                .save(
                    &Settings::reference(),
                    0,
                    "costosd",
                    "first start: reference installation",
                    now,
                )
                .map_err(|e| format!("settings: {e}"))?;
            eprintln!("settings: none found, saved the reference installation as revision 1");
            rev
        }
        // Revisions exist but none is usable: do not quietly replace a
        // configured installation with the reference one.
        None => return Err("settings: no usable revision; fix or remove the files".into()),
    };
    let active = Active::from_revision(rev)?;
    if announce {
        eprintln!("settings: {}", active.label);
    }
    Ok(active)
}

/// Changes in one line for the log: `a: 5.0 → 6.0; b: …`.
fn changes_line(changes: &[Change]) -> String {
    if changes.is_empty() {
        return "no field changed".into();
    }
    changes
        .iter()
        .map(Change::to_string)
        .collect::<Vec<_>>()
        .join("; ")
}

/// Watches the store for a newer revision (module docs).
pub struct Live {
    store: Store,
    /// The newest revision number already looked at.
    seen: u64,
    /// The store couldn't be listed; said once until it works again.
    failing: bool,
}

impl Live {
    /// Watching `store`, which `active` came from.
    #[must_use]
    pub fn new(store: Store, active: &Active) -> Self {
        let seen = store.newest().unwrap_or(active.revision);
        Self {
            store,
            seen,
            failing: false,
        }
    }

    /// Once a control second, before the cycle: the newer settings to use
    /// from this cycle on, if a valid revision newer than `active` has
    /// appeared.
    pub fn poll(&mut self, active: &Active) -> Option<Active> {
        let newest = match self.store.newest() {
            Ok(n) => {
                self.failing = false;
                n
            }
            Err(e) => {
                if !self.failing {
                    log_warn!("settings: {}: {e}", self.store.dir().display());
                    self.failing = true;
                }
                return None;
            }
        };
        if newest == self.seen {
            return None;
        }
        self.seen = newest;
        let (latest, skipped) = match self.store.latest_valid() {
            Ok(x) => x,
            Err(e) => {
                log_warn!("settings: {}: {e}", self.store.dir().display());
                return None;
            }
        };
        for (n, e) in &skipped {
            log_warn!("settings: revision {n} not applied: {e}");
        }
        let rev = latest?;
        if rev.revision == active.revision {
            return None;
        }
        let changes = diff(&active.settings, &rev.settings);
        match Active::from_revision(rev) {
            Ok(new) => {
                log_notice!(
                    "settings: {} applied from this control second on: {}",
                    new.label,
                    changes_line(&changes)
                );
                Some(new)
            }
            Err(e) => {
                log_warn!("{e}");
                None
            }
        }
    }
}

/// A settings command instead of running (module docs).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cmd {
    /// `--list-settings`.
    List,
    /// `--export-settings`.
    Export,
    /// `--draft-settings FILE`.
    Draft(PathBuf),
    /// `--show-draft`.
    ShowDraft,
    /// `--apply-draft`.
    ApplyDraft,
    /// `--discard-draft`.
    DiscardDraft,
    /// `--import-settings FILE`.
    Import(PathBuf),
    /// `--restore-settings N`.
    Restore(u64),
}

/// Who makes a change from the command line: `--author`, else the user
/// who ran it (`$SUDO_USER` first, so `sudo costosd …` names the person,
/// not root), else `cli` (in Docker the variables are usually unset).
#[must_use]
pub fn default_author() -> String {
    ["SUDO_USER", "USER", "LOGNAME"]
        .iter()
        .filter_map(|v| std::env::var(v).ok())
        .find(|v| !v.trim().is_empty())
        .unwrap_or_else(|| "cli".into())
}

/// Reads and parses a settings file.
fn read_file(path: &Path) -> Result<Settings, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Settings::from_json(&text).map_err(|e| format!("{}: {e}", path.display()))
}

/// The changes as a list, one per line, for the review.
fn print_changes(changes: &[Change]) {
    if changes.is_empty() {
        println!("  (no field changes)");
    }
    for c in changes {
        println!("  {c}");
    }
}

/// A Unix time as `YYYY-MM-DD HH:MM UTC`.
fn when(t: u64) -> String {
    i64::try_from(t)
        .ok()
        .and_then(|s| jiff::Timestamp::from_second(s).ok())
        .map_or_else(
            || t.to_string(),
            |ts| ts.strftime("%Y-%m-%d %H:%M UTC").to_string(),
        )
}

/// Runs a settings command on the store in `state_dir`. `note` defaults
/// per command; `now` is Unix seconds.
pub fn command(
    state_dir: &Path,
    cmd: &Cmd,
    author: &str,
    note: Option<&str>,
    now: u64,
) -> Result<(), String> {
    let store = open(state_dir)?;
    let err = |e: costos_config::store::StoreError| format!("settings: {e}");
    let running_note = "the running costosd uses it from its next control second";
    match cmd {
        Cmd::List => {
            for n in store.revisions().map_err(|e| format!("settings: {e}"))? {
                match store.load(n) {
                    Ok(r) => println!(
                        "{:>6}  {}  {:<12} based on {:<5} {}",
                        r.revision,
                        when(r.saved_at),
                        r.author,
                        r.based_on,
                        r.note
                    ),
                    Err(e) => println!("{n:>6}  (unusable: {e})"),
                }
            }
            if let Some(d) = store.draft().map_err(err)? {
                println!(
                    " draft  {}  {:<12} based on {:<5} {}",
                    when(d.saved_at),
                    d.author,
                    d.based_on,
                    d.note
                );
            }
        }
        Cmd::Export => {
            let active = load(&store, now, false)?;
            println!(
                "{}",
                active
                    .settings
                    .to_json()
                    .map_err(|e| format!("settings: {e}"))?
            );
        }
        Cmd::Draft(path) => {
            let settings = read_file(path)?;
            let active = load(&store, now, false)?;
            let base = store.newest().map_err(|e| format!("settings: {e}"))?;
            let default_note = format!("from {}", path.display());
            let d = store
                .save_draft(&settings, base, author, note.unwrap_or(&default_note), now)
                .map_err(err)?;
            println!(
                "draft saved (based on revision {}, by {}: {}); it would change:",
                d.based_on, d.author, d.note
            );
            print_changes(&diff(&active.settings, &d.settings));
            println!("apply it with --apply-draft, or remove it with --discard-draft");
        }
        Cmd::ShowDraft => {
            let d = store
                .draft()
                .map_err(err)?
                .ok_or("settings: there is no draft")?;
            let active = load(&store, now, false)?;
            println!(
                "draft by {} ({}), based on revision {}, against {}:",
                d.author, d.note, d.based_on, active.label
            );
            print_changes(&diff(&active.settings, &d.settings));
            let newest = store.newest().map_err(|e| format!("settings: {e}"))?;
            if newest != d.based_on {
                println!(
                    "revision {newest} was saved since the draft: --apply-draft will refuse it; \
                     make a new draft from the current settings (--export-settings)"
                );
            }
        }
        Cmd::ApplyDraft => {
            let r = store.apply_draft(now).map_err(err)?;
            println!(
                "draft applied as revision {} ({}, {}); {running_note}",
                r.revision, r.note, r.author
            );
        }
        Cmd::DiscardDraft => {
            store
                .discard_draft()
                .map_err(|e| format!("settings: {e}"))?;
            println!("draft removed");
        }
        Cmd::Import(path) => {
            let settings = read_file(path)?;
            let active = load(&store, now, false)?;
            let base = store.newest().map_err(|e| format!("settings: {e}"))?;
            let default_note = format!("from {}", path.display());
            let r = store
                .save(&settings, base, author, note.unwrap_or(&default_note), now)
                .map_err(err)?;
            println!(
                "saved as revision {} ({}, {}):",
                r.revision, r.note, r.author
            );
            print_changes(&diff(&active.settings, &r.settings));
            println!("{running_note}");
        }
        Cmd::Restore(n) => {
            let active = load(&store, now, false)?;
            let base = store.newest().map_err(|e| format!("settings: {e}"))?;
            let r = store.restore(*n, base, author, now).map_err(err)?;
            println!(
                "saved as revision {} ({}, {}):",
                r.revision, r.note, r.author
            );
            print_changes(&diff(&active.settings, &r.settings));
            println!("{running_note}");
        }
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("costosd-settings-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// The daemon's view: nothing new, then a revision saved by a command
    /// (another process in real life) is picked up once; a damaged newer
    /// one is skipped and the active settings stay.
    #[test]
    fn live_picks_up_new_revisions() {
        let d = dir("live");
        let store = open(&d).unwrap();
        let active = load(&store, 1, true).unwrap();
        assert_eq!(active.revision, 1);
        let mut live = Live::new(store.clone(), &active);
        assert!(live.poll(&active).is_none());

        // A draft is not applied; the applied draft is.
        let mut s = Settings::reference();
        s.delta_t.on_k = 7.0;
        let file = d.join("new.json");
        std::fs::write(&file, s.to_json().unwrap()).unwrap();
        command(&d, &Cmd::Draft(file.clone()), "alex", Some("ΔT on 7 K"), 2).unwrap();
        assert!(live.poll(&active).is_none(), "only a draft");
        command(&d, &Cmd::ApplyDraft, "x", None, 3).unwrap();
        let new = live.poll(&active).unwrap();
        assert_eq!(new.revision, 2);
        assert!((new.config.solar.delta_t.on.get() - 7.0).abs() < 1e-6);
        assert_eq!(new.label, "revision 2 (ΔT on 7 K, alex)");
        assert!(live.poll(&new).is_none(), "picked up once");

        // A damaged revision 3: skipped, revision 2 stays.
        std::fs::write(store.dir().join("rev-000003.json"), "{").unwrap();
        assert!(live.poll(&new).is_none());
        // Restore of 1 (based on the newest, 3): back to the reference.
        command(&d, &Cmd::Restore(1), "sam", None, 4).unwrap();
        let back = live.poll(&new).unwrap();
        assert_eq!(back.revision, 4);
        assert!((back.config.solar.delta_t.on.get() - 5.0).abs() < 1e-6);
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// Import is draft + apply; a draft overtaken by another change is
    /// refused when applied.
    #[test]
    fn import_and_overtaken_draft() {
        let d = dir("cmd");
        let file = d.join("s.json");
        std::fs::write(&file, Settings::generic().to_json().unwrap()).unwrap();
        command(&d, &Cmd::Draft(file.clone()), "a", None, 1).unwrap();
        command(&d, &Cmd::ShowDraft, "a", None, 1).unwrap();
        command(&d, &Cmd::Import(file.clone()), "b", Some("generic"), 2).unwrap();
        let e = command(&d, &Cmd::ApplyDraft, "a", None, 3).unwrap_err();
        assert!(e.contains("reload"), "{e}");
        command(&d, &Cmd::DiscardDraft, "a", None, 4).unwrap();
        command(&d, &Cmd::List, "a", None, 4).unwrap();
        let store = open(&d).unwrap();
        assert_eq!(store.revisions().unwrap(), vec![1, 2]);
        assert_eq!(store.load(2).unwrap().author, "b");
        assert!(command(&d, &Cmd::ShowDraft, "a", None, 5).is_err());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn times_and_authors() {
        assert_eq!(when(1_764_000_000), "2025-11-24 16:00 UTC");
        assert!(!default_author().is_empty());
        assert_eq!(changes_line(&[]), "no field changed");
    }
}
