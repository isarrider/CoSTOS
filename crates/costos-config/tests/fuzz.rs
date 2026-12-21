//! Fuzzing the settings document and a revision file (`costos-fuzz`).
//!
//! A revision is read at every start, after any power cut, and a backup's
//! settings come from a file someone uploads: whatever their bytes, reading
//! them must end in a value or an error, never a panic or a hang
//! (ARCHITECTURE 6.1, "no panics"; the daemon then keeps the outputs off
//! and reports the damaged revision, 6.3). Accepted documents must also
//! survive every conversion the daemon makes from them.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use costos_config::Settings;
use costos_config::store::Store;

const REFERENCE: &[u8] = include_bytes!("../reference.json");

/// The document: JSON → [`Settings`] → the control configuration, the
/// mail settings, back to JSON and in again (a round trip must not change
/// a valid document).
#[test]
fn fuzz_settings_document() {
    costos_fuzz::run("settings_document", &[REFERENCE], 4000, |bytes| {
        let Ok(text) = std::str::from_utf8(bytes) else {
            return false;
        };
        let Ok(s) = Settings::from_json(text) else {
            return false;
        };
        let ok = s.to_cycle_config().is_ok();
        if ok {
            let back = s.to_json().expect("a read document writes back");
            let again = Settings::from_json(&back).expect("and reads again");
            assert_eq!(again, s, "round trip changed a valid document");
        }
        ok
    });
}

/// A revision file in the store, as a power cut may leave it: the store
/// reads it, refuses it with a reason, and `latest_valid` falls back.
#[test]
fn fuzz_revision_file() {
    let dir = std::env::temp_dir().join(format!("costos-fuzz-rev-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let store = Store::open(&dir, 10).unwrap();
    let s = Settings::from_json(std::str::from_utf8(REFERENCE).unwrap()).unwrap();
    store.save(&s, 0, "fuzz", "seed", 1).unwrap();
    let name = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .find(|p| p.extension().is_some_and(|x| x == "json"))
        .unwrap();
    let seed = std::fs::read(&name).unwrap();
    costos_fuzz::run("revision_file", &[&seed], 1500, |bytes| {
        std::fs::write(&name, bytes).unwrap();
        let (found, _skipped) = store.latest_valid().unwrap();
        found.is_some()
    });
    let _ = std::fs::remove_dir_all(&dir);
}
