//! Versioned default-shortcut changes (`domain/keybinding-migration.ts`,
//! #2104, #2105).
//!
//! Overrides persist only what the user changed; every other command
//! follows the registry default. Changing a default in code would rebind
//! that command on every existing profile at its next launch, so each
//! changed default is recorded here with its PREVIOUS value.
//! `keybindings.json` keeps a version stamp beside the overrides
//! ([`VERSION_FIELD`], #2176; `model::keybindings_file`). The
//! first load that finds a stamp below an entry's version pins that
//! previous default as an override on an existing profile (unless it
//! already overrides the command); a fresh profile pins nothing and keeps
//! the new default. Either way the stamp is raised, so this runs once.
//! Reset to Default then applies the new default.
//!
//! WHEN A DEFAULT SHORTCUT CHANGES: the WebView adds an entry to its
//! ledger; add the same entry here (`webview_settings_drift` fails until
//! both agree). A change that keeps the old keys as fixed second ones
//! (`commands::ALT_SHORTCUTS`, #2495) needs no entry.

use crate::domain::keybindings::Overrides;

/// One command whose default shortcut changed in a given ledger version.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DefaultChange {
    /// Applies to profiles whose stored stamp is strictly below this.
    pub version: u64,
    /// The WebView command id (`view.toggleSidebar`).
    pub command: &'static str,
    /// The default before the change, in the WebView's spelling ("Alt+M B");
    /// `None` when the command had none (pinned as unbound).
    pub previous: Option<&'static str>,
}

/// The ledger (`KEYBINDING_DEFAULT_CHANGES`). Append only; never renumber
/// or remove a shipped entry.
pub const DEFAULT_CHANGES: &[DefaultChange] = &[
    // #2104: VSCode's defaults for the closest workbench actions.
    DefaultChange {
        version: 1,
        command: "view.toggleSidebar",
        previous: Some("Alt+M B"),
    },
    DefaultChange {
        version: 1,
        command: "general.openTerminal",
        previous: Some("Alt+M T"),
    },
    DefaultChange {
        version: 1,
        command: "view.toggleScmPanel",
        previous: Some("Alt+M G"),
    },
    DefaultChange {
        version: 1,
        command: "view.toggleMillerColumns",
        previous: Some("Alt+M E"),
    },
    DefaultChange {
        version: 1,
        command: "general.openKeybindings",
        previous: None,
    },
    DefaultChange {
        version: 1,
        command: "view.switchTheme",
        previous: None,
    },
    DefaultChange {
        version: 1,
        command: "recent.openRecent",
        previous: None,
    },
];

/// The highest version in `changes` (0 for none).
pub const fn target_version(changes: &[DefaultChange]) -> u64 {
    let mut max = 0;
    let mut i = 0;
    while i < changes.len() {
        if changes[i].version > max {
            max = changes[i].version;
        }
        i += 1;
    }
    max
}

/// `CURRENT_KEYBINDINGS_VERSION`.
pub const CURRENT_VERSION: u64 = target_version(DEFAULT_CHANGES);

/// What a load does to the stored overrides and stamp.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Migration {
    pub bindings: Overrides,
    pub version: u64,
    /// False when nothing needs persisting.
    pub changed: bool,
}

/// Stored overrides as a map (`storedBindings`): a value that is not an
/// object holds no overrides, and an entry that is neither a string nor
/// `null` is dropped, so one hand-edited entry cannot reset the rest.
pub fn stored_bindings(raw: &serde_json::Value) -> Overrides {
    let Some(map) = raw.as_object() else {
        return Overrides::new();
    };
    map.iter()
        .filter_map(|(k, v)| match v {
            serde_json::Value::Null => Some((k.clone(), None)),
            serde_json::Value::String(s) => Some((k.clone(), Some(s.clone()))),
            _ => None,
        })
        .collect()
}

/// A stored stamp, or 0 when absent or unusable (`storedKeybindingsVersion`):
/// re-pinning is harmless (existing overrides win), skipping a pin rebinds
/// the user's keys. A fraction is floored; a value past `u64` saturates,
/// which keeps it above every ledger version, as the WebView's would be.
pub fn stored_version(raw: Option<&serde_json::Value>) -> u64 {
    match raw.and_then(serde_json::Value::as_f64) {
        Some(v) if v.is_finite() && v >= 0.0 => v.floor() as u64,
        _ => 0,
    }
}

/// `migrateKeybindings` over the shipped ledger.
pub fn migrate(bindings: &Overrides, stored: u64, existing_install: bool) -> Migration {
    migrate_with(bindings, stored, existing_install, DEFAULT_CHANGES)
}

