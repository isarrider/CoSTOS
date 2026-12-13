//! The settings document as the web interface reads and edits it
//! (ARCHITECTURE 7.3, 10.2 W2).
//!
//! **One store, two writers.** The web interface and `costosd` work on the
//! same revision store in the state directory (`costos_config::store`).
//! The store was made for that: every write is atomic, a draft names the
//! revision it was made from, and applying a draft that someone else
//! overtook is refused ("reload and decide again") instead of silently
//! overwriting their change. `costosd` notices a new revision at its next
//! control second (`settings::Live`), so the web side never talks to the
//! control loop directly.
//!
//! **Draft → review → apply.** A settings page never changes the settings
//! in use. Saving a form writes the draft (validated in full, so a draft
//! is always a usable document); the review page shows its changes
//! against the revision in use, marks the ones that need a restart, and
//! applying turns it into the next revision with the user as author and
//! their note.
//!
//! **The token** is the one installation value outside the document
//! (`costos_config::installation`): set and removed here, never shown.

use std::io;
use std::path::{Path, PathBuf};

use costos_config::Settings;
use costos_config::diff::diff;
use costos_config::installation::{self, Installation};
use costos_config::store::{Draft, Revision, Store, StoreError};

use crate::page::{InstallationForm, Review, ReviewRow};

/// The settings store of the state directory.
pub struct Doc {
    store: Store,
    state_dir: PathBuf,
}

/// Unix seconds now.
fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Whose and when, for the review page.
fn by(d: &Draft) -> String {
    let ago = unix_now().saturating_sub(d.saved_at);
    let when = match ago {
        0..60 => "just now".to_owned(),
        60..3600 => format!("{} min ago", ago / 60),
        3600..86_400 => format!("{} h ago", ago / 3600),
        _ => format!("{} days ago", ago / 86_400),
    };
    format!("{} ({when})", d.author)
}

impl Doc {
    /// Opens the store `costosd` uses: `settings/` in the state directory,
    /// keeping `keep` revisions (the same number `costosd` keeps).
    pub fn open(state_dir: &Path, keep: usize) -> io::Result<Self> {
        Ok(Self {
            store: Store::open(state_dir.join("settings"), keep)?,
            state_dir: state_dir.to_owned(),
        })
    }

    /// The revision in use: the newest that reads and validates, as
    /// `costosd` picks it.
    pub fn active(&self) -> Result<Revision, String> {
        match self.store.latest_valid() {
            Ok((Some(r), _)) => Ok(r),
            Ok((None, _)) => Err("no usable settings revision yet (has costosd started?)".into()),
            Err(e) => Err(format!("settings: {e}")),
        }
    }

    /// `revision N (note, author)`, the same label the overview's footer
    /// shows.
    pub fn active_label(&self) -> String {
        self.active().map_or_else(
            |e| e,
            |r| format!("revision {} ({}, {})", r.revision, r.note, r.author),
        )
    }

    /// The draft, if one waits (a damaged one counts as none here; the
    /// next save replaces it).
    pub fn draft(&self) -> Option<Draft> {
        self.store.draft().ok().flatten()
    }

    /// What a page edits: the draft if one waits (so two pages' edits add
    /// up), else the revision in use, with the revision it is based on.
    pub fn editing(&self) -> Result<(Settings, u64), String> {
        if let Some(d) = self.draft() {
            return Ok((d.settings, d.based_on));
        }
        let r = self.active()?;
        Ok((r.settings, r.revision))
    }

    /// Saves `settings` as the draft by `user`. Refused (with the reason
    /// naming the field) if the document doesn't validate.
    pub fn save_draft(&self, settings: &Settings, based_on: u64, user: &str) -> Result<(), String> {
        self.store
            .save_draft(settings, based_on, user, "", unix_now())
            .map(|_| ())
            .map_err(|e| match e {
                StoreError::Invalid(e) => e.to_string(),
                e => e.to_string(),
            })
    }

    /// The review: the draft's changes against the revision in use, each
    /// marked when it only applies at a restart. `Ok(None)`: no draft.
    pub fn review(&self) -> Result<Option<Review>, String> {
        let Some(d) = self.draft() else {
            return Ok(None);
        };
        let active = self.active()?;
        let restart: Vec<String> = installation::restart_changes(&active.settings, &d.settings)
            .into_iter()
            .map(|c| c.field)
            .collect();
        let rows = diff(&active.settings, &d.settings)
            .into_iter()
            .map(|c| ReviewRow {
                restart: restart.contains(&c.field),
                field: c.field,
                from: c.from,
                to: c.to,
            })
            .collect();
        Ok(Some(Review {
            by: by(&d),
            based_on: d.based_on,
            newest: active.revision,
            rows,
        }))
    }

    /// Applies the draft as `user` with `note`: it becomes the next
    /// revision. Returns its number and whether it restarts `costosd`.
    pub fn apply(&self, user: &str, note: &str) -> Result<(u64, bool), String> {
        let d = self.draft().ok_or("there is no draft")?;
        let active = self.active()?;
        let restart = !installation::restart_changes(&active.settings, &d.settings).is_empty();
        let note = if note.trim().is_empty() {
            "changed on the web interface"
        } else {
            note.trim()
        };
        // The draft carries author and note into the revision: saved once
        // more with the user who applies it and their note.
        self.store
            .save_draft(&d.settings, d.based_on, user, note, d.saved_at)
            .map_err(|e| e.to_string())?;
        let rev = self.store.apply_draft(unix_now()).map_err(|e| match e {
            StoreError::Stale { latest, .. } => format!(
                "revision {latest} was applied since this draft was made: discard it and edit again"
            ),
            e => e.to_string(),
        })?;
        Ok((rev.revision, restart))
    }

