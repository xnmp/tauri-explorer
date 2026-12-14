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

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Store {
    pub bookmarks: Vec<String>,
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
    #[serde(deserialize_with = "lenient_flags")]
    pub plugins: std::collections::BTreeMap<String, bool>,
    /// AI Rename's settings: suggestions per request (1-5) and the rename
    /// box's suggestion (`plugin.ai-rename`'s `count`, `inlineAutocomplete`).
    #[serde(deserialize_with = "lenient_option")]
    pub ai_rename_count: Option<u8>,
    #[serde(deserialize_with = "lenient_option")]
    pub ai_rename_inline: Option<bool>,
    /// Persisted git-graph layout preferences and per-repo filter curation
    /// (`state/git-graph-view-prefs.svelte.ts`, `git-graph-col-*`, #341, #372,
    /// #402, #458, #527).
    #[serde(default)]
    pub git_graph: GitGraphPrefs,
    /// Persisted open windows and their tabs/split trees for cold-start
    /// session restore (`window-tabs.svelte.ts`, RM-30).
    #[serde(default, deserialize_with = "lenient_session")]
    pub session: Vec<crate::domain::window_session::SavedWindow>,
    /// Recently closed tabs and closed windows shared across windows and
    /// restarts (`closed-tabs.ts`, A:122, `d9c8e661a`).
    #[serde(default, deserialize_with = "lenient_closed_tabs")]
    pub closed_tabs: Vec<crate::domain::window_session::ClosedTabRecord>,
    /// Per-folder sorts (`explorer-sort-prefs`, RM-21), in the WebView's
    /// shape (`domain::sort_prefs`).
    #[serde(default, deserialize_with = "lenient_sort_prefs")]
    pub sort_prefs: crate::domain::sort_prefs::SortPrefs,
    /// Saved named workspaces (`explorer-workspaces`, #228): renaming a
    /// split tab saves one; "Workspaces: Open..." restores it.
    #[serde(default, deserialize_with = "lenient_workspaces")]
    pub workspaces: Vec<crate::domain::window_session::SavedWorkspace>,
    /// The file picker's sidebar and Miller switches
    /// (`explorer-file-picker-prefs`, a `localStorage` key in the WebView,
    /// so per shell), lenient field by field.
    pub file_picker: crate::domain::file_picker::PickerPrefs,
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

/// A value of the wrong type reads as unset instead of failing the store.
fn lenient_option<'de, D: Deserializer<'de>, T: serde::de::DeserializeOwned>(
    d: D,
) -> Result<Option<T>, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    Ok(serde_json::from_value(value).ok())
}

/// Keeps the boolean entries of a flag map; anything else is dropped, so a
/// hand edit cannot reset the whole store.
fn lenient_flags<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<std::collections::BTreeMap<String, bool>, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    Ok(value
        .as_object()
        .map(|m| {
            m.iter()
                .filter_map(|(k, v)| v.as_bool().map(|b| (k.clone(), b)))
                .collect()
        })
        .unwrap_or_default())
}

/// A `sortPrefs` that is not an object reads as none remembered.
fn lenient_sort_prefs<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<crate::domain::sort_prefs::SortPrefs, D::Error> {
    // Untagged buffering keeps the map's order (a `serde_json::Value`
    // object would sort it) and swallows any other value.
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Either {
        Prefs(crate::domain::sort_prefs::SortPrefs),
        Other(serde::de::IgnoredAny),
    }
    Ok(match Either::deserialize(d)? {
        Either::Prefs(prefs) => prefs,
        Either::Other(_) => Default::default(),
    })
}

fn lenient_workspaces<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<crate::domain::window_session::SavedWorkspace>, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    // Each entry on its own, so one malformed workspace drops alone.
    let raw: Vec<crate::domain::window_session::SavedWorkspace> = value
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|v| serde_json::from_value(v.clone()).ok())
                .collect()
        })
        .unwrap_or_default();
    Ok(crate::domain::window_session::normalize_workspaces(raw))
}

fn lenient_session<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<crate::domain::window_session::SavedWindow>, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    let raw: Vec<crate::domain::window_session::SavedWindow> =
        serde_json::from_value(value).unwrap_or_default();
    Ok(crate::domain::window_session::normalize_session(raw))
}

