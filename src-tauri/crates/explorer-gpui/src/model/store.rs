//! Persisted user state: bookmarks, sessions and the shell's other
//! per-profile preferences.
//!
//! The WebView shell keeps these in `localStorage`, which a native process
//! cannot read; this shell persists the same shapes as JSON under the user
//! config directory (`tauri-explorer/gpui-state.json`). Recent files and
//! folder frecency are the shared SQLite history both shells use
//! (`model::history`, PICK2-R2): `recent` and `frecency` here are this
//! process's view of it, never written to the file; so is the palette's
//! command history (`command_frecency`, PICK2-R1). Keybinding overrides are
//! `keybindings.json`'s (`model::keybindings_file`, KEYS-R1), and settings
//! `settings.json`'s (`model/settings_file.rs`): both shells share them. The
//! file's own entries for those two (`keybindings`, `commandFrecency`) are
//! legacy, kept only until the shared stores hold them ([`LEGACY_KEYBINDINGS`],
//! [`LEGACY_COMMAND_HISTORY`]).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Deserializer, Serialize};

use crate::domain::keybinding_migration::{self, Legacy};
use crate::domain::keybindings::Overrides;
use crate::domain::paths;

pub const MAX_FRECENCY_ENTRIES: usize = 200;
pub const MAX_ACCESSES_PER_ENTRY: usize = 10;
/// `recent-files.svelte.ts` `MAX_ENTRIES`.
pub const MAX_RECENT_ENTRIES: usize = 50;
/// Once-a-day update check throttle (`update-throttle.ts`, #185).
pub const UPDATE_CHECK_INTERVAL_MS: u64 = 24 * 60 * 60 * 1000;

/// True when no update check has run yet or at least [`UPDATE_CHECK_INTERVAL_MS`]
/// has elapsed since `last_ms`.
pub fn should_check_for_update(last_ms: Option<u64>, now_ms: u64) -> bool {
    last_ms.is_none_or(|last| now_ms.saturating_sub(last) >= UPDATE_CHECK_INTERVAL_MS)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FrecencyEntry {
    pub path: String,
    /// Unix milliseconds, oldest first.
    pub accesses: Vec<i64>,
    #[serde(default, rename = "dismissedFromRecent")]
    pub dismissed: bool,
    /// The shared history's revision of this entry (0 when it did not come
    /// from the database): a prune names it, so an entry recorded again
    /// since the existence check survives (`Mutation::Prune`).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub revision: u64,
}

fn is_zero(value: &u64) -> bool {
    *value == 0
}

/// `computeFrecencyScore` (`domain::frecency::score`).
pub use crate::domain::frecency::score as frecency_score;

/// One opened file or visited folder (`recentFilesStore`): what Quick Open
/// lists for an empty query and matches a typed one against.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentEntry {
    pub path: String,
    pub is_dir: bool,
    /// As [`FrecencyEntry::revision`].
    #[serde(default, skip_serializing_if = "is_zero")]
    pub revision: u64,
}

/// A named folder of bookmarks in the sidebar (#2426).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct BookmarkFolder {
    /// Unique among the folders, which are known by it.
    pub name: String,
    /// The folder it is in, if it is in one (#2445).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    pub bookmarks: Vec<String>,
    pub collapsed: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Store {
    pub bookmarks: Vec<String>,
    /// The user's bookmark folders (#2426), each with its bookmarks, which
    /// are not in `bookmarks`.
    #[serde(deserialize_with = "lenient_or_default")]
    pub bookmark_folders: Vec<BookmarkFolder>,
    /// System bookmark rows the user removed ("Downloads", …).
    pub hidden_system_folders: Vec<String>,
    /// The shared history's folder frecency (`model::history`): it owns
    /// them, so the file does not keep them.
    #[serde(skip)]
    pub frecency: Vec<FrecencyEntry>,
    /// Opened files and visited folders, newest first; the shared
    /// history's, as `frecency`.
    #[serde(skip)]
    pub recent: Vec<RecentEntry>,
    /// The command palette's command history, `[{ id, accesses }]`: the
    /// shared history's (`model::history`'s command requests, PICK2-R1), as
    /// `frecency`.
    #[serde(skip)]
    pub command_frecency: Vec<crate::domain::frecency::CommandUse>,
    /// Keybinding overrides, command id → shortcut ("Ctrl+Shift+C") or
    /// `null` (unbound): `keybindings.json`'s (`model::keybindings_file`).
    #[serde(skip)]
    pub keybindings: Overrides,
    /// Built-in plugin switches from before they moved to `settings.json`'s
    /// `pluginsEnabled`; `ui::plugins::start` moves them there once and
    /// empties this.
    #[serde(deserialize_with = "lenient_or_default")]
    pub plugins: std::collections::BTreeMap<String, bool>,
    /// AI Rename's settings: suggestions per request (1-5) and the rename
    /// box's suggestion (`plugin.ai-rename`'s `count`, `inlineAutocomplete`).
    #[serde(deserialize_with = "lenient_or_default")]
    pub ai_rename_count: Option<u8>,
    #[serde(deserialize_with = "lenient_or_default")]
    pub ai_rename_inline: Option<bool>,
    /// Persisted git-graph layout preferences and per-repo filter curation
    /// (`state/git-graph-view-prefs.svelte.ts`, `git-graph-col-*`, #341, #372,
    /// #402, #458, #527).
    #[serde(default)]
    pub git_graph: GitGraphPrefs,
    /// Persisted open windows and their tabs/split trees for cold-start
    /// session restore (`window-tabs.svelte.ts`, RM-30).
    #[serde(default, deserialize_with = "lenient_or_default")]
    pub session: Vec<crate::domain::window_session::SavedWindow>,
    /// Recently closed tabs and closed windows shared across windows and
    /// restarts (`closed-tabs.ts`, A:122, `d9c8e661a`).
    #[serde(default, deserialize_with = "lenient_or_default")]
    pub closed_tabs: Vec<crate::domain::window_session::ClosedTabRecord>,
    /// Per-folder sorts (`explorer-sort-prefs`, RM-21), in the WebView's
    /// shape (`domain::sort_prefs`).
    #[serde(default, deserialize_with = "lenient_or_default")]
    pub sort_prefs: crate::domain::sort_prefs::SortPrefs,
    /// Per-folder sorts of the Images view (`model::photos`).
    #[serde(default, deserialize_with = "lenient_or_default")]
    pub photo_sort_prefs: crate::domain::sort_prefs::SortPrefs,
    /// Saved named workspaces (`explorer-workspaces`, #228): renaming a
    /// split tab saves one; "Workspaces: Open..." restores it.
    #[serde(default, deserialize_with = "lenient_or_default")]
    pub workspaces: Vec<crate::domain::window_session::SavedWorkspace>,
    /// The file picker's sidebar and Miller switches
    /// (`explorer-file-picker-prefs`, a `localStorage` key in the WebView,
    /// so per shell), lenient field by field.
    pub file_picker: crate::domain::file_picker::PickerPrefs,
    /// Epoch milliseconds of the last update check (`updateCheck.lastCheckedAt`, #185).
    #[serde(
        default,
        deserialize_with = "lenient_or_default",
        skip_serializing_if = "Option::is_none"
    )]
    pub last_update_check_ms: Option<u64>,
    /// Top-level fields this build does not know (a newer build's), kept
    /// so a save here does not drop them.
    #[serde(flatten)]
    pub unknown: serde_json::Map<String, serde_json::Value>,
}