/// Pins previous defaults for an existing profile, or only stamps a fresh
/// one. A stamp at or above the ledger's (one from a newer build too)
/// changes nothing and is never lowered. Pure.
pub fn migrate_with(
    bindings: &Overrides,
    stored: u64,
    existing_install: bool,
    changes: &[DefaultChange],
) -> Migration {
    let target = target_version(changes);
    if stored >= target {
        return Migration {
            bindings: bindings.clone(),
            version: stored,
            changed: false,
        };
    }
    let mut next = bindings.clone();
    if existing_install {
        for change in changes.iter().filter(|c| c.version > stored) {
            next.entry(change.command.to_string())
                .or_insert_with(|| change.previous.map(str::to_string));
        }
    }
    Migration {
        bindings: next,
        version: target,
        changed: true,
    }
}

/// `keybindings.json`'s ledger stamp key (`KEYBINDINGS_VERSION_FIELD`); `$`
/// keeps it apart from every command id.
pub const VERSION_FIELD: &str = "$version";

/// The keybindings this shell kept before `keybindings.json` (#2176): the
/// `keybindings` entry of `gpui-state.json` and the stamp file beside it,
/// the shell's `LegacyKeybindings`. Present when either exists, or when the
/// store could not be read (an existing profile all the same).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Legacy {
    pub bindings: Overrides,
    pub version: u64,
}

/// What a window adopts from `keybindings.json` at startup
/// (`KeybindingsLoadPlan`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadPlan {
    pub bindings: Overrides,
    pub version: u64,
    /// Whether to write back: [`VERSION_FIELD`] set to `version` and
    /// `bindings` filled where the file lacks them, so the file wins for
    /// every command it holds. False when the file is already current.
    pub write: bool,
}

/// `planKeybindingsLoad`: `file` is the parsed file, `None` when it is
/// missing; `legacy` is merged in once (it seeds a missing file and fills
/// commands an existing one lacks). Neither present is a fresh install: the
/// current defaults and a stamp. Pure.
pub fn plan_load(
    file: Option<&serde_json::Map<String, serde_json::Value>>,
    legacy: Option<&Legacy>,
) -> LoadPlan {
    let mut bindings = legacy.map(|l| l.bindings.clone()).unwrap_or_default();
    let stamp = match (file, legacy) {
        (Some(file), _) => {
            bindings.extend(stored_bindings(&serde_json::Value::Object(file.clone())));
            bindings.remove(VERSION_FIELD);
            stored_version(file.get(VERSION_FIELD))
        }
        (None, Some(legacy)) => legacy.version,
        (None, None) => 0,
    };
    let migrated = migrate(&bindings, stamp, file.is_some() || legacy.is_some());
    LoadPlan {
        write: file.is_none() || legacy.is_some() || migrated.changed,
        bindings: migrated.bindings,
        version: migrated.version,
    }
}

#[cfg(test)]
mod tests {
    //! The cases of `tests/domain/keybinding-migration.test.ts`, one by one.
    use super::*;
    use serde_json::json;

    const LEDGER: &[DefaultChange] = &[
        DefaultChange {
            version: 1,
            command: "a",
            previous: Some("Alt+M A"),
        },
        DefaultChange {
            version: 1,
            command: "b",
            previous: None,
        },
        DefaultChange {
            version: 2,
            command: "c",
            previous: Some("Alt+M C"),
        },
    ];