fn lenient_closed_tabs<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<crate::domain::window_session::ClosedTabRecord>, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    let raw: Vec<crate::domain::window_session::ClosedTabRecord> =
        serde_json::from_value(value).unwrap_or_default();
    Ok(crate::domain::window_session::normalize_closed_tabs(raw))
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
    /// entry and the stamp file. Only that entry or the stamp marks an
    /// existing profile, as the WebView counts only its own keybinding keys
    /// (harnesses seed other state on fresh installs, PX6-N2); so does a
    /// file that cannot be read or parsed, or a copy set aside as corrupt
    /// (another process's set-aside in flight: macOS and Windows run no
    /// single instance). Nothing is written here.
    pub fn open(path: &Path, now_ms: i64) -> Opened {
        crate::model::atomic_file::sweep_stale_temps(path);
        let (mut opened, existed) = match std::fs::read(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (
                Opened::fresh(Store::default()),
                crate::model::atomic_file::was_set_aside(path),
            ),
            Err(e) => (Opened::unreadable(path, e), true),
            Ok(bytes) if bytes.iter().all(u8::is_ascii_whitespace) => (
                Opened::fresh(Store::default()),
                crate::model::atomic_file::was_set_aside(path),
            ),
            Ok(bytes) => match serde_json::from_slice::<Store>(&bytes) {
                Ok(store) => (Opened::fresh(store), false),
                Err(e) => (Opened::corrupt(path, now_ms, e.to_string()), true),
            },
        };
        let stamp_path = keybindings_version_path(path);
        let kept = opened.store.unknown.get(LEGACY_KEYBINDINGS);
        if existed || kept.is_some() || stamp_path.exists() {
            opened.legacy_keybindings = Some(Legacy {
                bindings: kept
                    .map(keybinding_migration::stored_bindings)
                    .unwrap_or_default(),
                version: read_keybindings_version(&stamp_path),
            });
        }
        opened
    }

    /// `keybindings.json` holds the legacy overrides now: the file's entry
    /// goes with the next write, and the stamp file at once.
    pub fn forget_legacy_keybindings(&mut self, path: &Path) {
        self.unknown.remove(LEGACY_KEYBINDINGS);
        let stamp = keybindings_version_path(path);
        if let Err(e) = std::fs::remove_file(&stamp) {
            if e.kind() != std::io::ErrorKind::NotFound {
                log::warn!("{} could not be removed: {e}", stamp.display());
            }
        }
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

    /// Reads the file as it is, tolerating a missing or malformed one
    /// (defaults instead) and changing nothing on disk. The app opens its
    /// store with [`Store::open`]; this is for reading a snapshot back.
    pub fn load(path: &Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    /// Atomic write (temp file + rename).
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        write_atomic(path, &self.to_bytes()?)
    }

    /// The file's contents for this state.
    pub fn to_bytes(&self) -> std::io::Result<Vec<u8>> {
        serde_json::to_vec_pretty(self).map_err(std::io::Error::other)
    }

    pub fn is_bookmarked(&self, path: &str) -> bool {
        self.bookmarks.iter().any(|b| b == path)
    }

    pub fn add_bookmark(&mut self, path: &str) -> bool {
        if self.is_bookmarked(path) {
            return false;
        }
        self.bookmarks.push(path.to_string());
        true
    }

    pub fn remove_bookmark(&mut self, path: &str) -> bool {
        let before = self.bookmarks.len();
        self.bookmarks.retain(|b| b != path);
        before != self.bookmarks.len()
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

    /// A file was opened (or otherwise worked on): its folder gains
    /// frecency (`recordFileAction`). Plain navigation records nothing here,
    /// so browsing through folders does not rank them (`4bf441b63`).
    pub fn record_file_action(&mut self, file: &str, now_ms: i64) {
        if let Some(dir) = paths::parent(file) {
            self.record_access(&dir, now_ms);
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
    fn a_file_action_ranks_its_folder() {
        let mut s = Store::default();
        s.record_file_action("/home/u/work/notes.txt", 0);
        assert_eq!(s.recent_folders("/home/u", None, 0, 6), ["/home/u/work"]);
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
    /// `tests/ui_keybindings_file.rs`).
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
            // A stamp alone (an earlier build's fresh install) counts too.
            let (_d, path) = profile(Some(r#"{"bookmarks":[]}"#));
            std::fs::write(keybindings_version_path(&path), "1").unwrap();
            assert_eq!(
                legacy(&path),
                Some(Legacy {
                    bindings: Overrides::new(),
                    version: 1
                })
            );
        }

        #[test]
        fn an_unusable_or_set_aside_profile_is_an_existing_one() {
            let (_d, path) = profile(Some("{ not json"));
            assert_eq!(legacy(&path), Some(Legacy::default()));
            let (_d, path) = profile(None);
            std::fs::write(path.with_file_name("gpui-state.json.corrupt-5"), "{ x").unwrap();
            assert_eq!(legacy(&path), Some(Legacy::default()));
        }

        /// The entry survives this build's saves until it is forgotten, and
        /// then the stamp file goes too; unknown fields are kept throughout.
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
            store.forget_legacy_keybindings(&path);
            store.save(&path).unwrap();
            assert_eq!(file(&path).get("keybindings"), None);
            assert!(!keybindings_version_path(&path).exists());
            assert_eq!(file(&path)["futureField"], serde_json::json!({"a": [1, 2]}));
            assert_eq!(file(&path)["bookmarks"], serde_json::json!(["/b", "/c"]));
            assert_eq!(legacy(&path), None, "a fresh profile from here on");
        }
    }
}
