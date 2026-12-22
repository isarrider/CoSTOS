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

use crate::page::{InstallationForm, ProbeRow, Review, ReviewRow};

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

    /// The state directory (where the request files go).
    #[must_use]
    pub fn state_dir(&self) -> &Path {
        &self.state_dir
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
        self.save_draft_noted(settings, based_on, user, "")
    }

    /// The same, with a suggested note (restoring: "restore revision N"),
    /// which the review form shows filled in.
    pub fn save_draft_noted(
        &self,
        settings: &Settings,
        based_on: u64,
        user: &str,
        note: &str,
    ) -> Result<(), String> {
        self.store
            .save_draft(settings, based_on, user, note, unix_now())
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
            note: d.note.clone(),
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

    /// Where the long history is read from ([`crate::vmhistory`]): the
    /// metrics address of the revision in use and the metrics token.
    /// `None` without an address (no VictoriaMetrics set up).
    pub fn metrics_source(&self) -> Option<crate::vmhistory::Source> {
        let url = self.active().ok()?.settings.installation.metrics.url;
        if url.trim().is_empty() {
            return None;
        }
        Some(crate::vmhistory::Source {
            url,
            token: installation::read_token(&self.state_dir).ok().flatten(),
        })
    }

    /// Whether a metrics token is set.
    pub fn token_set(&self) -> bool {
        installation::read_token(&self.state_dir).is_ok_and(|t| t.is_some())
    }

    /// Sets (`Some`) or removes (`None`) the metrics token.
    pub fn set_token(&self, token: Option<&str>) -> Result<(), String> {
        installation::write_token(&self.state_dir, token).map_err(|e| e.to_string())
    }

    /// Whether a mail password is set (never what it is).
    #[must_use]
    pub fn mail_password_set(&self) -> bool {
        self.mail_password().is_some()
    }

    /// The mail password, for sending ([`crate::mail::send`]).
    #[must_use]
    pub fn mail_password(&self) -> Option<String> {
        installation::read_secret(&self.state_dir, costos_config::mail::PASSWORD_FILE)
            .ok()
            .flatten()
    }

    /// Whether an MQTT password is set (never what it is).
    #[must_use]
    pub fn mqtt_password_set(&self) -> bool {
        self.mqtt_password().is_some()
    }

    /// The MQTT password, for the connection test.
    #[must_use]
    pub fn mqtt_password(&self) -> Option<String> {
        installation::read_secret(&self.state_dir, costos_config::mqtt::PASSWORD_FILE)
            .ok()
            .flatten()
    }

    /// Sets (`Some`) or removes (`None`) the MQTT password.
    pub fn set_mqtt_password(&self, pw: Option<&str>) -> Result<(), String> {
        installation::write_secret(&self.state_dir, costos_config::mqtt::PASSWORD_FILE, pw)
            .map_err(|e| format!("the password: {e}"))
    }

    /// Sets (`Some`) or removes (`None`) the mail password.
    pub fn set_mail_password(&self, pw: Option<&str>) -> Result<(), String> {
        installation::write_secret(&self.state_dir, costos_config::mail::PASSWORD_FILE, pw)
            .map_err(|e| format!("the password: {e}"))
    }
}

/// The request file the web interface leaves for `costosd` when a user
/// acknowledges the alarms (W3). `costosd` looks for it every control
/// second ([`take_acknowledge`]), clears the latched alarms and the
/// inhibit, and removes it. A file rather than a call: the web side never
/// reaches into the control loop, and a request survives a restart of
/// either.
pub const ACKNOWLEDGE_FILE: &str = "acknowledge-alarms";

/// The request file for manual mode (ARCHITECTURE 7.1): a
/// [`ManualRequest`] as JSON, left by Settings → Manual mode and taken by
/// `costosd` within a second ([`take_manual`]), like the
/// acknowledgement.
pub const MANUAL_FILE: &str = "manual-request";

/// Longest manual mode, minutes: 12 h. It always ends by itself, so a
/// forgotten "on" or "off" can't hold for days (a forgotten "off" would
/// leave the collector stagnating through every sunny day).
pub const MANUAL_MAX_MINUTES: u32 = 720;

/// A manual-mode request.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ManualRequest {
    /// `None`: back to automatic now; `Some(p)`: the pump at `p` %
    /// (0 = off).
    pub percent: Option<u8>,
    /// For how long, 1 … [`MANUAL_MAX_MINUTES`] (ignored for automatic).
    pub minutes: u32,
    /// Who asked (the user, shown and logged).
    pub user: String,
}

