//! The file picker (`FilePicker.svelte`, `domain/file-picker.ts`,
//! `state/file-picker-prefs.ts`): what a request asks, which entries it
//! lists, when it can be confirmed and what it answers. A request is the
//! WebView's picker URL (`?picker=open|save&multiple&directory&folder&name
//! &title&extension`), which both its entry points build: the FileChooser
//! portal (`src-tauri/src/portal.rs`) and the app's own `pick_file`
//! (`src-tauri/src/file_picker.rs`, used by Install plugin…).

use serde::{Deserialize, Deserializer, Serialize};

use crate::domain::file_dialog::Filter;

/// Open an existing entry, or name a file to save.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PickerMode {
    #[default]
    Open,
    Save,
}

/// One picker request (`PickerInfo`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PickerRequest {
    pub mode: PickerMode,
    /// The requester's title; empty takes the mode's heading.
    pub title: String,
    /// Several files may be chosen (open mode only).
    pub multiple: bool,
    /// A folder is chosen: the current one (open mode only).
    pub directory: bool,
    /// Where it starts (wire path); `None` is home.
    pub folder: Option<String>,
    /// The suggested file name (save mode).
    pub name: String,
    /// Extensions (no dot) a chosen file must have; empty allows any.
    pub extensions: Vec<String>,
    /// The requester's file type list, which the user can change between;
    /// `extensions` is the chosen one's.
    pub filters: Vec<Filter>,
    /// The chosen filter's place in `filters`.
    pub filter: usize,
}

impl PickerRequest {
    /// The request with the filter at `index` chosen.
    pub fn with_filter(mut self, index: usize) -> Self {
        if let Some(filter) = self.filters.get(index) {
            self.extensions = filter.extensions.clone();
            self.filter = index;
        }
        self
    }

    /// `heading`: the requester's title, else the mode's.
    pub fn heading(&self) -> &str {
        if !self.title.is_empty() {
            &self.title
        } else if self.directory {
            "Select Folder"
        } else if self.mode == PickerMode::Save {
            "Save File"
        } else {
            "Select File"
        }
    }

    /// The confirm button's label.
    pub fn confirm_label(&self) -> &'static str {
        match self.mode {
            PickerMode::Save => "Save",
            PickerMode::Open => "Select",
        }
    }

    /// `pickerEntryFilter`: which entries the listing shows. Folders stay
    /// navigable; directory mode lists only folders.
    pub fn lists(&self, name: &str, is_dir: bool) -> bool {
        if self.directory {
            return is_dir;
        }
        matches_extensions(name, is_dir, &self.extensions)
    }

    /// `selectedFiles`: the chosen files among `selected` (wire path, is
    /// folder), in selection order. Folders and virtual entries (the
    /// Recycle Bin's) are never chosen; one file unless `multiple`.
    pub fn chosen_files(&self, selected: &[(String, bool)]) -> Vec<String> {
        if self.directory {
            return Vec::new();
        }
        let files = selected
            .iter()
            .filter(|(path, is_dir)| !is_dir && !is_virtual(path))
            .map(|(path, _)| path.clone());
        if self.multiple {
            files.collect()
        } else {
            files.take(1).collect()
        }
    }

    /// `canConfirm` and `confirm`: the paths the picker answers with now,
    /// or `None` while it cannot confirm. `current` is the folder shown,
    /// `selected` the listing's selection and `name` the typed file name.
    pub fn answer(
        &self,
        current: &str,
        selected: &[(String, bool)],
        name: &str,
    ) -> Option<Vec<String>> {
        let folder_ok = !current.is_empty() && !is_virtual(current);
        let paths = if self.directory {
            folder_ok.then(|| vec![current.to_string()])?
        } else if self.mode == PickerMode::Save {
            let name = name.trim();
            if !folder_ok || name.is_empty() || name.contains(['/', '\0']) {
                return None;
            }
            vec![crate::domain::paths::join(current, name)]
        } else {
            self.chosen_files(selected)
        };
        (!paths.is_empty() && self.answers_with(&paths)).then_some(paths)
    }

    /// `PickerQuickOpen.svelte`'s prompt.
    pub fn quick_open_placeholder(&self) -> &'static str {
        if self.directory {
            "Find recent folders\u{2026}"
        } else {
            "Find recent files and folders\u{2026}"
        }
    }

    /// `singleSelect`: an open request for one file selects one row.
    pub fn single_select(&self) -> bool {
        self.mode == PickerMode::Open && !self.multiple && !self.directory
    }

    /// `respond`'s guard: no virtual path, and every file has an allowed
    /// extension.
    pub fn answers_with(&self, paths: &[String]) -> bool {
        paths.iter().all(|path| {
            !is_virtual(path)
                && (self.directory
                    || matches_extensions(
                        crate::domain::paths::basename(path),
                        false,
                        &self.extensions,
                    ))
        })
    }
}

