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
//! **Changing them**: on the web interface only (Settings, W2-W5;
//! `costos_web::doc`, draft -> review -> apply into the same store). The
//! store's atomic writes make that safe while the daemon runs. There are
//! no settings commands any more (W4, ARCHITECTURE 1: nothing for
//! production on the command line).

use std::path::Path;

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

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    fn dir(name: &str) -> std::path::PathBuf {
        let d =
            std::env::temp_dir().join(format!("costosd-settings-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// The daemon's view: nothing new, then a revision applied in the
    /// store (by the web interface in real life) is picked up once; a damaged newer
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
        store.save_draft(&s, 1, "alex", "ΔT on 7 K", 2).unwrap();
        assert!(live.poll(&active).is_none(), "only a draft");
        store.apply_draft(3).unwrap();
        let new = live.poll(&active).unwrap();
        assert_eq!(new.revision, 2);
        assert!((new.config.solar.delta_t.on.get() - 7.0).abs() < 1e-6);
        assert_eq!(new.label, "revision 2 (ΔT on 7 K, alex)");
        assert!(live.poll(&new).is_none(), "picked up once");

        // A damaged revision 3: skipped, revision 2 stays.
        std::fs::write(store.dir().join("rev-000003.json"), "{").unwrap();
        assert!(live.poll(&new).is_none());
        // Restore of 1 (based on the newest, 3): back to the reference.
        store.restore(1, 3, "sam", 4).unwrap();
        let back = live.poll(&new).unwrap();
        assert_eq!(back.revision, 4);
        assert!((back.config.solar.delta_t.on.get() - 5.0).abs() < 1e-6);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn no_change_said() {
        assert_eq!(changes_line(&[]), "no field changed");
    }
}