impl ManualRequest {
    /// Checks the values; the daemon checks again on taking it.
    pub fn validate(&self) -> Result<(), String> {
        if self.percent.is_some_and(|p| p > 100) {
            return Err("the speed is 0 … 100 %".into());
        }
        if self.percent.is_some() && !(1..=MANUAL_MAX_MINUTES).contains(&self.minutes) {
            return Err(format!(
                "the duration is 1 … {MANUAL_MAX_MINUTES} minutes (it always ends by itself)"
            ));
        }
        Ok(())
    }
}

/// For `costosd`: takes a manual-mode request if one waits (removing the
/// file, so it acts once), checked; an unreadable one is an error.
#[must_use]
pub fn take_manual(state_dir: &Path) -> Option<Result<ManualRequest, String>> {
    let path = state_dir.join(MANUAL_FILE);
    let text = std::fs::read_to_string(&path).ok()?;
    std::fs::remove_file(&path).ok()?;
    Some(
        serde_json::from_str::<ManualRequest>(&text)
            .map_err(|e| format!("{}: {e}", path.display()))
            .and_then(|r| r.validate().map(|()| r)),
    )
}

/// The file that tells `costosd` "the clock was set by hand and is right
/// now" (the same name as `costosd`'s `clock::CLOCK_SET_FILE`; a test
/// there checks they agree). `costosd` releases the held metric samples
/// and removes it.
pub const CLOCK_SET_FILE: &str = "clock-set";

/// Writes `text` to `name` in `dir`, atomically (`costos_config::atomic`:
/// temporary file, `fsync`, rename, `fsync` of the directory), so the
/// reader never sees half a request.
fn write_request(dir: &Path, name: &str, text: &str) -> Result<(), String> {
    let path = dir.join(name);
    costos_config::atomic::write(&path, text.as_bytes())
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// A revision in the list: read, or its number and why it couldn't be.
pub type Listed = Result<Revision, (u64, String)>;

/// For `costosd`: takes the counters of a restored backup if they wait
/// ([`crate::backup::COUNTERS_REQUEST`]), removing the file.
#[must_use]
pub fn take_counters(state_dir: &Path) -> Option<Result<crate::backup::Counters, String>> {
    let path = state_dir.join(crate::backup::COUNTERS_REQUEST);
    let text = std::fs::read_to_string(&path).ok()?;
    std::fs::remove_file(&path).ok()?;
    Some(serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display())))
}

/// For `costosd`: takes an acknowledgement request if one waits, and
/// returns who made it (removing the file, so it acts once).
#[must_use]
pub fn take_acknowledge(state_dir: &Path) -> Option<String> {
    let path = state_dir.join(ACKNOWLEDGE_FILE);
    let who = std::fs::read_to_string(&path).ok()?;
    // Removed before acting: should removing fail, acting again every
    // second would be wrong; the caller logs the request once.
    std::fs::remove_file(&path).ok()?;
    let who = who.trim();
    Some(if who.is_empty() {
        "?".into()
    } else {
        who.to_owned()
    })
}

impl Doc {
    /// Asks `costosd` to acknowledge the alarms, as `user`.
    pub fn request_acknowledge(&self, user: &str) -> Result<(), String> {
        write_request(&self.state_dir, ACKNOWLEDGE_FILE, user)
    }

    /// Asks `costosd` for manual mode or automatic ([`ManualRequest`]).
    pub fn request_manual(&self, r: &ManualRequest) -> Result<(), String> {
        r.validate()?;
        let text = serde_json::to_string(r).map_err(|e| e.to_string())?;
        write_request(&self.state_dir, MANUAL_FILE, &text)
    }

    /// Hands counters from a backup to `costosd` ([`crate::backup`]).
    pub fn request_counters(&self, json: &str) -> Result<(), String> {
        write_request(&self.state_dir, crate::backup::COUNTERS_REQUEST, json)
    }

    /// Tells `costosd` the clock is right (set by hand), as `user`.
    pub fn confirm_clock(&self, user: &str) -> Result<(), String> {
        write_request(&self.state_dir, CLOCK_SET_FILE, user)
    }

    /// Every revision kept, newest first; one that can't be read is
    /// listed with the reason instead.
    pub fn revisions(&self) -> Result<Vec<Listed>, String> {
        let mut ns = self.store.revisions().map_err(|e| e.to_string())?;
        ns.sort_unstable_by(|a, b| b.cmp(a));
        Ok(ns
            .into_iter()
            .map(|n| self.store.load(n).map_err(|e| (n, e.to_string())))
            .collect())
    }

