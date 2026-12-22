//! `keybindings.json`: the keybinding overrides both shells share (#2176,
//! the WebView's `domain/keybindings-file.ts`), in its Export/Import shape:
//! `{"$version": 1, "navigation.goUp": "Alt+Up", "edit.paste": null}`. Each
//! key but `$version` is a command id; a string is its shortcut (the
//! WebView's spelling), null unbinds it, an absent id follows its default.
//! `$version` is the default-shortcut ledger stamp
//! (`domain::keybinding_migration`).
//!
//! The file is a per-key document like `folder-views.json`
//! ([`KeyedDocument`]): writes merge only the commands changed, through the
//! platform's merge writer, seeded with the whole document so a recreated
//! file keeps its stamp; reads are empty merges, so a missing file is no
//! overrides (deleting it is a reset), and a file the merge refuses (not a
//! JSON object, blank, unreadable) is never adopted or written over.

use std::path::Path;

use explorer_platform::config_merge::{ConfigChanges, MergeError};
use serde_json::{Map, Value};

use crate::domain::keybinding_migration::{self, Legacy, VERSION_FIELD};
use crate::domain::keybindings::Overrides;
use crate::model::shared_config::{self, KeyedDocument};

pub const FILE_NAME: &str = "keybindings.json";

impl KeyedDocument for Overrides {
    fn parse(text: &str) -> Self {
        let mut object = shared_config::object_of_text(text);
        object.remove(VERSION_FIELD);
        keybinding_migration::stored_bindings(&Value::Object(object))
    }

    fn object(&self) -> Map<String, Value> {
        let mut object = document(self, 0);
        object.remove(VERSION_FIELD);
        object
    }
}

pub use crate::domain::keybindings::document;

/// What a launch adopts from the file.
#[derive(Debug)]
pub struct Loaded {
    pub bindings: Overrides,
    pub version: u64,
    /// Why the file could not be used; it was left as it is. Otherwise it
    /// holds the legacy overrides now, so the store may stop keeping them.
    pub error: Option<MergeError>,
}