    /// Removes the draft.
    pub fn discard(&self) -> Result<(), String> {
        self.store.discard_draft().map_err(|e| e.to_string())
    }

    /// Whether a metrics token is set.
    pub fn token_set(&self) -> bool {
        installation::read_token(&self.state_dir).is_ok_and(|t| t.is_some())
    }

    /// Sets (`Some`) or removes (`None`) the metrics token.
    pub fn set_token(&self, token: Option<&str>) -> Result<(), String> {
        installation::write_token(&self.state_dir, token).map_err(|e| e.to_string())
    }
}

/// The form's fields from the document.
#[must_use]
pub fn form_of(i: &Installation) -> InstallationForm {
    InstallationForm {
        csrf: String::new(),
        web: i.web.clone(),
        history_days: i.history_days.to_string(),
        metrics_url: i.metrics.url.clone(),
        raw_hours: i.metrics.raw_hours.to_string(),
        buffer_mb: i.metrics.buffer_mb.to_string(),
        clock_wait: i.metrics.clock_wait.then(|| "on".into()),
        pwm_hz: i.pwm_hz.to_string(),
    }
}

/// A whole number from a form field, or a message naming it.
fn number(v: &str, what: &str) -> Result<u32, String> {
    v.trim()
        .parse()
        .map_err(|_| format!("{what}: \"{}\" is not a whole number", v.trim()))
}

/// The installation section with the form's values; the probes are not
/// on this form and stay as they are. The ranges are checked by the
/// document's own validation when the draft is saved.
pub fn installation_from(
    f: &InstallationForm,
    base: &Installation,
) -> Result<Installation, String> {
    let mut i = base.clone();
    i.web = f.web.trim().to_owned();
    i.history_days = number(&f.history_days, "History, days")?;
    i.metrics.url = f.metrics_url.trim().to_owned();
    i.metrics.raw_hours = number(&f.raw_hours, "Hours uncompressed")?;
    i.metrics.buffer_mb = number(&f.buffer_mb, "Buffer, MB")?;
    i.metrics.clock_wait = f.clock_wait.is_some();
    i.pwm_hz = number(&f.pwm_hz, "PWM frequency")?;
    Ok(i)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("costos-web-doc-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// Edit → review → apply, as two pages and a second writer would.
    #[test]
    fn draft_review_apply() {
        let d = dir("flow");
        let doc = Doc::open(&d, 10).unwrap();
        assert!(doc.active().is_err(), "before the first revision");
        // costosd's first start saves the reference as revision 1.
        Store::open(d.join("settings"), 10)
            .unwrap()
            .save(&Settings::reference(), 0, "costosd", "first", 1)
            .unwrap();
        assert!(doc.review().unwrap().is_none());

        let (mut s, base) = doc.editing().unwrap();
        assert_eq!(base, 1);
        let mut f = form_of(&s.installation);
        f.pwm_hz = "1000".into();
        f.clock_wait = None;
        s.installation = installation_from(&f, &s.installation).unwrap();
        doc.save_draft(&s, base, "alex").unwrap();

        let r = doc.review().unwrap().unwrap();
        assert_eq!(r.rows.len(), 2);
        let pwm = r
            .rows
            .iter()
            .find(|x| x.field == "installation.pwm_hz")
            .unwrap();
        assert!(pwm.restart);
        assert_eq!((pwm.from.as_str(), pwm.to.as_str()), ("500", "1000"));

        // A second page edits on top of the draft, not the revision.
        let (s2, _) = doc.editing().unwrap();
        assert_eq!(s2.installation.pwm_hz, 1000);

        let (n, restart) = doc.apply("alex", "  pump asks for 1 kHz ").unwrap();
        assert_eq!((n, restart), (2, true));
        let rev = doc.active().unwrap();
        assert_eq!(
            (rev.author.as_str(), rev.note.as_str()),
            ("alex", "pump asks for 1 kHz")
        );
        assert!(doc.draft().is_none());
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// A draft that someone else overtook is refused, not applied over
    /// their change; a bad value never becomes a draft.
    #[test]
    fn stale_and_invalid() {
        let d = dir("stale");
        let doc = Doc::open(&d, 10).unwrap();
        let store = Store::open(d.join("settings"), 10).unwrap();
        store
            .save(&Settings::reference(), 0, "costosd", "first", 1)
            .unwrap();
        let (mut s, base) = doc.editing().unwrap();
        s.installation.history_days = 14;
        doc.save_draft(&s, base, "alex").unwrap();
        // Someone applies revision 2 meanwhile.
        let mut other = Settings::reference();
        other.delta_t.on_k = 6.0;
        store.save(&other, 1, "sam", "other", 2).unwrap();
        let r = doc.review().unwrap().unwrap();
        assert_eq!((r.based_on, r.newest), (1, 2));
        assert!(
            doc.apply("alex", "")
                .unwrap_err()
                .contains("revision 2 was applied")
        );
        doc.discard().unwrap();

        let mut bad = s.clone();
        bad.installation.pwm_hz = 5000;
        assert!(
            doc.save_draft(&bad, 2, "alex")
                .unwrap_err()
                .contains("pwm_hz")
        );
        let f = InstallationForm {
            history_days: "a week".into(),
            ..form_of(&s.installation)
        };
        assert!(
            installation_from(&f, &s.installation)
                .unwrap_err()
                .contains("History")
        );
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn token() {
        let d = dir("token");
        let doc = Doc::open(&d, 10).unwrap();
        assert!(!doc.token_set());
        doc.set_token(Some("abc")).unwrap();
        assert!(doc.token_set());
        doc.set_token(None).unwrap();
        assert!(!doc.token_set());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