    /// One revision, and what it changed against the one before it (the
    /// list is empty for the first, or when the one before is gone).
    pub fn revision(&self, n: u64) -> Result<(Revision, Vec<costos_config::diff::Change>), String> {
        let r = self.store.load(n).map_err(|e| e.to_string())?;
        let changes = n
            .checked_sub(1)
            .filter(|p| *p > 0)
            .and_then(|p| self.store.load(p).ok())
            .map(|prev| diff(&prev.settings, &r.settings))
            .unwrap_or_default();
        Ok((r, changes))
    }

    /// Restoring revision `n`: its settings become the draft, based on
    /// the newest revision, so the review shows what restoring changes
    /// (and what needs a restart) before it applies. Replaces a waiting
    /// draft.
    pub fn restore_into_draft(&self, n: u64, user: &str) -> Result<(), String> {
        let old = self.store.load(n).map_err(|e| e.to_string())?;
        let newest = self.active()?.revision;
        if n == newest {
            return Err(format!("revision {n} is the one in use"));
        }
        self.save_draft_noted(
            &old.settings,
            newest,
            user,
            &format!("restore revision {n}"),
        )
    }
}

/// `YYYY-MM-DD HH:MM` in UTC from Unix seconds (the revisions page; the
/// time zone of the device isn't known here, so UTC, said so on the page).
#[must_use]
// The day count of a u64 Unix time is below 2^48, so none of the steps
// (all on i64) can overflow.
#[allow(clippy::arithmetic_side_effects)]
pub fn utc_text(unix: u64) -> String {
    // Days since 1970-01-01 to a civil date (Howard Hinnant's algorithm).
    let days = i64::try_from(unix / 86_400).unwrap_or(0);
    let secs = unix % 86_400;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}",
        secs / 3600,
        secs % 3600 / 60
    )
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

/// The sensors page's rows: every probe in the document and every one
/// seen on a bus, found-but-unassigned ones first, then by slot, then
/// the rest by ROM ID.
#[must_use]
pub fn probe_rows(i: &Installation, live: &[crate::snapshot::Probe]) -> Vec<ProbeRow> {
    let mut rows: Vec<ProbeRow> = i
        .onewire
        .iter()
        .map(|(rom, p)| ProbeRow {
            rom: rom.clone(),
            slot: p.slot,
            offset: offset_text(p.offset_k),
            gain: gain_text(p.gain),
            live: live.iter().find(|l| &l.rom == rom).cloned(),
            known: true,
        })
        .collect();
    for l in live {
        if !i.onewire.contains_key(&l.rom) {
            rows.push(ProbeRow {
                rom: l.rom.clone(),
                slot: None,
                offset: "0".into(),
                gain: "1".into(),
                live: Some(l.clone()),
                known: false,
            });
        }
    }
    let new_first = |r: &ProbeRow| (r.known, r.slot.is_none(), r.slot, r.rom.clone());
    rows.sort_by_key(new_first);
    rows
}

/// An offset as the form shows it: `0`, `0.3`, `-8` (no trailing zeros).
fn offset_text(k: f32) -> String {
    let t = format!("{k:.2}");
    let t = t.trim_end_matches('0').trim_end_matches('.');
    if t == "-0" { "0".into() } else { t.to_owned() }
}

