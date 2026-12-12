//! Manually hidden entries (`state/manual-hidden.svelte.ts`): per folder, the
//! names the user hid from the file menu. Independent of dotfile hiding; the
//! `showManuallyHidden` setting reveals them, ghosted. Persisted as
//! `manual-hidden.json` in the config folder, the WebView's file and format
//! (`{ "<folder>": ["name", …] }`, names sorted), so both shells share it.

use std::collections::{BTreeMap, BTreeSet};

use explorer_platform::config_merge::ConfigChanges;

/// Folder → hidden names.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ManualHidden(BTreeMap<String, BTreeSet<String>>);

/// The map key for a folder: forward slashes, so a Windows path from a
/// listing and one from `parentDir()` find the same entry (`folderKey`).
/// A trailing separator is dropped, except for a root.
pub fn folder_key(folder: &str) -> String {
    let forward = folder.replace('\\', "/");
    let trimmed = forward.trim_end_matches('/');
    if trimmed.is_empty() || trimmed.ends_with(':') {
        forward
    } else {
        trimmed.to_string()
    }
}

impl ManualHidden {
    /// Parses the file. Anything but an object of string arrays reads as
    /// empty (the WebView falls back the same way); non-string names are
    /// skipped.
    pub fn parse(json: &str) -> Self {
        let json = crate::model::shared_config::strip_bom(json);
        let Ok(serde_json::Value::Object(map)) = serde_json::from_str(json) else {
            return Self::default();
        };
        let mut out = BTreeMap::new();
        for (folder, names) in map {
            let serde_json::Value::Array(names) = names else {
                continue;
            };
            let names: BTreeSet<String> = names
                .into_iter()
                .filter_map(|n| n.as_str().map(str::to_string))
                .collect();
            if !names.is_empty() {
                out.entry(folder_key(&folder))
                    .or_insert_with(BTreeSet::new)
                    .extend(names);
            }
        }
        Self(out)
    }

    /// The file's text: pretty-printed, as `JSON.stringify(raw, null, 2)`.
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(&serde_json::Value::Object(self.to_object()))
            .unwrap_or_default()
    }

    /// The file's object: folder → sorted names.
    pub fn to_object(&self) -> serde_json::Map<String, serde_json::Value> {
        self.0
            .iter()
            .map(|(folder, names)| {
                let names = names.iter().cloned().map(serde_json::Value::String);
                (folder.clone(), serde_json::Value::Array(names.collect()))
            })
            .collect()
    }

    /// The per-key write that takes the file from `before` to this (#2093):
    /// each folder whose names changed is set to them, or removed when none
    /// are left, and no other folder is sent, so one another writer changed
    /// meanwhile is kept. `file_keys` are the file's keys as written:
    /// spellings of a changed folder other than its key (a trailing slash,
    /// backslashes), which [`Self::parse`] folds into it, are removed too.
    /// The whole document seeds a missing or blank file.
    pub fn changes_from<'a>(
        &self,
        before: &ManualHidden,
        file_keys: impl IntoIterator<Item = &'a str>,
    ) -> ConfigChanges {
        let mut changes = ConfigChanges {
            seed: Some(self.to_object()),
            ..ConfigChanges::default()
        };
        let changed: BTreeSet<&String> = self
            .0
            .keys()
            .chain(before.0.keys())
            .filter(|folder| self.0.get(*folder) != before.0.get(*folder))
            .collect();
        for key in file_keys {
            let folded = folder_key(key);
            if folded != key && changed.contains(&folded) {
                changes.remove.push(key.to_string());
            }
        }
        let mine = self.to_object();
        for folder in changed {
            match mine.get(folder) {
                Some(names) => {
                    changes.set.insert(folder.clone(), names.clone());
                }
                None => changes.remove.push(folder.clone()),
            }
        }
        changes
    }

    pub fn names_in(&self, folder: &str) -> Option<&BTreeSet<String>> {
        self.0.get(&folder_key(folder))
    }

    pub fn is_hidden(&self, folder: &str, name: &str) -> bool {
        self.names_in(folder).is_some_and(|n| n.contains(name))
    }

    /// Hides `names` in `folder`. Returns whether anything changed.
    pub fn hide<'a>(&mut self, folder: &str, names: impl IntoIterator<Item = &'a str>) -> bool {
        let set = self.0.entry(folder_key(folder)).or_default();
        let before = set.len();
        set.extend(names.into_iter().map(str::to_string));
        let changed = set.len() != before;
        if set.is_empty() {
            self.0.remove(&folder_key(folder));
        }
        changed
    }

    /// Shows `names` in `folder` again; a folder with none left goes.
    pub fn unhide<'a>(&mut self, folder: &str, names: impl IntoIterator<Item = &'a str>) -> bool {
        let key = folder_key(folder);
        let Some(set) = self.0.get_mut(&key) else {
            return false;
        };
        let before = set.len();
        for name in names {
            set.remove(name);
        }
        let changed = set.len() != before;
        if set.is_empty() {
            self.0.remove(&key);
        }
        changed
    }
}