/// The file's legacy keybinding overrides (before `keybindings.json`,
/// KEYS-R1): kept in [`Store::unknown`] until `keybindings.json` holds them.
pub const LEGACY_KEYBINDINGS: &str = "keybindings";
/// The file's legacy command history (before the shared history, PICK2-R1):
/// kept in [`Store::unknown`] until the shared history has taken it.
pub const LEGACY_COMMAND_HISTORY: &str = "commandFrecency";

/// The legacy keybinding ledger's stamp file beside `gpui-state.json`
/// (a JSON number), read once with [`LEGACY_KEYBINDINGS`] and removed with it.
pub const KEYBINDINGS_VERSION_FILE: &str = "gpui-keybindings-version.json";

/// Where `gpui-state.json` at `path` keeps its keybinding ledger stamp.
pub fn keybindings_version_path(path: &Path) -> PathBuf {
    path.with_file_name(KEYBINDINGS_VERSION_FILE)
}

/// The stamp written at `path` ([`keybindings_version_path`]); 0 when
/// missing or unusable (`domain::keybinding_migration::stored_version`).
fn read_keybindings_version(path: &Path) -> u64 {
    let raw = std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok());
    keybinding_migration::stored_version(raw.as_ref())
}

/// Persisted git-graph layout preferences and column widths.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct GitGraphPrefs {
    pub show_author: bool,
    pub show_date: bool,
    pub show_commit: bool,
    pub show_parent: bool,
    /// Author avatars before the Author column (`git-graph-avatar-
    /// preferences`' `visible`, default on): the resolved image, else the
    /// local initials fallback (GG3-8). Off starts no lookups.
    pub show_avatars: bool,
    /// Gravatar consent (`gravatarEnabled`, default off, ADR 0027): kept
    /// apart from display, since it sends hashed author emails to a third
    /// party; GitHub noreply addresses resolve without it.
    pub gravatar_enabled: bool,
    pub show_detail_meta: bool,
    pub mute_merges: bool,
    pub mute_base_update_merges: bool,
    pub branch_tracing: bool,
    /// Manual graph gutter width; `None` follows lane count automatically.
    pub graph_width: Option<f32>,
    pub author_width: f32,
    pub date_width: f32,
    /// Per-repo persisted branch filter curation (#342, #381, #515).
    pub repo_filters: std::collections::BTreeMap<String, SavedGraphFilter>,
}

impl Default for GitGraphPrefs {
    fn default() -> Self {
        Self {
            show_author: true,
            show_date: true,
            show_commit: true,
            show_parent: false,
            show_avatars: true,
            gravatar_enabled: false,
            show_detail_meta: false,
            mute_merges: true,
            mute_base_update_merges: true,
            branch_tracing: true,
            graph_width: None,
            author_width: crate::domain::git_graph::AUTHOR_COL_RESIZE.default,
            date_width: crate::domain::git_graph::date_column_default(
                crate::model::git_graph::system_date_locale(),
            ),
            repo_filters: std::collections::BTreeMap::new(),
        }
    }
}

/// Per-repository persisted branch filter curation (excludes file_path, which
/// is transient like the WebView's `git-graph-history-filter.svelte.ts`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SavedGraphFilter {
    pub branches: Option<Vec<String>>,
    pub local_only: bool,
    pub hide_remote_only: bool,
}

/// The bookmarks of the WebView app this one replaced (`bookmarks.json`
/// beside `gpui-state.json`, `[{ path, … }]`), for a profile's first run.
fn webview_bookmarks(state: &Path) -> Vec<String> {
    let entries = std::fs::read(state.with_file_name("bookmarks.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Vec<serde_json::Value>>(&bytes).ok())
        .unwrap_or_default();
    let mut paths: Vec<String> = Vec::new();
    for path in entries.iter().filter_map(|entry| entry["path"].as_str()) {
        if !path.is_empty() && !paths.iter().any(|kept| kept == path) {
            paths.push(path.into());
        }
    }
    paths
}

/// A value of the wrong type reads as `T::default()` instead of failing the
/// store. Untagged buffering preserves JSON map insertion order (`sortPrefs`).
fn lenient_or_default<'de, D: Deserializer<'de>, T: Deserialize<'de> + Default>(
    d: D,
) -> Result<T, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Either<T> {
        Value(T),
        Other(serde::de::IgnoredAny),
    }
    Ok(match Either::deserialize(d)? {
        Either::Value(v) => v,
        Either::Other(_) => T::default(),
    })
}

/// Default system bookmark rows, in order, with their accent colours
/// (`domain/quick-access.ts`).
pub const SYSTEM_FOLDERS: &[(&str, &str)] = &[
    ("Downloads", "#0078d4"),
    ("Documents", "#2b579a"),
    ("Pictures", "#008272"),
    ("Videos", "#a855f7"),
    ("Music", "#f472b6"),
];

impl Store {
    pub fn default_path() -> Option<PathBuf> {
        dirs::config_dir().map(|d| d.join("tauri-explorer").join("gpui-state.json"))
    }

    /// Opens the store for this process (`AppState::new`): a missing or
    /// empty file is a fresh store; a file that does not parse is moved
    /// aside to `<name>.corrupt-<time>` before anything replaces it, and
    /// [`Opened::set_aside`] says so, for the user to hear (W-R1). A file
    /// that cannot be read (permissions, a folder, an I/O error) is no
    /// evidence of corruption: it stays where it is, and
    /// [`Opened::persist`] is false so this session never writes over it.
    /// Temp files a crashed write left behind are swept first.
    ///
    /// [`Opened::legacy_keybindings`] is what an existing profile kept
    /// before `keybindings.json` (KEYS-R1), for its one-time merge
    /// (`model::keybindings_file::load`): the file's [`LEGACY_KEYBINDINGS`]
    /// entry and the stamp file. Only that entry marks an existing profile
    /// (the stamp outlives the merge), as the WebView counts only its own
    /// keybinding keys
    /// (harnesses seed other state on fresh installs, PX6-N2); so does a
    /// file that cannot be read or parsed, or a copy set aside as corrupt
    /// (another process's set-aside in flight: macOS and Windows run no
    /// single instance). Nothing is written here.
    pub fn open(path: &Path, now_ms: i64) -> Opened {
        crate::model::atomic_file::sweep_stale_temps(path);
        let (mut opened, existed) = match std::fs::read(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (
                Opened::fresh(Store {
                    bookmarks: webview_bookmarks(path),
                    ..Store::default()
                }),
                crate::model::atomic_file::was_set_aside(path),
            ),
            Err(e) => (Opened::unreadable(path, e), true),
            Ok(bytes) if bytes.iter().all(u8::is_ascii_whitespace) => (
                Opened::fresh(Store::default()),
                crate::model::atomic_file::was_set_aside(path),
            ),
            Ok(bytes) => match serde_json::from_slice::<Store>(&bytes) {
                Ok(mut store) => {
                    store.normalize();
                    (Opened::fresh(store), false)
                }
                Err(e) => (Opened::corrupt(path, now_ms, e.to_string()), true),
            },
        };
        let stamp_path = keybindings_version_path(path);
        let kept = opened.store.unknown.get(LEGACY_KEYBINDINGS);
        if existed || kept.is_some() {
            opened.legacy_keybindings = Some(Legacy {
                bindings: kept
                    .map(keybinding_migration::stored_bindings)
                    .unwrap_or_default(),
                version: read_keybindings_version(&stamp_path),
            });
        }
        opened
    }