/// A gain as the form shows it: `1`, `1.0123` (at most 4 decimals).
pub(crate) fn gain_text(g: f32) -> String {
    let t = format!("{g:.4}");
    t.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// A decimal from a form field (`0.3`, `-8`, also `0,3`), or a message.
fn decimal(v: &str, what: &str) -> Result<f32, String> {
    let t = v.trim().replace(',', ".");
    if t.is_empty() {
        return Ok(0.0);
    }
    t.parse::<f32>()
        .ok()
        .filter(|x| x.is_finite())
        .ok_or_else(|| format!("{what}: \"{}\" is not a number", v.trim()))
}

/// The posted sensors form applied to the document: each probe's slot
/// and offset, the ones ticked "forget" removed, a probe added by ROM ID,
/// and S1's offset. Returns the new probes and S1's offset; the document's
/// own validation then checks the ranges and that no slot is taken twice.
pub fn probes_from(
    fields: &[(String, String)],
    base: &Installation,
) -> Result<(Installation, f32), String> {
    let get = |k: &str| fields.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
    let mut i = base.clone();
    // Every probe that has a field on the page (known or found).
    let roms: Vec<String> = fields
        .iter()
        .filter_map(|(n, _)| n.strip_prefix("slot_").map(str::to_owned))
        .collect();
    for rom in roms {
        if get(&format!("forget_{rom}")).is_some() {
            i.onewire.remove(&rom);
            continue;
        }
        let slot = match get(&format!("slot_{rom}")).unwrap_or("") {
            "" => None,
            v => Some(
                v.parse::<u8>()
                    .map_err(|_| format!("{rom}: slot \"{v}\""))?,
            ),
        };
        let offset_k = decimal(
            get(&format!("offset_{rom}")).unwrap_or(""),
            &format!("{rom} offset"),
        )?;
        // Empty or not in the form (a page from before an update): no
        // gain, that is 1.
        let gain = match get(&format!("gain_{rom}")).map(str::trim) {
            None | Some("") => 1.0,
            Some(v) => decimal(v, &format!("{rom} gain"))?,
        };
        // A probe only found on a bus joins the document once it has a
        // slot or a correction; otherwise it stays just "found".
        let corrected = offset_k != 0.0 || (gain - 1.0).abs() > f32::EPSILON;
        if !i.onewire.contains_key(&rom) && slot.is_none() && !corrected {
            continue;
        }
        i.onewire.insert(
            rom,
            installation::Probe {
                slot,
                offset_k,
                gain,
            },
        );
    }
    let new_rom = get("new_rom").unwrap_or("").trim().to_ascii_lowercase();
    if !new_rom.is_empty() {
        if !installation::is_rom_id(&new_rom) {
            return Err(format!(
                "\"{new_rom}\" is not a ROM ID like 28-0123456789ab"
            ));
        }
        let slot = match get("new_slot").unwrap_or("") {
            "" => None,
            v => Some(v.parse::<u8>().map_err(|_| format!("slot \"{v}\""))?),
        };
        i.onewire.entry(new_rom).or_insert(installation::Probe {
            slot,
            offset_k: 0.0,
            gain: 1.0,
        });
    }
    let s1 = decimal(get("s1_offset").unwrap_or("0"), "S1 offset")?;
    Ok((i, s1))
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

    fn live(rom: &str, slot: Option<u8>, c: f32) -> crate::snapshot::Probe {
        crate::snapshot::Probe {
            rom: rom.into(),
            slot,
            celsius: Some(c),
            fault: None,
            verdict: Some("likely genuine".into()),
            family: None,
            notes: Vec::new(),
            present: true,
        }
    }

    fn pairs(v: &[(&str, &str)]) -> Vec<(String, String)> {
        v.iter()
            .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
            .collect()
    }

    /// Swapping a dead S3: the new probe (found on the bus) gets S3, the
    /// old one is forgotten; the new one starts without the old offset.
    #[test]
    fn swap_a_probe() {
        let (old, new) = ("28-0000071a0003", "28-0000071a00ff");
        let mut i = Installation::default();
        i.onewire.insert(
            old.into(),
            installation::Probe {
                slot: Some(3),
                offset_k: 0.4,
                gain: 1.0,
            },
        );
        // The old one is gone from the bus, the new one is found.
        let seen = [live(new, None, 54.3)];
        let rows = probe_rows(&i, &seen);
        assert_eq!(rows[0].rom, new, "found, not assigned first");
        assert!(!rows[0].known && rows[0].live.is_some());
        assert_eq!((rows[1].slot, rows[1].offset.as_str()), (Some(3), "0.4"));

        let f = pairs(&[
            (&format!("slot_{old}"), ""),
            (&format!("offset_{old}"), "0.4"),
            (&format!("forget_{old}"), "on"),
            (&format!("slot_{new}"), "3"),
            (&format!("offset_{new}"), ""),
            ("s1_offset", "8"),
        ]);
        let (j, s1) = probes_from(&f, &i).unwrap();
        assert!(!j.onewire.contains_key(old));
        assert_eq!(
            j.onewire[new],
            installation::Probe {
                slot: Some(3),
                offset_k: 0.0,
                gain: 1.0,
            }
        );
        assert!((s1 - 8.0).abs() < 1e-6);
    }

    /// A found probe left as "not used" doesn't enter the document; one
    /// added by ROM ID does (lower-cased); bad input names the field; a
    /// slot given twice is caught by the document's own validation.
    #[test]
    fn sensors_form_edges() {
        let i = Installation::default();
        let f = pairs(&[("slot_28-0000071a0001", ""), ("offset_28-0000071a0001", "")]);
        assert!(probes_from(&f, &i).unwrap().0.onewire.is_empty());

        let f = pairs(&[
            ("new_rom", " 28-0000071A0002 "),
            ("new_slot", "2"),
            ("s1_offset", "0,5"),
        ]);
        let (j, s1) = probes_from(&f, &i).unwrap();
        assert_eq!(j.onewire["28-0000071a0002"].slot, Some(2));
        assert!((s1 - 0.5).abs() < 1e-6);

        assert!(
            probes_from(&pairs(&[("new_rom", "28-xyz")]), &i)
                .unwrap_err()
                .contains("not a ROM ID")
        );
        let e = probes_from(
            &pairs(&[
                ("slot_28-0000071a0001", "2"),
                ("offset_28-0000071a0001", "warm"),
            ]),
            &i,
        );
        assert!(e.unwrap_err().contains("offset"));

        let f = pairs(&[("slot_28-0000071a0001", "2"), ("slot_28-0000071a0002", "2")]);
        let (j, _) = probes_from(&f, &i).unwrap();
        let mut s = Settings::reference();
        s.installation = j;
        assert!(
            s.to_cycle_config()
                .unwrap_err()
                .to_string()
                .contains("S2 is given to both")
        );
    }

    #[test]
    fn requests_and_dates() {
        let d = dir("req");
        let doc = Doc::open(&d, 10).unwrap();
        assert_eq!(take_manual(&d), None);
        let on = ManualRequest {
            percent: Some(40),
            minutes: 30,
            user: "alex".into(),
        };
        doc.request_manual(&on).unwrap();
        assert_eq!(take_manual(&d), Some(Ok(on)));
        assert_eq!(take_manual(&d), None, "acts once");
        let long = ManualRequest {
            percent: Some(0),
            minutes: MANUAL_MAX_MINUTES + 1,
            user: "alex".into(),
        };
        assert!(doc.request_manual(&long).is_err(), "always ends by itself");
        std::fs::write(
            d.join(MANUAL_FILE),
            r#"{"percent":101,"minutes":5,"user":"x"}"#,
        )
        .unwrap();
        assert!(
            matches!(take_manual(&d), Some(Err(_))),
            "checked again on taking"
        );
        let auto = ManualRequest {
            percent: None,
            minutes: 0,
            user: "alex".into(),
        };
        doc.request_manual(&auto).unwrap();
        assert_eq!(take_manual(&d), Some(Ok(auto)));
        assert_eq!(take_acknowledge(&d), None);
        doc.request_acknowledge("alex").unwrap();
        assert_eq!(take_acknowledge(&d).as_deref(), Some("alex"));
        assert_eq!(take_acknowledge(&d), None, "acts once");
        doc.confirm_clock("alex").unwrap();
        assert!(d.join(CLOCK_SET_FILE).exists());
        assert_eq!(utc_text(0), "1970-01-01 00:00");
        assert_eq!(utc_text(1_796_762_646), "2026-12-08 20:44");
        assert_eq!(utc_text(951_782_400), "2000-02-29 00:00", "leap day");
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// Restoring goes through the draft: revision 1's settings, based on
    /// the newest; the revision in use can't be "restored".
    #[test]
    fn restore_via_the_draft() {
        let d = dir("restore");
        let doc = Doc::open(&d, 10).unwrap();
        let store = Store::open(d.join("settings"), 10).unwrap();
        store
            .save(&Settings::reference(), 0, "costosd", "first", 1)
            .unwrap();
        let mut s = Settings::reference();
        s.delta_t.on_k = 7.0;
        store.save(&s, 1, "alex", "warmer", 2).unwrap();
        let (r, ch) = doc.revision(2).unwrap();
        assert_eq!((r.note.as_str(), ch.len()), ("warmer", 1));
        assert_eq!(doc.revisions().unwrap().len(), 2);
        assert!(
            doc.restore_into_draft(2, "alex")
                .unwrap_err()
                .contains("in use")
        );
        doc.restore_into_draft(1, "alex").unwrap();
        let rv = doc.review().unwrap().unwrap();
        assert_eq!((rv.based_on, rv.rows.len()), (2, 1));
        assert_eq!(rv.note, "restore revision 1");
        assert_eq!(rv.rows[0].to, "5.0");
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