/// `matchesPickerExtensions`: folders always match; files match an
/// extension case-insensitively, or anything when there is none.
pub fn matches_extensions(name: &str, is_dir: bool, extensions: &[String]) -> bool {
    is_dir
        || extensions.is_empty()
        || extensions.iter().any(|ext| {
            name.to_lowercase()
                .ends_with(&format!(".{}", ext.to_lowercase()))
        })
}

/// The keys `FilePicker.svelte` (`handleKeydown`) and `PickerPane.svelte`
/// (`handleWindowKeydown`) handle themselves, whatever the bindings say:
/// Alt+Left, Alt+Right and Alt+Up go back, forward and up, Alt+D focuses
/// the address bar, and Backspace outside a text field goes up. `key` is
/// GPUI's key name, `alt` whether Alt is held, `command` whether Ctrl or
/// the platform key is, and `input` whether a text field has the focus.
pub fn own_key(
    key: &str,
    alt: bool,
    command: bool,
    input: bool,
) -> Option<crate::domain::commands::CommandId> {
    use crate::domain::commands::CommandId::*;
    match (command, alt, key) {
        (false, true, "left") => Some(GoBack),
        (false, true, "right") => Some(GoForward),
        (false, true, "up") => Some(GoUp),
        (false, false, "backspace") if !input => Some(GoUp),
        (false, true, "d") => Some(FocusAddressBar),
        _ => None,
    }
}

/// A location that is not a folder on disk (`trash://`).
fn is_virtual(path: &str) -> bool {
    path.contains("://")
}

/// The picker's own panel switches (`file-picker-prefs.ts`, #2103), kept
/// apart from the Explorer's settings so they never change its layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PickerPrefs {
    pub show_sidebar: bool,
    pub show_miller: bool,
}

impl Default for PickerPrefs {
    fn default() -> Self {
        Self {
            show_sidebar: true,
            show_miller: false,
        }
    }
}

