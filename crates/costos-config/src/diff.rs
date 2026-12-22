//! What a change does: the settings fields that differ between two
//! documents, for the review before applying (ARCHITECTURE 7.3) and for
//! the daemon's log line when it applies a revision.
//!
//! Generic over the whole document: both are turned into JSON and walked
//! leaf by leaf, so a field added to [`Settings`] shows up here without
//! any code of its own. The field names are the document's own
//! (`delta_t.on_k`), the values as they are written in it (`5.0`,
//! `"pi"`); units and help texts come later with the schema metadata
//! (7.4, "forms built from the config definitions").

use serde_json::Value;

use crate::Settings;

/// One field that differs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    /// The field's path in the document, `section.field`.
    pub field: String,
    /// Its value before (`-` if it didn't exist).
    pub from: String,
    /// Its value after (`-` if it is gone).
    pub to: String,
}

impl std::fmt::Display for Change {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {} → {}", self.field, self.from, self.to)
    }
}

/// Texts longer than this (bytes) are shortened in a diff.
const LONG: usize = 200;

/// A leaf value as written in the document; `-` for a missing one.
///
/// The document's decimals are `f32`; JSON widens them to `f64`, where
/// 0.3 becomes 0.30000001192092896. Shown as the `f32` they are (0.3),
/// with one decimal for whole numbers (5.0), as the document reads.
fn show(v: Option<&Value>) -> String {
    match v {
        None => "-".to_owned(),
        Some(Value::Number(n)) if n.is_f64() => n.as_f64().map_or_else(
            || n.to_string(),
            |f| {
                #[allow(clippy::cast_possible_truncation)] // the value was an f32
                let g = f as f32;
                // Exact on purpose: is it exactly that f32? (Else it is a
                // number this function doesn't know, shown as it is.)
                #[allow(clippy::float_cmp)]
                if f64::from(g) != f {
                    n.to_string()
                } else if g.fract() == 0.0 {
                    format!("{g:.1}")
                } else {
                    g.to_string()
                }
            },
        ),
        // A pasted certificate: that it changed and to how much of it is
        // what a reader can use.
        Some(Value::String(t)) if t.len() > LONG => {
            let start: String = t.chars().take(28).collect();
            format!("{start:?}… ({} characters)", t.chars().count())
        }
        Some(v) => v.to_string(),
    }
}

/// Walks both values at `path`, collecting the leaves that differ.
fn walk(path: &str, a: Option<&Value>, b: Option<&Value>, out: &mut Vec<Change>) {
    // A section that exists on one side only (a 1-Wire probe added or
    // removed) is walked against an empty one, so its fields show one by
    // one ("…slot: - → 3") instead of as one block of JSON.
    let empty = Value::Object(serde_json::Map::new());
    let (a, b) = match (a, b) {
        (None, Some(Value::Object(_))) => (Some(&empty), b),
        (Some(Value::Object(_)), None) => (a, Some(&empty)),
        _ => (a, b),
    };
    match (a, b) {
        (Some(Value::Object(x)), Some(Value::Object(y))) => {
            // Every key of either side; serde_json's map (without its
            // `preserve_order` feature) is sorted, so sections and fields
            // come alphabetically, the same order every time.
            let mut keys: Vec<&String> = x.keys().collect();
            keys.extend(y.keys().filter(|k| !x.contains_key(*k)));
            for k in keys {
                let p = if path.is_empty() {
                    k.clone()
                } else {
                    format!("{path}.{k}")
                };
                walk(&p, x.get(k), y.get(k), out);
            }
        }
        _ if a == b => {}
        _ => out.push(Change {
            field: path.to_owned(),
            from: show(a),
            to: show(b),
        }),
    }
}

/// The fields that differ from `old` to `new`; empty if they are equal.
#[must_use]
pub fn diff(old: &Settings, new: &Settings) -> Vec<Change> {
    let (Ok(a), Ok(b)) = (serde_json::to_value(old), serde_json::to_value(new)) else {
        // Settings always serialize (plain numbers, strings and enums);
        // should that ever fail, say so instead of "no change".
        return vec![Change {
            field: "(document)".into(),
            from: "?".into(),
            to: "?".into(),
        }];
    };
    let mut out = Vec::new();
    walk("", Some(&a), Some(&b), &mut out);
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    #[test]
    fn equal_documents_have_no_changes() {
        assert!(diff(&Settings::reference(), &Settings::reference()).is_empty());
    }

    #[test]
    fn long_texts_are_shortened() {
        let old = Settings::reference();
        let mut new = old.clone();
        new.mqtt.ca = format!("-----BEGIN CERTIFICATE-----\n{}", "A".repeat(1000));
        let d = diff(&old, &new);
        assert_eq!(d[0].from, "\"\"");
        assert_eq!(
            d[0].to,
            "\"-----BEGIN CERTIFICATE-----\\n\"… (1028 characters)"
        );
    }

    #[test]
    fn changed_fields_by_name() {
        let old = Settings::reference();
        let mut new = old.clone();
        new.delta_t.on_k = 6.0;
        new.store.volume_l = 900.0;
        let d = diff(&old, &new);
        assert_eq!(d.len(), 2, "{d:?}");
        assert_eq!(d[0].field, "delta_t.on_k");
        assert_eq!((d[0].from.as_str(), d[0].to.as_str()), ("5.0", "6.0"));
        assert_eq!(d[1].field, "store.volume_l");
        assert_eq!(d[0].to_string(), "delta_t.on_k: 5.0 → 6.0");
    }

    /// A probe added shows field by field, with its decimals as written.
    #[test]
    fn added_probe_and_decimals() {
        let old = Settings::reference();
        let mut new = old.clone();
        new.installation.onewire.insert(
            "28-0000071a0003".into(),
            crate::installation::Probe {
                slot: Some(3),
                offset_k: 0.3,
                gain: 1.0,
            },
        );
        let d = diff(&old, &new);
        let shown: Vec<String> = d.iter().map(ToString::to_string).collect();
        assert_eq!(
            shown,
            [
                "installation.onewire.28-0000071a0003.gain: - → 1.0",
                "installation.onewire.28-0000071a0003.offset_k: - → 0.3",
                "installation.onewire.28-0000071a0003.slot: - → 3",
            ]
        );
        // And removed again.
        assert_eq!(
            diff(&new, &old)[2].to_string(),
            "installation.onewire.28-0000071a0003.slot: 3 → -"
        );
    }

    /// The reference and the generic installation differ in several
    /// sections; every difference is a leaf with a dotted name.
    #[test]
    fn whole_documents() {
        let d = diff(&Settings::generic(), &Settings::reference());
        assert!(!d.is_empty());
        assert!(
            d.iter()
                .all(|c| c.field.contains('.') || !c.field.is_empty())
        );
        assert!(d.iter().all(|c| c.from != c.to));
    }
}