    /// The legacy command history ([`LEGACY_COMMAND_HISTORY`]), each
    /// well-formed entry, for the shared history's one-time import; `None`
    /// once it is gone.
    pub fn legacy_command_history(&self) -> Option<Vec<crate::domain::frecency::CommandUse>> {
        let items = self.unknown.get(LEGACY_COMMAND_HISTORY)?;
        Some(
            items
                .as_array()
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|v| serde_json::from_value(v.clone()).ok())
                        .collect()
                })
                .unwrap_or_default(),
        )
    }

    fn normalize(&mut self) {
        self.sort_out_folders();
        self.session =
            crate::domain::window_session::normalize_session(std::mem::take(&mut self.session));
        self.closed_tabs = crate::domain::window_session::normalize_closed_tabs(std::mem::take(
            &mut self.closed_tabs,
        ));
        self.workspaces = crate::domain::window_session::normalize_workspaces(std::mem::take(
            &mut self.workspaces,
        ));
    }

    /// Reads the file as it is, tolerating a missing or malformed one
    /// (defaults instead) and changing nothing on disk. The app opens its
    /// store with [`Store::open`]; this is for reading a snapshot back.
    pub fn load(path: &Path) -> Self {
        let mut store: Self = std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        store.normalize();
        store
    }

    /// Atomic write (temp file + rename).
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        write_atomic(path, &self.to_bytes()?)
    }

    /// The file's contents for this state.
    pub fn to_bytes(&self) -> std::io::Result<Vec<u8>> {
        serde_json::to_vec_pretty(self).map_err(std::io::Error::other)
    }

    /// Every bookmark: the loose ones, then each folder's. A path is in one
    /// of these places only.
    pub fn all_bookmarks(&self) -> impl Iterator<Item = &String> {
        let filed = self.bookmark_folders.iter().flat_map(|f| &f.bookmarks);
        self.bookmarks.iter().chain(filed)
    }

    pub fn is_bookmarked(&self, path: &str) -> bool {
        self.all_bookmarks().any(|b| b == path)
    }

    /// The lists of bookmarks: the loose ones, then each folder's.
    fn bookmark_lists(&mut self) -> impl Iterator<Item = &mut Vec<String>> {
        let filed = self.bookmark_folders.iter_mut().map(|f| &mut f.bookmarks);
        std::iter::once(&mut self.bookmarks).chain(filed)
    }

    /// Adds a folder, in `parent` if it names one, under a name no other has.
    pub fn new_bookmark_folder(&mut self, parent: Option<&str>) -> String {
        let name = self.free_folder_name("New Folder");
        self.bookmark_folders.push(BookmarkFolder {
            name: name.clone(),
            ..Default::default()
        });
        self.file_folder(&name, parent);
        name
    }

    /// The folders in `parent`, or the outermost ones.
    pub fn folders_in<'a>(
        &'a self,
        parent: Option<&'a str>,
    ) -> impl Iterator<Item = &'a BookmarkFolder> {
        (self.bookmark_folders.iter()).filter(move |f| f.parent.as_deref() == parent)
    }

    /// The folder `name` and every one inside it.
    pub fn folder_tree(&self, name: &str) -> Vec<&BookmarkFolder> {
        let mut tree: Vec<_> = (self.bookmark_folders.iter())
            .filter(|f| f.name == name)
            .collect();
        let mut at = 0;
        while let Some(folder) = tree.get(at) {
            let inside = self.folders_in(Some(&folder.name));
            tree.extend(inside.collect::<Vec<_>>());
            at += 1;
        }
        tree
    }

    /// Whether the folder `name` can move into `parent`: not into itself or
    /// a folder inside it.
    pub fn folder_fits(&self, name: &str, parent: &str) -> bool {
        let known = self.bookmark_folders.iter().any(|f| f.name == parent);
        known && self.folder_tree(name).iter().all(|f| f.name != parent)
    }

    /// Moves the folder `name` to the end of those in `parent`, or of the
    /// outermost ones.
    pub fn file_folder(&mut self, name: &str, parent: Option<&str>) {
        if parent.is_some_and(|parent| !self.folder_fits(name, parent)) {
            return;
        }
        let Some(at) = self.bookmark_folders.iter().position(|f| f.name == name) else {
            return;
        };
        let mut folder = self.bookmark_folders.remove(at);
        folder.parent = parent.map(str::to_string);
        self.bookmark_folders.push(folder);
    }

    /// Deletes the folder `name` with all that is in it.
    pub fn delete_bookmark_folder(&mut self, name: &str) {
        let gone: Vec<String> = (self.folder_tree(name).iter())
            .map(|f| f.name.clone())
            .collect();
        self.bookmark_folders.retain(|f| !gone.contains(&f.name));
    }

    /// Makes the folders of an edited file a tree: each has a name of its
    /// own, and one whose parents do not lead outside (one is missing, or
    /// they go round) comes out, as it would show nowhere.
    fn sort_out_folders(&mut self) {
        for at in 0..self.bookmark_folders.len() {
            let name = std::mem::take(&mut self.bookmark_folders[at].name);
            self.bookmark_folders[at].name = self.free_folder_name(&name);
        }
        for at in 0..self.bookmark_folders.len() {
            let mut up = self.bookmark_folders[at].parent.as_ref();
            let mut steps = 0;
            while let Some(parent) = up {
                steps += 1;
                let mut folders = self.bookmark_folders.iter();
                let found = folders.find(|f| f.name == *parent);
                let Some(found) = found.filter(|_| steps <= self.bookmark_folders.len()) else {
                    self.bookmark_folders[at].parent = None;
                    break;
                };
                up = found.parent.as_ref();
            }
        }
    }

    /// Renames a folder, numbering a name another has; a blank one is no
    /// change.
    pub fn rename_bookmark_folder(&mut self, name: &str, to: &str) {
        let to = to.trim();
        if to.is_empty() || to == name {
            return;
        }
        let Some(at) = self.bookmark_folders.iter().position(|f| f.name == name) else {
            return;
        };
        // Its old name is free to it.
        self.bookmark_folders[at].name.clear();
        let to = self.free_folder_name(to);
        for inside in &mut self.bookmark_folders {
            if inside.parent.as_deref() == Some(name) {
                inside.parent = Some(to.clone());
            }
        }
        self.bookmark_folders[at].name = to;
    }

    fn free_folder_name(&self, wanted: &str) -> String {
        let taken = |name: &str| self.bookmark_folders.iter().any(|f| f.name == name);
        let numbered = (2..).map(|n| format!("{wanted} {n}"));
        std::iter::once(wanted.to_string())
            .chain(numbered)
            .find(|name| !taken(name))
            .unwrap_or_default()
    }

    /// The folder the bookmark `path` is in, if it is in one.
    pub fn folder_of(&self, path: &str) -> Option<String> {
        let mut folders = self.bookmark_folders.iter();
        let folder = folders.find(|f| f.bookmarks.iter().any(|b| b == path))?;
        Some(folder.name.clone())
    }

    /// Moves the bookmark `path` to the end of `folder`, or of the loose
    /// ones, adding it if it is new.
    pub fn file_bookmark(&mut self, path: &str, folder: Option<&str>) {
        if folder.is_some_and(|name| !self.bookmark_folders.iter().any(|f| f.name == name)) {
            return;
        }
        self.remove_bookmark(path);
        let to = match folder {
            Some(name) => self.bookmark_folders.iter_mut().find(|f| f.name == name),
            None => None,
        };
        to.map_or(&mut self.bookmarks, |f| &mut f.bookmarks)
            .push(path.to_string());
    }

    /// Moves the bookmark `path` to where `onto` stands, in whichever list
    /// that is; nothing if either is gone.
    pub fn move_bookmark_onto(&mut self, path: &str, onto: &str) {
        if path == onto || !self.is_bookmarked(path) || !self.is_bookmarked(onto) {
            return;
        }
        let (path, onto) = (path.to_string(), onto.to_string());
        let list = self.bookmark_lists().find(|l| l.contains(&onto));
        if let Some(list) = list.filter(|l| l.contains(&path)) {
            *list = crate::domain::bookmark_drop::reorder(list, &path, &onto);
            return;
        }
        self.remove_bookmark(&path);
        for list in self.bookmark_lists() {
            if let Some(at) = list.iter().position(|b| *b == onto) {
                return list.insert(at, path);
            }
        }
    }

    pub fn add_bookmark(&mut self, path: &str) -> bool {
        if self.is_bookmarked(path) {
            return false;
        }
        self.bookmarks.push(path.to_string());
        true
    }

    pub fn remove_bookmark(&mut self, path: &str) -> bool {
        let had = self.is_bookmarked(path);
        self.bookmark_lists().for_each(|l| l.retain(|b| b != path));
        had
    }

    /// Hides a system folder row by its label; persisted with the store.
    pub fn hide_system_folder(&mut self, label: &str) {
        if !self.hidden_system_folders.iter().any(|h| h == label) {
            self.hidden_system_folders.push(label.to_string());
        }
    }

    /// Visible system rows as `(label, path, colour)` under `home`.
    pub fn system_folders(&self, home: &str) -> Vec<(&'static str, String, &'static str)> {
        SYSTEM_FOLDERS
            .iter()
            .filter(|(label, _)| !self.hidden_system_folders.iter().any(|h| h == label))
            .map(|&(label, color)| (label, paths::join(home, label), color))
            .collect()
    }

    pub fn record_access(&mut self, path: &str, now_ms: i64) {
        match self.frecency.iter_mut().find(|e| e.path == path) {
            Some(entry) => {
                entry.accesses.push(now_ms);
                entry.dismissed = false;
                let excess = entry.accesses.len().saturating_sub(MAX_ACCESSES_PER_ENTRY);
                entry.accesses.drain(..excess);
            }
            None => {
                self.frecency.push(FrecencyEntry {
                    path: path.to_string(),
                    accesses: vec![now_ms],
                    dismissed: false,
                    revision: 0,
                });
                if self.frecency.len() > MAX_FRECENCY_ENTRIES {
                    // Evict the lowest-scoring entry.
                    if let Some((i, _)) = self.frecency.iter().enumerate().min_by(|a, b| {
                        frecency_score(&a.1.accesses, now_ms)
                            .total_cmp(&frecency_score(&b.1.accesses, now_ms))
                    }) {
                        self.frecency.remove(i);
                    }
                }
            }
        }
    }

    /// Puts `path` at the front of the recent list (`recentFilesStore.add`).
    pub fn add_recent(&mut self, path: &str, is_dir: bool) {
        self.recent.retain(|e| e.path != path);
        self.recent.insert(
            0,
            RecentEntry {
                path: path.to_string(),
                is_dir,
                revision: 0,
            },
        );
        self.recent.truncate(MAX_RECENT_ENTRIES);
    }

    /// Every path the history remembers, for an existence check off the UI
    /// thread before [`Store::prune`].
    pub fn history_paths(&self) -> Vec<String> {
        let mut out: Vec<String> = self.frecency.iter().map(|e| e.path.clone()).collect();
        out.extend(self.recent.iter().map(|e| e.path.clone()));
        out.sort();
        out.dedup();
        out
    }

    /// Drops history entries found missing (`pruneNonExistent`). Returns
    /// whether anything went. An entry recorded again since the check
    /// survives only if its path is not in `missing`, which is what the
    /// WebView does too: the check is advisory and repeats.
    pub fn prune(&mut self, missing: &[String]) -> bool {
        let before = self.frecency.len() + self.recent.len();
        self.frecency.retain(|e| !missing.contains(&e.path));
        self.recent.retain(|e| !missing.contains(&e.path));
        before != self.frecency.len() + self.recent.len()
    }

    pub fn frecency_of(&self, path: &str, now_ms: i64) -> f64 {
        self.frecency
            .iter()
            .find(|e| e.path == path)
            .map_or(0.0, |e| frecency_score(&e.accesses, now_ms))
    }

    /// Hides a sidebar Recent row (`dismissRecent`): a downvote that also
    /// keeps it out of Recent until it is used again.
    #[cfg(test)]
    pub fn dismiss_recent(&mut self, path: &str) {
        self.downvote(path, true);
    }

    /// Soft-downvotes `path` (`frecencyStore.downvote`, #438): it forgets the
    /// newest half of its accesses, so its ranking falls now and recovers
    /// with the next use; an entry left without accesses goes.
    pub fn downvote(&mut self, path: &str, dismiss: bool) {
        let Some(i) = self.frecency.iter().position(|e| e.path == path) else {
            return;
        };
        let reduced = crate::domain::quick_open::penalize_accesses(&self.frecency[i].accesses);
        if reduced.is_empty() {
            self.frecency.remove(i);
        } else {
            let entry = &mut self.frecency[i];
            entry.accesses = reduced;
            entry.dismissed |= dismiss;
        }
    }

    /// Drops `path` from Quick Open's recent list (`recentFilesStore.remove`).
    pub fn remove_recent(&mut self, path: &str) {
        self.recent.retain(|e| e.path != path);
    }

    /// Empties Quick Open's recent list (`recentFilesStore.clear`, the
    /// "Clear Recent Files" command). Folder frecency, and so the sidebar's
    /// Recent, stays.
    pub fn clear_recent(&mut self) {
        self.recent.clear();
    }

    /// The palette ran command `id` (its WebView id) at `now_ms`
    /// (`trackCommandUsage`).
    pub fn track_command(&mut self, id: &str, now_ms: i64) {
        self.command_frecency =
            crate::domain::frecency::track_command(&self.command_frecency, id, now_ms);
    }

    /// Command `id`'s standing in the history now (its
    /// `getCommandFrecencyScore` and place), `None` if it never ran.
    pub fn command_standing(
        &self,
        id: &str,
        now_ms: i64,
    ) -> Option<crate::domain::frecency::Standing> {
        crate::domain::frecency::standing(&self.command_frecency, id, now_ms)
    }

    /// Sidebar "Recent": frecency-ranked folders, excluding bookmarks, system
    /// rows, home, filesystem roots, the trash folder (#1893) and dismissed
    /// entries (`isRecentLocationListed`).
    pub fn recent_folders(
        &self,
        home: &str,
        trash: Option<&str>,
        now_ms: i64,
        recent_count: usize,
    ) -> Vec<String> {
        let system: Vec<String> = SYSTEM_FOLDERS
            .iter()
            .map(|(l, _)| paths::join(home, l))
            .collect();
        let mut ranked: Vec<(f64, &str)> = self
            .frecency
            .iter()
            .filter(|e| !e.dismissed)
            .filter(|e| e.path != home && paths::parent(&e.path).is_some())
            .filter(|e| trash.is_none_or(|t| !paths::is_within(&e.path, t)))
            .filter(|e| !self.is_bookmarked(&e.path) && !system.contains(&e.path))
            .map(|e| (frecency_score(&e.accesses, now_ms), e.path.as_str()))
            .collect();
        ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
        ranked
            .into_iter()
            .take(recent_count)
            .map(|(_, p)| p.to_string())
            .collect()
    }
}