/// `loadFilePickerPrefs`: any field that is not a boolean, or a value that
/// is not an object, keeps its default.
impl<'de> Deserialize<'de> for PickerPrefs {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let value = serde_json::Value::deserialize(d)?;
        let field =
            |key: &str, default: bool| value.get(key).and_then(|v| v.as_bool()).unwrap_or(default);
        let defaults = Self::default();
        Ok(Self {
            show_sidebar: field("showSidebar", defaults.show_sidebar),
            show_miller: field("showMiller", defaults.show_miller),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open() -> PickerRequest {
        PickerRequest::default()
    }

    fn sel(items: &[(&str, bool)]) -> Vec<(String, bool)> {
        items.iter().map(|(p, d)| (p.to_string(), *d)).collect()
    }

    #[test]
    fn headings_follow_the_title_then_the_mode() {
        assert_eq!(open().heading(), "Select File");
        let save = PickerRequest {
            mode: PickerMode::Save,
            ..open()
        };
        assert_eq!(save.heading(), "Save File");
        assert_eq!(save.confirm_label(), "Save");
        let folder = PickerRequest {
            directory: true,
            ..open()
        };
        assert_eq!(folder.heading(), "Select Folder");
        let titled = PickerRequest {
            title: "Install plugin package".into(),
            ..open()
        };
        assert_eq!(titled.heading(), "Install plugin package");
    }

    #[test]
    fn extension_filters_keep_folders_and_match_case_insensitively() {
        let exts = vec!["MD".to_string()];
        assert!(matches_extensions("notes.md", false, &exts));
        assert!(matches_extensions("NOTES.Md", false, &exts));
        assert!(!matches_extensions("readme.txt", false, &exts));
        assert!(
            !matches_extensions("md", false, &exts),
            "a bare name is not an extension"
        );
        assert!(matches_extensions("Documents", true, &exts));
        assert!(matches_extensions("anything", false, &[]));
    }

    #[test]
    fn choosing_a_file_type_changes_what_is_listed_and_accepted() {
        let filter = |name: &str, extensions: &[&str]| Filter {
            name: name.into(),
            extensions: extensions.iter().map(|e| e.to_string()).collect(),
        };
        let req = PickerRequest {
            filters: vec![filter("Pictures", &["png"]), filter("All files", &[])],
            ..open()
        }
        .with_filter(0);
        let notes = sel(&[("/h/notes.md", false)]);
        assert!(!req.lists("notes.md", false));
        assert_eq!(req.answer("/h", &notes, ""), None);
        let all = req.clone().with_filter(1);
        assert_eq!(all.filter, 1);
        assert!(all.lists("notes.md", false));
        assert!(all.answer("/h", &notes, "").is_some());
        assert_eq!(req.clone().with_filter(9), req, "no such type");
    }

    #[test]
    fn directory_mode_lists_only_folders() {
        let req = PickerRequest {
            directory: true,
            ..open()
        };
        assert!(req.lists("Documents", true));
        assert!(!req.lists("notes.md", false));
    }

    #[test]
    fn open_mode_answers_with_the_selected_files_only() {
        let req = open();
        assert_eq!(req.answer("/h", &[], ""), None, "nothing selected");
        assert_eq!(
            req.answer("/h", &sel(&[("/h/Docs", true)]), ""),
            None,
            "a folder is not a file choice"
        );
        assert_eq!(
            req.answer("/h", &sel(&[("/h/a.md", false), ("/h/b.md", false)]), ""),
            Some(vec!["/h/a.md".to_string()]),
            "single choice takes the first file"
        );
        let multi = PickerRequest {
            multiple: true,
            ..open()
        };
        assert_eq!(
            multi.answer(
                "/h",
                &sel(&[("/h/a.md", false), ("/h/Docs", true), ("/h/b.md", false)]),
                ""
            ),
            Some(vec!["/h/a.md".to_string(), "/h/b.md".to_string()])
        );
        assert_eq!(
            req.answer("trash://", &sel(&[("trash://x", false)]), ""),
            None,
            "a Recycle Bin entry is never chosen"
        );
    }

    #[test]
    fn open_mode_refuses_files_outside_the_extension_filter() {
        let req = PickerRequest {
            extensions: vec!["teplugin".into()],
            ..open()
        };
        assert_eq!(req.answer("/h", &sel(&[("/h/notes.md", false)]), ""), None);
        assert_eq!(
            req.answer("/h", &sel(&[("/h/a.TEPLUGIN", false)]), ""),
            Some(vec!["/h/a.TEPLUGIN".to_string()])
        );
    }

    #[test]
    fn directory_mode_answers_with_the_current_folder() {
        let req = PickerRequest {
            directory: true,
            ..open()
        };
        assert_eq!(
            req.answer("/h/Docs", &sel(&[("/h/Docs/a.md", false)]), ""),
            Some(vec!["/h/Docs".to_string()])
        );
        assert_eq!(req.answer("", &[], ""), None);
        assert_eq!(req.answer("trash://", &[], ""), None);
    }

    #[test]
    fn save_mode_joins_the_trimmed_name_with_the_current_folder() {
        let req = PickerRequest {
            mode: PickerMode::Save,
            ..open()
        };
        assert_eq!(
            req.answer("/h", &[], "  renamed.bin "),
            Some(vec!["/h/renamed.bin".to_string()])
        );
        assert_eq!(req.answer("/h", &[], "   "), None, "blank name");
        assert_eq!(req.answer("/h", &[], "a/b"), None, "a name, not a path");
        assert_eq!(req.answer("trash://", &[], "a"), None);
        let filtered = PickerRequest {
            extensions: vec!["png".into()],
            ..req
        };
        assert_eq!(filtered.answer("/h", &[], "shot.jpg"), None);
        assert!(filtered.answer("/h", &[], "shot.png").is_some());
    }

    #[test]
    fn prefs_default_and_round_trip() {
        assert_eq!(
            PickerPrefs::default(),
            PickerPrefs {
                show_sidebar: true,
                show_miller: false
            }
        );
        let saved = PickerPrefs {
            show_sidebar: false,
            show_miller: true,
        };
        let json = serde_json::to_value(saved).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"showSidebar": false, "showMiller": true})
        );
        assert_eq!(serde_json::from_value::<PickerPrefs>(json).unwrap(), saved);
    }

    #[test]
    fn malformed_or_partial_prefs_keep_their_defaults() {
        let parse = |v: serde_json::Value| serde_json::from_value::<PickerPrefs>(v).unwrap();
        assert_eq!(parse(serde_json::json!(null)), PickerPrefs::default());
        assert_eq!(parse(serde_json::json!("not-json")), PickerPrefs::default());
        assert_eq!(
            parse(serde_json::json!({"showMiller": true, "showSidebar": "yes"})),
            PickerPrefs {
                show_sidebar: true,
                show_miller: true
            }
        );
    }
}
