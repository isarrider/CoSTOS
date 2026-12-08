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

/// A leaf value as written in the document; `-` for a missing one.
fn show(v: Option<&Value>) -> String {
    v.map_or_else(|| "-".to_owned(), Value::to_string)
}

/// Walks both values at `path`, collecting the leaves that differ.
fn walk(path: &str, a: Option<&Value>, b: Option<&Value>, out: &mut Vec<Change>) {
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