/// Temp file of this write's own + rename, so neither a reader nor a
/// concurrent writer ever sees half a file (`model::atomic_file`, W-R1).
fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    crate::model::atomic_file::write(path, bytes)
}

/// What [`Store::open`] found.
#[derive(Debug)]
pub struct Opened {
    pub store: Store,
    /// The unusable file was kept here; the store starts fresh.
    pub set_aside: Option<PathBuf>,
    /// Why the file was unusable, when it was.
    pub problem: Option<String>,
    /// Whether this session may write the file. False when it exists but
    /// could not be read: a save would replace contents nobody has seen.
    pub persist: bool,
    /// What an existing profile kept before `keybindings.json`
    /// ([`Store::open`]); `None` for a fresh one.
    pub legacy_keybindings: Option<Legacy>,
}

impl Opened {
    fn fresh(store: Store) -> Self {
        Self {
            store,
            set_aside: None,
            problem: None,
            persist: true,
            legacy_keybindings: None,
        }
    }

    fn corrupt(path: &Path, now_ms: i64, why: String) -> Self {
        let set_aside = match crate::model::atomic_file::set_aside(path, now_ms) {
            Ok(to) => Some(to),
            Err(e) => {
                log::warn!(
                    "{} is unusable and could not be moved aside: {e}",
                    path.display()
                );
                None
            }
        };
        // Saving is safe once the file is aside; if it could not be moved,
        // keep it and save nothing, as for an unreadable one.
        let persist = set_aside.is_some();
        Self {
            store: Store::default(),
            set_aside,
            problem: Some(why),
            persist,
            legacy_keybindings: None,
        }
    }