    fn ov(pairs: &[(&str, Option<&str>)]) -> Overrides {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.map(str::to_string)))
            .collect()
    }

    #[test]
    fn leaves_a_fresh_install_on_the_new_defaults_and_stamps_it() {
        assert_eq!(
            migrate_with(&ov(&[]), 0, false, LEDGER),
            Migration {
                bindings: ov(&[]),
                version: 2,
                changed: true
            }
        );
    }

    #[test]
    fn pins_every_previous_default_including_unbound_ones_on_an_existing_install() {
        assert_eq!(
            migrate_with(&ov(&[("other", Some("Ctrl+Q"))]), 0, true, LEDGER).bindings,
            ov(&[
                ("other", Some("Ctrl+Q")),
                ("a", Some("Alt+M A")),
                ("b", None),
                ("c", Some("Alt+M C")),
            ])
        );
    }

    #[test]
    fn keeps_the_users_own_override_or_explicit_unbind_of_a_changed_command() {
        assert_eq!(
            migrate_with(&ov(&[("a", Some("Ctrl+9")), ("c", None)]), 0, true, LEDGER).bindings,
            ov(&[("a", Some("Ctrl+9")), ("b", None), ("c", None)])
        );
    }

    #[test]
    fn pins_only_the_changes_the_stored_stamp_has_not_seen() {
        assert_eq!(
            migrate_with(&ov(&[]), 1, true, LEDGER),
            Migration {
                bindings: ov(&[("c", Some("Alt+M C"))]),
                version: 2,
                changed: true
            }
        );
    }

    #[test]
    fn runs_once_a_current_or_newer_stamp_changes_nothing_and_is_not_lowered() {
        assert_eq!(
            migrate_with(&ov(&[("x", Some("F1"))]), 2, true, LEDGER),
            Migration {
                bindings: ov(&[("x", Some("F1"))]),
                version: 2,
                changed: false
            }
        );
        assert_eq!(
            migrate_with(&ov(&[]), 7, true, LEDGER),
            Migration {
                bindings: ov(&[]),
                version: 7,
                changed: false
            }
        );
    }

    #[test]
    fn treats_a_corrupt_stored_value_as_no_overrides() {
        for stored in [json!(null), json!([]), json!("Alt+M B"), json!(3)] {
            let bindings = stored_bindings(&stored);
            assert_eq!(
                migrate_with(&bindings, 0, true, LEDGER).bindings,
                ov(&[("a", Some("Alt+M A")), ("b", None), ("c", Some("Alt+M C"))]),
                "{stored}"
            );
            assert_eq!(
                migrate_with(&bindings, 2, true, LEDGER).bindings,
                ov(&[]),
                "{stored}"
            );
        }
    }

    #[test]
    fn a_wrongly_typed_entry_is_dropped_and_the_rest_kept() {
        assert_eq!(
            stored_bindings(&json!({"a": 42, "b": null, "c": "F2"})),
            ov(&[("b", None), ("c", Some("F2"))])
        );
    }

    #[test]
    fn reads_a_stored_stamp_as_the_webview_does() {
        // NaN and Infinity cannot be stored in JSON; anything that is not a
        // finite, non-negative number reads as 0.
        let cases = [
            (None, 0),
            (Some(json!(null)), 0),
            (Some(json!("3")), 0),
            (Some(json!(-1)), 0),
            (Some(json!(2.7)), 2),
            (Some(json!(3)), 3),
            (Some(json!(1e30)), u64::MAX),
        ];
        for (raw, expected) in cases {
            assert_eq!(stored_version(raw.as_ref()), expected, "{raw:?}");
        }
    }

    #[test]
    fn the_shipped_ledger_names_each_command_once_per_version_and_starts_at_1() {
        let mut keys: Vec<(u64, &str)> = DEFAULT_CHANGES
            .iter()
            .map(|c| (c.version, c.command))
            .collect();
        let total = keys.len();
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), total);
        const { assert!(CURRENT_VERSION >= 1) };
    }

    #[test]
    fn every_ledger_entry_records_a_real_default_change() {
        // `command-definitions.test.ts` (#2104): the command exists and its
        // default today is not the pinned previous one.
        use crate::domain::commands::{display_shortcut, COMMANDS};
        for change in DEFAULT_CHANGES {
            let spec = COMMANDS
                .iter()
                .find(|c| c.key == change.command)
                .unwrap_or_else(|| panic!("ledger names unknown command {}", change.command));
            let now = spec.shortcut.map(display_shortcut);
            assert_ne!(now.as_deref(), change.previous, "{}", change.command);
        }
    }

    /// The cases of `tests/domain/keybindings-file.test.ts`
    /// `planKeybindingsLoad`, over the shipped ledger. A plan's write is
    /// `$version` set and the bindings filled ([`applied`]).
    mod plan {
        use super::*;
        use serde_json::{Map, Value};

        const V: u64 = CURRENT_VERSION;

        fn obj(v: Value) -> Map<String, Value> {
            v.as_object().unwrap().clone()
        }

        /// The file after `plan`'s write lands on `file` (`applyConfigChanges`).
        fn applied(file: Value, plan: &LoadPlan) -> Value {
            assert!(plan.write, "the plan writes");
            let mut out = obj(file);
            out.insert(VERSION_FIELD.into(), json!(plan.version));
            for (k, v) in &plan.bindings {
                out.entry(k.clone()).or_insert_with(|| json!(v));
            }
            Value::Object(out)
        }

        fn legacy(bindings: &[(&str, Option<&str>)], version: u64) -> Legacy {
            Legacy {
                bindings: ov(bindings),
                version,
            }
        }

        #[test]
        fn adopts_a_current_file_as_it_is_with_nothing_to_write() {
            let file = obj(json!({"$version": V, "navigation.goUp": "F2"}));
            assert_eq!(
                plan_load(Some(&file), None),
                LoadPlan {
                    bindings: ov(&[("navigation.goUp", Some("F2"))]),
                    version: V,
                    write: false
                }
            );
        }

        #[test]
        fn never_lowers_a_newer_shells_stamp() {
            let file = obj(json!({"$version": V + 5}));
            assert_eq!(
                plan_load(Some(&file), None),
                LoadPlan {
                    bindings: ov(&[]),
                    version: V + 5,
                    write: false
                }
            );
        }

        /// A stamp that is not a number is no stamp, and never a binding.
        #[test]
        fn a_null_stamp_is_unstamped_and_not_a_binding() {
            let file = obj(json!({"$version": null, "navigation.goUp": "F2"}));
            let plan = plan_load(Some(&file), None);
            assert!(!plan.bindings.contains_key(VERSION_FIELD), "{plan:?}");
            let unstamped = obj(json!({"navigation.goUp": "F2"}));
            assert_eq!(plan, plan_load(Some(&unstamped), None));
        }

        #[test]
        fn stamps_a_fresh_install_without_pinning() {
            let plan = plan_load(None, None);
            assert_eq!(plan.bindings, ov(&[]));
            assert_eq!(applied(json!({}), &plan), json!({"$version": V}));
        }

        #[test]
        fn seeds_a_missing_file_from_the_legacy_store_pins_and_all() {
            let plan = plan_load(None, Some(&legacy(&[("navigation.goUp", Some("F2"))], 0)));
            let written = applied(json!({}), &plan);
            assert_eq!(written["$version"], json!(V));
            assert_eq!(written["navigation.goUp"], json!("F2"));
            assert_eq!(written["view.toggleSidebar"], json!("Alt+M B"));
            assert_eq!(stored_bindings(&written), plan.bindings);
        }

        #[test]
        fn seeds_even_when_the_legacy_store_needs_no_migration() {
            let plan = plan_load(None, Some(&legacy(&[("a", Some("F2"))], V)));
            assert_eq!(applied(json!({}), &plan), json!({"$version": V, "a": "F2"}));
        }

        #[test]
        fn only_fills_a_file_another_shell_created_meanwhile_keeps_its_overrides() {
            let plan = plan_load(None, Some(&legacy(&[("a", Some("F2"))], V)));
            assert_eq!(
                applied(json!({"$version": V, "a": "F7"}), &plan),
                json!({"$version": V, "a": "F7"})
            );
        }

        #[test]
        fn an_existing_install_without_usable_overrides_still_pins() {
            // The shell's legacy reads corrupt values as no overrides
            // (`stored_bindings`), and a missing stamp as 0.
            let plan = plan_load(None, Some(&legacy(&[], 0)));
            assert_eq!(plan.version, V);
            assert_eq!(
                plan.bindings.get("view.toggleSidebar"),
                Some(&Some("Alt+M B".into()))
            );
        }

        #[test]
        fn pins_previous_defaults_into_an_unstamped_file_without_touching_its_overrides() {
            let file = json!({"view.toggleSidebar": "F9"});
            let plan = plan_load(Some(&obj(file.clone())), None);
            let written = applied(file, &plan);
            assert_eq!(written["$version"], json!(V));
            assert_eq!(written["view.toggleSidebar"], json!("F9"));
            assert_eq!(written["general.openTerminal"], json!("Alt+M T"));
        }

        #[test]
        fn fills_an_existing_file_with_legacy_overrides_it_lacks_the_file_wins_and_keeps_its_stamp()
        {
            let file = json!({"$version": V, "a": "F7"});
            let plan = plan_load(
                Some(&obj(file.clone())),
                Some(&legacy(&[("a", Some("F2")), ("b", None)], 0)),
            );
            assert_eq!(plan.bindings, ov(&[("a", Some("F7")), ("b", None)]));
            assert_eq!(
                applied(file, &plan),
                json!({"$version": V, "a": "F7", "b": null})
            );
        }

        #[test]
        fn a_file_entry_that_is_not_a_shortcut_is_no_override() {
            let file = obj(
                json!({"$version": V, "a": "F2", "b": null, "c": 4, "d": {"x": 1}, "e": ["F3"], "f": true}),
            );
            assert_eq!(
                plan_load(Some(&file), None).bindings,
                ov(&[("a", Some("F2")), ("b", None)])
            );
        }
    }
}