/// Startup (`keybindingsStore.init`): reads the file, runs the ledger over
/// it with `legacy` merged in once (`plan_load`), and writes back the stamp
/// and the filled overrides when the plan says so. A file the merge refuses
/// keeps the defaults and is not written; the legacy overrides stay where
/// they are for the next launch. A write that fails keeps the plan's
/// bindings in this session, also leaving the legacy in place.
pub fn load(path: &Path, legacy: Option<&Legacy>) -> Loaded {
    let text = match shared_config::merge_at(path, &ConfigChanges::default()) {
        Ok(text) => text,
        Err(e) => {
            return Loaded {
                bindings: Overrides::new(),
                // A file made later is seeded at the legacy stamp, so the
                // ledger's pins still apply to it.
                version: legacy.map_or(keybinding_migration::CURRENT_VERSION, |l| l.version),
                error: Some(e),
            };
        }
    };
    let file = (!text.is_empty()).then(|| shared_config::object_of_text(&text));
    let plan = keybinding_migration::plan_load(file.as_ref(), legacy);
    if !plan.write {
        return Loaded {
            bindings: plan.bindings,
            version: plan.version,
            error: None,
        };
    }
    let changes = ConfigChanges {
        set: Map::from_iter([(VERSION_FIELD.to_string(), Value::from(plan.version))]),
        fill: plan.bindings.object(),
        seed: Some(document(&plan.bindings, plan.version)),
        ..ConfigChanges::default()
    };
    match shared_config::merge_at(path, &changes) {
        Ok(text) => Loaded {
            bindings: Overrides::parse(&text),
            version: plan.version,
            error: None,
        },
        Err(e) => Loaded {
            bindings: plan.bindings,
            version: plan.version,
            error: Some(e),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn file(dir: &tempfile::TempDir) -> std::path::PathBuf {
        dir.path().join(FILE_NAME)
    }

    fn on_disk(path: &Path) -> Value {
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
    }

    #[test]
    fn the_document_is_the_stamp_and_the_overrides_and_reads_back_to_them() {
        let bindings: Overrides = [
            ("navigation.goUp".to_string(), Some("Alt+M M".to_string())),
            ("edit.copy".to_string(), None),
        ]
        .into();
        let doc = document(&bindings, 3);
        assert_eq!(
            Value::Object(doc.clone()),
            json!({"$version": 3, "navigation.goUp": "Alt+M M", "edit.copy": null})
        );
        assert_eq!(Overrides::parse(&Value::Object(doc).to_string()), bindings);
        // A binding named `$version` never shadows the stamp.
        let odd: Overrides = [("$version".to_string(), Some("F9".to_string()))].into();
        assert_eq!(Value::Object(document(&odd, 1)), json!({"$version": 1}));
    }

    #[test]
    fn a_fresh_install_is_stamped_and_a_current_file_is_not_rewritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = file(&dir);
        let loaded = load(&path, None);
        assert!(loaded.bindings.is_empty() && loaded.error.is_none());
        assert_eq!(
            on_disk(&path),
            json!({"$version": keybinding_migration::CURRENT_VERSION})
        );
        let text = format!(
            "{{\"$version\": {}, \"edit.copy\": \"F5\"}}",
            keybinding_migration::CURRENT_VERSION
        );
        std::fs::write(&path, &text).unwrap();
        let loaded = load(&path, None);
        assert_eq!(loaded.bindings["edit.copy"].as_deref(), Some("F5"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text, "untouched");
    }

    #[test]
    fn a_file_that_is_not_an_object_keeps_the_defaults_and_is_left_alone() {
        for text in ["{ not json", "[1, 2]", "\"text\"", "   "] {
            let dir = tempfile::tempdir().unwrap();
            let path = file(&dir);
            std::fs::write(&path, text).unwrap();
            let legacy = Legacy {
                bindings: [("navigation.goUp".to_string(), Some("F2".to_string()))].into(),
                version: 1,
            };
            let loaded = load(&path, Some(&legacy));
            assert!(loaded.bindings.is_empty(), "{text:?}");
            assert!(loaded.error.is_some(), "{text:?}");
            assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        }
    }

    /// A blank file is refused, but the session keeps the legacy stamp: the
    /// file its first edit seeds is stamped there, so the next launch still
    /// pins what that stamp lacks. With no legacy, the stamp is current.
    #[test]
    fn a_blank_file_keeps_the_legacy_stamp_for_the_file_seeded_later() {
        let dir = tempfile::tempdir().unwrap();
        let path = file(&dir);
        std::fs::write(&path, "  \n").unwrap();
        assert_eq!(
            load(&path, None).version,
            keybinding_migration::CURRENT_VERSION
        );
        let loaded = load(&path, Some(&Legacy::default()));
        assert!(loaded.error.is_some());
        assert_eq!(loaded.version, 0);
        let edit: Overrides = [("edit.copy".to_string(), Some("F5".to_string()))].into();
        let first_edit = ConfigChanges {
            set: edit.object(),
            seed: Some(document(&edit, loaded.version)),
            ..ConfigChanges::default()
        };
        shared_config::merge_at(&path, &first_edit).unwrap();
        let next = load(&path, None);
        assert_eq!(next.bindings["edit.copy"].as_deref(), Some("F5"));
        assert_eq!(
            next.bindings["view.toggleSidebar"].as_deref(),
            Some("Alt+M B"),
            "pinned"
        );
    }

    #[test]
    fn legacy_overrides_fill_a_file_another_shell_wrote_and_the_file_wins() {
        let dir = tempfile::tempdir().unwrap();
        let path = file(&dir);
        let v = keybinding_migration::CURRENT_VERSION;
        std::fs::write(&path, json!({"$version": v, "a": "F3"}).to_string()).unwrap();
        let legacy = Legacy {
            bindings: [
                ("a".to_string(), Some("F2".to_string())),
                ("b".to_string(), None),
            ]
            .into(),
            version: 0,
        };
        let loaded = load(&path, Some(&legacy));
        assert!(loaded.error.is_none());
        assert_eq!(on_disk(&path), json!({"$version": v, "a": "F3", "b": null}));
        assert_eq!(
            loaded.bindings,
            Overrides::parse(&on_disk(&path).to_string())
        );
    }
}