    fn unreadable(path: &Path, e: std::io::Error) -> Self {
        log::warn!("{} could not be read: {e}", path.display());
        Self {
            store: Store::default(),
            set_aside: None,
            problem: Some(e.to_string()),
            persist: false,
            legacy_keybindings: None,
        }
    }

    /// The toast for an unusable file, if there was one: where its
    /// contents went, or that the file is untouched and this session's
    /// changes will not be saved.
    pub fn notice(&self) -> Option<String> {
        let problem = self.problem.as_ref()?;
        Some(match &self.set_aside {
            Some(to) => format!(
                "Saved bookmarks, recents and windows could not be read and were reset. The old file was kept as {}",
                to.display()
            ),
            None => format!(
                "Saved bookmarks, recents and windows could not be read ({problem}). The file was left as it is, and changes in this session will not be saved"
            ),
        })
    }
}

/// Writes snapshots of `gpui-state.json` in the order they were taken,
/// from whichever thread: a snapshot older than the one already on disk is
/// dropped, so a deferred write finishing late never undoes a newer one.
/// Callers number snapshots with increasing generations.
#[derive(Clone, Default)]
pub struct Writer {
    written: std::sync::Arc<std::sync::Mutex<u64>>,
    /// Files written, skipped ones not counted.
    writes: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

impl Writer {
    /// Writes `bytes` unless a newer generation is already on disk.
    pub fn write(&self, path: &Path, bytes: &[u8], generation: u64) -> std::io::Result<()> {
        let mut written = self.written.lock().unwrap_or_else(|e| e.into_inner());
        if generation <= *written {
            return Ok(());
        }
        write_atomic(path, bytes)?;
        *written = generation;
        self.writes
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(())
    }

    /// How many files this writer wrote.
    pub fn writes(&self) -> usize {
        self.writes.load(std::sync::atomic::Ordering::Relaxed)
    }
}

#[cfg(test)]
mod bookmark_folder_tests {
    use super::Store;

    fn store() -> Store {
        let mut s = Store::default();
        for b in ["/a", "/b", "/c"] {
            s.add_bookmark(b);
        }
        s
    }

    fn filed(s: &Store, folder: usize) -> &[String] {
        &s.bookmark_folders[folder].bookmarks
    }

    /// A bookmark is in one place, whichever way it got there.
    #[test]
    fn a_bookmark_moves_between_the_folders_and_the_loose_ones() {
        let mut s = store();
        let work = s.new_bookmark_folder(None);
        s.file_bookmark("/b", Some(&work));
        assert_eq!(
            (s.bookmarks.join(" "), filed(&s, 0).join(" ")),
            ("/a /c".into(), "/b".into())
        );
        assert!(s.is_bookmarked("/b"));
        assert!(!s.add_bookmark("/b"), "it is bookmarked already");
        s.file_bookmark("/new", Some(&work));
        s.move_bookmark_onto("/a", "/new");
        assert_eq!(filed(&s, 0), ["/b", "/a", "/new"]);
        s.move_bookmark_onto("/new", "/b");
        assert_eq!(filed(&s, 0), ["/new", "/b", "/a"], "within a folder");
        s.move_bookmark_onto("/b", "/c");
        assert_eq!(s.bookmarks, ["/b", "/c"], "out of it");
        s.file_bookmark("/a", None);
        assert_eq!(s.bookmarks, ["/b", "/c", "/a"]);
        s.move_bookmark_onto("/a", "/gone");
        s.file_bookmark("/a", Some("no such folder"));
        assert_eq!(s.bookmarks, ["/b", "/c", "/a"], "no bookmark is lost");
        assert!(s.remove_bookmark("/new") && !s.is_bookmarked("/new"));
    }

    #[test]
    fn folder_names_are_unique_and_never_blank() {
        let mut s = store();
        assert_eq!(s.new_bookmark_folder(None), "New Folder");
        assert_eq!(s.new_bookmark_folder(None), "New Folder 2");
        s.rename_bookmark_folder("New Folder", "  Work ");
        s.rename_bookmark_folder("New Folder 2", "Work");
        s.rename_bookmark_folder("Work", "   ");
        s.rename_bookmark_folder("Work 2", "Work");
        let names: Vec<_> = s.bookmark_folders.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["Work", "Work 2"]);
    }

    /// #2445: folders go in folders, never round in a ring; renaming one
    /// keeps what is in it, and deleting one takes it all.
    #[test]
    fn folders_nest() {
        let mut s = store();
        let work = s.new_bookmark_folder(None);
        s.rename_bookmark_folder(&work, "Work");
        let inner = s.new_bookmark_folder(Some("Work"));
        let deep = s.new_bookmark_folder(Some(&inner));
        s.file_bookmark("/b", Some(&deep));
        s.file_folder("Work", Some(&deep));
        s.file_folder("Work", Some("Work"));
        s.file_folder("Work", Some("no such folder"));
        s.rename_bookmark_folder("Work", "Play");
        let inside = |s: &Store, folder: Option<&str>| -> Vec<String> {
            s.folders_in(folder).map(|f| f.name.clone()).collect()
        };
        assert_eq!(inside(&s, None), ["Play"]);
        assert_eq!(inside(&s, Some("Play")), [inner.as_str()]);
        assert_eq!(s.folder_tree("Play").len(), 3);
        s.file_folder(&deep, None);
        assert_eq!(inside(&s, None), ["Play", deep.as_str()]);
        s.file_folder(&deep, Some("Play"));
        s.delete_bookmark_folder(&inner);
        assert!(s.is_bookmarked("/b"), "beside it, not in it");
        s.delete_bookmark_folder("Play");
        assert!(s.bookmark_folders.is_empty() && !s.is_bookmarked("/b"));
    }