/// What the file menu offers for a selection (`ContextMenu.svelte`): Unhide
/// when every selected entry is hidden, Hide when none is, neither for a
/// mix. `entries` are (folder, name) pairs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HideChoice {
    Hide,
    Unhide,
    Neither,
}

pub fn hide_choice<'a>(
    hidden: &ManualHidden,
    entries: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> HideChoice {
    let (mut any, mut all, mut count) = (false, true, 0);
    for (folder, name) in entries {
        count += 1;
        let h = hidden.is_hidden(folder, name);
        any |= h;
        all &= h;
    }
    match (count, all, any) {
        (0, _, _) => HideChoice::Hide,
        (_, true, _) => HideChoice::Unhide,
        (_, false, false) => HideChoice::Hide,
        _ => HideChoice::Neither,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #2093: a hide sends only the folders it changed, so a folder another
    /// writer changed since this shell read the file is kept; a folder left
    /// empty is removed, along with its other spellings in the file.
    #[test]
    fn a_change_is_a_per_folder_merge() {
        let file = serde_json::json!({
            "/a/": ["old"], "/b": ["x"], "/c": ["y"]
        });
        let before = ManualHidden::parse(&file.to_string());
        let mut next = before.clone();
        next.hide("/a", ["new"]);
        next.unhide("/b", ["x"]);
        let keys: Vec<String> = file.as_object().unwrap().keys().cloned().collect();
        let changes = next.changes_from(&before, keys.iter().map(String::as_str));
        // Another writer hid a name in `/c` meanwhile.
        let mut on_disk = file.as_object().unwrap().clone();
        on_disk.insert("/c".into(), serde_json::json!(["y", "z"]));
        changes.apply_to(&mut on_disk);
        assert_eq!(
            serde_json::Value::Object(on_disk),
            serde_json::json!({"/a": ["new", "old"], "/c": ["y", "z"]})
        );
        assert_eq!(
            changes.seed.map(serde_json::Value::Object),
            Some(serde_json::json!({"/a": ["new", "old"], "/c": ["y"]})),
            "a missing file is recreated whole"
        );
    }

    #[test]
    fn hide_and_unhide_round_trip_through_the_webviews_file() {
        let mut h = ManualHidden::default();
        assert!(h.hide("/home/u", ["b", "a"]));
        assert!(!h.hide("/home/u/", ["a"]), "same folder, already hidden");
        assert!(h.is_hidden("/home/u", "a"));
        let json = h.to_json();
        assert_eq!(json, "{\n  \"/home/u\": [\n    \"a\",\n    \"b\"\n  ]\n}");
        assert_eq!(ManualHidden::parse(&json), h);
        assert!(h.unhide("/home/u", ["a", "b"]));
        assert_eq!(h.to_json(), "{}", "an emptied folder goes");
    }

    #[test]
    fn windows_separators_and_trailing_slashes_share_one_key() {
        let mut h = ManualHidden::default();
        h.hide("C:\\Users\\me", ["x"]);
        assert!(h.is_hidden("C:/Users/me/", "x"));
        assert_eq!(folder_key("/"), "/");
        assert_eq!(folder_key("C:/"), "C:/");
    }

    #[test]
    fn malformed_files_read_as_empty_and_odd_values_are_skipped() {
        for bad in ["", "[]", "null", "{", "\"x\""] {
            assert_eq!(ManualHidden::parse(bad), ManualHidden::default(), "{bad:?}");
        }
        let h = ManualHidden::parse(r#"{"/a": ["x", 3, null], "/b": "y", "/c": []}"#);
        assert!(h.is_hidden("/a", "x"));
        assert!(h.names_in("/b").is_none() && h.names_in("/c").is_none());
    }

    #[test]
    fn the_menu_offers_hide_unhide_or_neither() {
        let mut h = ManualHidden::default();
        h.hide("/d", ["a"]);
        assert_eq!(hide_choice(&h, [("/d", "a")]), HideChoice::Unhide);
        assert_eq!(hide_choice(&h, [("/d", "b")]), HideChoice::Hide);
        assert_eq!(
            hide_choice(&h, [("/d", "a"), ("/d", "b")]),
            HideChoice::Neither
        );
    }
}