    /// Every folder of an edited file shows, once.
    #[test]
    fn folders_that_lead_nowhere_come_out() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("state.json");
        let folder = |name, parent| serde_json::json!({ "name": name, "parent": parent });
        let folders = [
            folder("a", "b"),
            folder("b", "a"),
            folder("c", "gone"),
            folder("d", "d"),
            folder("e", "c"),
            folder("e", "e"),
        ];
        let json = serde_json::json!({ "bookmarkFolders": folders });
        std::fs::write(&file, json.to_string()).unwrap();
        let s = Store::load(&file);
        let outer = s.folders_in(None).map(|f| f.name.clone());
        let mut shown: Vec<String> = outer
            .collect::<Vec<_>>()
            .iter()
            .flat_map(|f| s.folder_tree(f))
            .map(|f| f.name.clone())
            .collect();
        shown.sort();
        assert_eq!(shown, ["a", "b", "c", "d", "e", "e 2"]);
    }

    /// They are saved, and a file without them, or with something else in
    /// their place, still loads.
    #[test]
    fn folders_are_saved_and_older_files_load() {
        let mut s = store();
        let work = s.new_bookmark_folder(None);
        s.file_bookmark("/b", Some(&work));
        s.new_bookmark_folder(Some(&work));
        let back: Store = serde_json::from_slice(&s.to_bytes().unwrap()).unwrap();
        assert_eq!(back.bookmark_folders, s.bookmark_folders);
        for file in [
            r#"{"bookmarks":["/a"]}"#,
            r#"{"bookmarks":["/a"],"bookmarkFolders":3}"#,
        ] {
            let old: Store = serde_json::from_str(file).unwrap();
            assert_eq!(old.bookmarks, ["/a"]);
            assert!(old.bookmark_folders.is_empty());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: i64 = 3_600_000;

    /// RM-21: folder sorts persist in document order, and a `sortPrefs`
    /// of the wrong type is dropped alone (bookmarks survive it).
    #[test]
    fn sort_prefs_round_trip_in_order_and_a_bad_value_is_dropped_alone() {
        let json = r#"{"bookmarks":["/x"],"sortPrefs":{"/z":{"sortBy":"size","sortAscending":false},"/a":{"sortBy":"name","sortAscending":true}}}"#;
        let store: Store = serde_json::from_str(json).unwrap();
        assert_eq!(store.sort_prefs.len(), 2);
        let out = String::from_utf8(store.to_bytes().unwrap()).unwrap();
        assert!(
            out.find("\"/z\"").unwrap() < out.find("\"/a\"").unwrap(),
            "insertion order kept: {out}"
        );
        for bad in [r#""size""#, "[1]", "null", "7"] {
            let store: Store =
                serde_json::from_str(&format!(r#"{{"bookmarks":["/x"],"sortPrefs":{bad}}}"#))
                    .unwrap();
            assert_eq!(store.bookmarks, vec!["/x".to_string()], "{bad}");
            assert!(store.sort_prefs.is_empty(), "{bad}");
        }
    }

    #[test]
    fn frecency_weights_recent_accesses() {
        assert_eq!(frecency_score(&[0], 0), 1.0);
        assert!((frecency_score(&[0], HOUR) - 0.5).abs() < 1e-9);
        assert_eq!(
            frecency_score(&[10], 0),
            1.0,
            "future accesses clamp to now"
        );
    }

    #[test]
    fn a_downvote_lowers_the_score_now_and_recovers_with_use() {
        let mut s = Store::default();
        for t in [1, 2, 3, 4] {
            s.record_access("/a", t * HOUR);
        }
        s.record_access("/b", HOUR);
        let before = s.frecency_of("/a", 4 * HOUR);
        s.downvote("/a", false);
        let after = s.frecency_of("/a", 4 * HOUR);
        assert!(after < before, "{after} < {before}");
        assert!(after > 0.0, "a soft penalty, not a blacklist");
        s.record_access("/a", 5 * HOUR);
        assert!(s.frecency_of("/a", 5 * HOUR) > after);
        s.downvote("/b", false);
        assert_eq!(s.frecency_of("/b", HOUR), 0.0, "a single access goes");
        s.downvote("/missing", true);
        // Dismissing from Recent also hides it until the next use.
        s.dismiss_recent("/a");
        assert!(s.recent_folders("/home", None, 5 * HOUR, 10).is_empty());
        s.record_access("/a", 6 * HOUR);
        assert_eq!(s.recent_folders("/home", None, 6 * HOUR, 10), ["/a"]);
    }

    #[test]
    fn recent_excludes_home_bookmarks_and_dismissed() {
        let mut s = Store::default();
        for p in [
            "/home/u",
            "/home/u/a",
            "/home/u/b",
            "/home/u/Downloads",
            "/",
            "/home/u/c",
        ] {
            s.record_access(p, 0);
        }
        s.record_access("/home/u/b", 0);
        s.add_bookmark("/home/u/c");
        s.dismiss_recent("/home/u/a");
        assert_eq!(s.recent_folders("/home/u", None, HOUR, 6), ["/home/u/b"]);
        // Its one access was forgotten (`dismissRecent` downvotes); the
        // next use lists it again, tied with b's two older accesses.
        s.record_access("/home/u/a", HOUR);
        let mut listed = s.recent_folders("/home/u", None, HOUR, 6);
        listed.sort();
        assert_eq!(
            listed,
            ["/home/u/a", "/home/u/b"],
            "re-access lists it again"
        );
    }

    #[test]
    fn the_trash_folder_never_lists_as_recent() {
        let mut s = Store::default();
        s.record_access("/home/u/.local/share/Trash/files", 0);
        s.record_access("/home/u/.local/share/Trash/files/old", 0);
        s.record_access("/home/u/work", 0);
        let trash = Some("/home/u/.local/share/Trash/files");
        assert_eq!(s.recent_folders("/home/u", trash, 0, 6), ["/home/u/work"]);
    }

    #[test]
    fn recents_are_newest_first_deduplicated_and_capped() {
        let mut s = Store::default();
        s.add_recent("/a", true);
        s.add_recent("/b.txt", false);
        s.add_recent("/a", true);
        let paths: Vec<&str> = s.recent.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(paths, ["/a", "/b.txt"]);
        for i in 0..(MAX_RECENT_ENTRIES + 5) {
            s.add_recent(&format!("/d{i}"), true);
        }
        assert_eq!(s.recent.len(), MAX_RECENT_ENTRIES);
    }

    /// KEYS-R2 (`recentFilesStore.clear`): the recent list empties; folder
    /// frecency, which the sidebar's Recent ranks, stays.
    #[test]
    fn clearing_recents_keeps_folder_frecency() {
        let mut s = Store::default();
        s.record_access("/work", 0);
        s.add_recent("/work/a.txt", false);
        s.add_recent("/work", true);
        s.clear_recent();
        assert!(s.recent.is_empty());
        assert_eq!(s.recent_folders("/home/u", None, 0, 6), ["/work"]);
    }

    /// PICK2-R1: the command history lives in the shared history, so the
    /// file never gets it; a legacy `commandFrecency` entry survives saves
    /// (for the shared history's one-time import), each well-formed entry of
    /// it read alone, until it is taken.
    #[test]
    fn the_legacy_command_history_is_kept_until_taken_and_reads_leniently() {
        let mut s: Store = serde_json::from_value(serde_json::json!({
            "bookmarks": ["/b"],
            "commandFrecency": [{ "id": "a", "accesses": [1] }, { "id": 3 }, "x"],
        }))
        .unwrap();
        assert!(s.command_frecency.is_empty(), "not the view");
        let legacy = s.legacy_command_history().expect("kept");
        assert_eq!(legacy.len(), 1);
        assert_eq!(
            (legacy[0].id.as_str(), &legacy[0].accesses[..]),
            ("a", &[1][..])
        );
        s.track_command("view.zoomIn", 2_000);
        let json: serde_json::Value = serde_json::from_slice(&s.to_bytes().unwrap()).unwrap();
        assert_eq!(
            json["commandFrecency"][0]["id"], "a",
            "the legacy entry survives"
        );
        assert_eq!(
            json["commandFrecency"].as_array().unwrap().len(),
            3,
            "as written"
        );
        s.unknown.remove(LEGACY_COMMAND_HISTORY);
        let json: serde_json::Value = serde_json::from_slice(&s.to_bytes().unwrap()).unwrap();
        assert_eq!(json.get("commandFrecency"), None, "uses are never written");
        let broken: Store = serde_json::from_value(
            serde_json::json!({ "bookmarks": ["/b"], "commandFrecency": "nope" }),
        )
        .unwrap();
        assert_eq!(broken.legacy_command_history(), Some(Vec::new()));
        assert_eq!(broken.bookmarks, ["/b"]);
        assert_eq!(Store::default().legacy_command_history(), None);
    }

    #[test]
    fn prune_drops_missing_paths_from_both_histories() {
        let mut s = Store::default();
        s.record_access("/gone", 0);
        s.record_access("/kept", 0);
        s.add_recent("/gone", true);
        s.add_recent("/kept/file.txt", false);
        assert_eq!(
            s.history_paths(),
            ["/gone", "/kept", "/kept/file.txt"],
            "each path once"
        );
        assert!(s.prune(&["/gone".to_string()]));
        assert_eq!(s.recent_folders("/home/u", None, 0, 6), ["/kept"]);
        assert_eq!(s.recent.len(), 1);
        assert!(!s.prune(&["/gone".to_string()]), "nothing left to drop");
    }

    #[test]
    fn access_lists_are_capped() {
        let mut s = Store::default();
        for t in 0..25 {
            s.record_access("/x", t);
        }
        assert_eq!(s.frecency[0].accesses.len(), MAX_ACCESSES_PER_ENTRY);
        assert_eq!(s.frecency[0].accesses[0], 15);
        for i in 0..(MAX_FRECENCY_ENTRIES + 5) {
            s.record_access(&format!("/d{i}"), 1_000_000);
        }
        assert_eq!(s.frecency.len(), MAX_FRECENCY_ENTRIES);
    }

    #[test]
    fn round_trip_and_malformed_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested/state.json");
        let mut s = Store::default();
        s.add_bookmark("/x");
        s.save(&path).unwrap();
        let loaded = Store::load(&path);
        assert_eq!(loaded, s);
        // KEYS-R1: overrides are `keybindings.json`'s, never this file's.
        s.keybindings.insert("edit.copy".into(), None);
        let json: serde_json::Value = serde_json::from_slice(&s.to_bytes().unwrap()).unwrap();
        assert_eq!(json.get(LEGACY_KEYBINDINGS), None);
        std::fs::write(&path, b"{not json").unwrap();
        assert_eq!(Store::load(&path), Store::default());
    }

    /// The defaults a profile whose file could not be used starts from.
    fn existing_profile_defaults() -> Store {
        Store::default()
    }

    /// W-R1: an unreadable store is never silently replaced by defaults.
    /// It is moved aside, byte for byte, the next save writes a fresh file
    /// beside it, and the caller has a notice naming where it went.
    #[test]
    fn a_corrupt_store_is_kept_aside_and_reported() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("gpui-state.json");
        let garbage = br#"{"bookmarks":["/kept"],"#.to_vec();
        std::fs::write(&path, &garbage).unwrap();
        let opened = Store::open(&path, 1_700_000_000_000);
        assert_eq!(opened.store, existing_profile_defaults());
        let aside = opened.set_aside.clone().expect("moved aside");
        assert_eq!(
            aside.file_name().unwrap(),
            "gpui-state.json.corrupt-1700000000000"
        );
        assert_eq!(std::fs::read(&aside).unwrap(), garbage);
        let notice = opened.notice().expect("a notice");
        assert!(notice.contains(&aside.display().to_string()), "{notice}");
        // The fresh store saves beside it; the corrupt copy stays.
        let mut fresh = opened.store;
        fresh.add_bookmark("/new");
        fresh.save(&path).unwrap();
        assert_eq!(Store::open(&path, 0).store.bookmarks, ["/new"]);
        assert_eq!(std::fs::read(&aside).unwrap(), garbage);
        // A wrongly typed required field is corrupt too, not a reset.
        std::fs::write(&path, br#"{"bookmarks": 5}"#).unwrap();
        assert!(Store::open(&path, 2).set_aside.is_some());
    }

    /// An I/O error is not corruption: the file stays where it is, byte
    /// for byte, and the session must not save over it.
    #[test]
    fn an_unreadable_store_is_left_alone_and_not_saved_over() {
        let dir = tempfile::tempdir().unwrap();
        // A folder where the file should be: reading it fails (EISDIR on
        // Unix, access denied on Windows), never NotFound.
        let path = dir.path().join("gpui-state.json");
        std::fs::create_dir(&path).unwrap();
        std::fs::write(path.join("inside"), b"kept").unwrap();
        let opened = Store::open(&path, 7);
        assert_eq!(opened.store, existing_profile_defaults());
        assert!(!opened.persist, "nothing may replace it this session");
        assert_eq!(opened.set_aside, None, "not moved aside");
        assert!(path.is_dir());
        assert_eq!(std::fs::read(path.join("inside")).unwrap(), b"kept");
        let notice = opened.notice().expect("a notice");
        assert!(notice.contains("will not be saved"), "{notice}");
        let siblings: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(siblings, ["gpui-state.json"], "no corrupt copy");
        // A parse failure still persists once the file is aside.
        let other = dir.path().join("other.json");
        std::fs::write(&other, b"{torn").unwrap();
        assert!(Store::open(&other, 7).persist);
    }

    /// A write killed between creating its temp file and the rename
    /// leaves `.<name>.tmp-<pid>-<seq>` behind; the next open sweeps it,
    /// but never a temp file another process may be writing right now.
    #[test]
    fn open_sweeps_temp_files_a_crashed_write_left() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("gpui-state.json");
        let crashed = dir.path().join(".gpui-state.json.tmp-4242-7");
        let in_flight = dir.path().join(".gpui-state.json.tmp-4243-1");
        let unrelated = dir.path().join(".settings.json.tmp-4242-7");
        for p in [&crashed, &in_flight, &unrelated] {
            std::fs::write(p, b"{half").unwrap();
        }
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        for p in [&crashed, &unrelated] {
            std::fs::File::options()
                .write(true)
                .open(p)
                .unwrap()
                .set_modified(old)
                .unwrap();
        }
        let opened = Store::open(&path, 0);
        assert!(opened.persist && opened.notice().is_none());
        assert!(!crashed.exists(), "an old temp file of this store goes");
        assert!(in_flight.exists(), "a fresh one may be another writer's");
        assert!(unrelated.exists(), "another file's temp files are not ours");
    }

    #[test]
    fn a_first_run_takes_the_webview_apps_bookmarks_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("gpui-state.json");
        let bookmarks = dir.path().join("bookmarks.json");
        let open = || Store::open(&path, 0).store.bookmarks;
        assert!(open().is_empty());
        std::fs::write(&bookmarks, "not json").unwrap();
        assert!(open().is_empty());
        std::fs::write(
            &bookmarks,
            r#"[{"name":"a","path":"/a","icon":"folder"},{"path":7},null,{"path":"/a"},{"path":"/b"}]"#,
        )
        .unwrap();
        assert_eq!(open(), ["/a", "/b"]);
        // A profile this shell has written keeps its own.
        std::fs::write(&path, r#"{"bookmarks":[]}"#).unwrap();
        assert!(open().is_empty());
    }

    #[test]
    fn a_missing_or_empty_store_opens_fresh_without_a_notice() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("gpui-state.json");
        let missing = Store::open(&path, 0);
        assert!(missing.notice().is_none() && missing.set_aside.is_none());
        std::fs::write(&path, b"  \n").unwrap();
        let empty = Store::open(&path, 0);
        assert!(empty.notice().is_none());
        assert!(path.exists(), "an empty file is not moved");
        let mut s = Store::default();
        s.add_bookmark("/b");
        s.save(&path).unwrap();
        let read = Store::open(&path, 0);
        assert_eq!(read.store.bookmarks, ["/b"]);
        assert!(read.notice().is_none());
    }

    #[test]
    fn a_bad_legacy_keybinding_entry_does_not_reset_the_store() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.json");
        std::fs::write(
            &path,
            br#"{"bookmarks":["/b"],"keybindings":{"edit.copy":"Ctrl+K","edit.cut":42,"edit.paste":null}}"#,
        )
        .unwrap();
        let opened = Store::open(&path, 0);
        assert_eq!(opened.store.bookmarks, ["/b"]);
        let legacy = opened.legacy_keybindings.expect("an existing profile");
        assert_eq!(legacy.bindings.len(), 2);
        assert_eq!(legacy.bindings["edit.copy"].as_deref(), Some("Ctrl+K"));
        assert_eq!(legacy.bindings["edit.paste"], None);
        std::fs::write(&path, br#"{"bookmarks":["/b"],"keybindings":"nope"}"#).unwrap();
        let opened = Store::open(&path, 0);
        assert_eq!(opened.store.bookmarks, ["/b"]);
        assert_eq!(opened.legacy_keybindings, Some(Legacy::default()));
    }

    /// #167 (`a04284eb3`): a saved session whose windows lack a tab array
    /// (or is not a list at all) restores nothing, so the launch opens a
    /// fresh window, and never costs the rest of the store or a notice.
    #[test]
    fn a_malformed_session_opens_fresh_and_keeps_the_store() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.json");
        for session in [
            r#"[{"tabs":{}},{"activeTab":0}]"#,
            r#"{"left":{},"right":{}}"#,
            r#"[{"tabs":"x"}]"#,
        ] {
            let json = format!(r#"{{"bookmarks":["/b"],"session":{session}}}"#);
            std::fs::write(&path, json).unwrap();
            let opened = Store::open(&path, 1);
            assert!(opened.notice().is_none(), "{session}");
            assert_eq!(opened.store.bookmarks, ["/b"], "{session}");
            assert!(opened.store.session.is_empty(), "{session}");
        }
    }

    #[test]
    fn system_rows_and_bookmarks() {
        let mut s = Store::default();
        s.hidden_system_folders.push("Music".into());
        let rows = s.system_folders("/home/u");
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0].1, "/home/u/Downloads");
        assert!(s.add_bookmark("/p") && !s.add_bookmark("/p"));
        assert!(s.remove_bookmark("/p") && !s.remove_bookmark("/p"));
    }

    #[test]
    fn writer_never_replaces_a_newer_snapshot_with_an_older_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join("gpui-state.json");
        let w = Writer::default();
        w.write(&path, b"two", 2).unwrap();
        w.write(&path, b"one", 1).unwrap();
        assert_eq!(
            std::fs::read(&path).unwrap(),
            b"two",
            "late older write dropped"
        );
        w.write(&path, b"two again", 2).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"two");
        w.clone().write(&path, b"three", 3).unwrap();
        assert_eq!(
            std::fs::read(&path).unwrap(),
            b"three",
            "clones share order"
        );
        let leftovers: Vec<_> = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_str().is_some_and(|n| n.contains(".tmp")))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }

    /// KEYS-R1: what an existing profile kept before `keybindings.json`,
    /// for its one-time merge (`model::keybindings_file::load`; the ledger
    /// cases are `domain::keybinding_migration::tests::plan` and
    /// `tests/ui/keybindings_file.rs`).
    mod legacy_keybindings {
        use super::*;

        fn profile(state: Option<&str>) -> (tempfile::TempDir, PathBuf) {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("gpui-state.json");
            if let Some(text) = state {
                std::fs::write(&path, text).unwrap();
            }
            (dir, path)
        }

        fn legacy(path: &Path) -> Option<Legacy> {
            Store::open(path, 0).legacy_keybindings
        }

        #[test]
        fn a_fresh_profile_has_none() {
            let (_d, path) = profile(None);
            assert_eq!(legacy(&path), None);
            assert!(!path.exists(), "nothing written");
        }

        /// PX6-N2: only the store's own keybinding entry (or stamp) marks an
        /// existing install; the parity harness seeds bookmarks alone.
        #[test]
        fn a_profile_without_a_keybinding_entry_is_a_fresh_install() {
            for text in [r#"{"bookmarks":["/b"]}"#, "  \n"] {
                let (_d, path) = profile(Some(text));
                assert_eq!(legacy(&path), None, "{text:?}");
                assert_eq!(std::fs::read_to_string(&path).unwrap(), text, "untouched");
            }
        }

        #[test]
        fn the_entry_and_the_stamp_are_the_legacy() {
            let (_d, path) = profile(Some(r#"{"keybindings":{"view.toggleSidebar":"F9"}}"#));
            std::fs::write(keybindings_version_path(&path), "1").unwrap();
            assert_eq!(
                legacy(&path),
                Some(Legacy {
                    bindings: [("view.toggleSidebar".to_string(), Some("F9".to_string()))].into(),
                    version: 1,
                })
            );
            // A stamp alone is a merged profile: the stamp file is kept.
            let (_d, path) = profile(Some(r#"{"bookmarks":[]}"#));
            std::fs::write(keybindings_version_path(&path), "1").unwrap();
            assert_eq!(legacy(&path), None);
        }

        #[test]
        fn an_unusable_or_set_aside_profile_is_an_existing_one() {
            let (_d, path) = profile(Some("{ not json"));
            assert_eq!(legacy(&path), Some(Legacy::default()));
            let (_d, path) = profile(None);
            std::fs::write(path.with_file_name("gpui-state.json.corrupt-5"), "{ x").unwrap();
            assert_eq!(legacy(&path), Some(Legacy::default()));
        }

        /// The entry survives this build's saves until it is removed; unknown
        /// fields are kept throughout.
        #[test]
        fn the_entry_survives_saves_until_forgotten() {
            let (_d, path) = profile(Some(
                r#"{"bookmarks":["/b"],"keybindings":{"edit.copy":null},"futureField":{"a":[1,2]}}"#,
            ));
            std::fs::write(keybindings_version_path(&path), "1").unwrap();
            let mut store = Store::open(&path, 0).store;
            store.add_bookmark("/c");
            store.save(&path).unwrap();
            let file = |p: &Path| -> serde_json::Value {
                serde_json::from_slice(&std::fs::read(p).unwrap()).unwrap()
            };
            assert_eq!(
                file(&path)["keybindings"],
                serde_json::json!({"edit.copy": null})
            );
            store.unknown.remove(LEGACY_KEYBINDINGS);
            store.save(&path).unwrap();
            assert_eq!(file(&path).get("keybindings"), None);
            assert_eq!(file(&path)["futureField"], serde_json::json!({"a": [1, 2]}));
            assert_eq!(file(&path)["bookmarks"], serde_json::json!(["/b", "/c"]));
            assert_eq!(legacy(&path), None, "a fresh profile from here on");
        }
    }
}
