//! The shared `settings.json`: the WebView shell's store of record
//! (`src/lib/state/settings.svelte.ts` via `src-tauri/src/config.rs`), read
//! and written by this shell too, so a preference set in either shell (or
//! by hand, ADR 0004) applies to both.
//!
//! Sharing one file with other writers drives three rules:
//!
//! - **Lenient load.** Each known key is adopted on its own; a key with a
//!   value of the wrong type keeps its default without discarding the rest.
//!   Keys this shell does not model are ignored.
//! - **Per-key merge on save, through the platform's writer.** A save sends
//!   `explorer_platform::config_merge` exactly the top-level keys this shell
//!   changed since it last loaded or saved ([`SettingsFile::changes`]), as the
//!   WebView's `config-merge-sync.ts` does: it takes the config folder's
//!   `.config-merge.lock` (the WebView's merges take the same lock), re-reads
//!   the file, applies the keys and renames with a compare-and-retry against
//!   editors (#2093). Keys it does not model, and keys another writer
//!   changed meanwhile, survive untouched. An object-valued key is merged
//!   entry by entry against the file read just before the merge, so its
//!   entries this shell does not model survive too.
//! - **Never clobber what it cannot read.** The platform refuses a file that
//!   is unreadable, not a JSON object or over 4 MiB; the save fails, the change
//!   stays pending in memory (a reload keeps it) and goes out once the file is
//!   usable again. Every merge carries the shell's whole document as its
//!   `seed`, so a missing or blank file comes back whole, never as the one key
//!   that changed.
//!
//! The platform writes through a symlinked `settings.json` to its final
//! target (dotfile managers link it; a dangling link's target is created), by
//! renaming a flushed owner-only (0600 on Unix: the file can hold plugin API
//! keys) temporary file beside the target.

use std::path::{Path, PathBuf};

use explorer_platform::config_merge::{self, ConfigChanges, MergeError};
use serde_json::{Map, Value};

use crate::domain::settings::Settings;

pub const FILE_NAME: &str = "settings.json";
/// Larger files are refused rather than parsed (`MAX_PERSISTED_SETTINGS_BYTES`
/// in the WebView is far smaller; this only bounds pathological input). The
/// platform's merge refuses the same files.
pub const MAX_BYTES: u64 = config_merge::MAX_CONFIG_BYTES;

#[derive(Debug)]
pub enum ReadError {
    Missing,
    Unreadable(std::io::Error),
    TooLarge,
    NotAnObject,
}

impl std::fmt::Display for ReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ReadError::Missing => write!(f, "settings file is missing"),
            ReadError::Unreadable(e) => write!(f, "settings file is unreadable: {e}"),
            ReadError::TooLarge => write!(f, "settings file is larger than {MAX_BYTES} bytes"),
            ReadError::NotAnObject => write!(f, "settings file is not a JSON object"),
        }
    }
}

impl ReadError {
    /// The platform merge's refusal of the same file, so a save refused
    /// before it reaches the merge reports what the merge would.
    fn refusal(self) -> MergeError {
        match self {
            ReadError::Missing => MergeError::Unreadable(std::io::ErrorKind::NotFound.into()),
            ReadError::Unreadable(e) => MergeError::Unreadable(e),
            ReadError::TooLarge => MergeError::TooLarge,
            ReadError::NotAnObject => MergeError::NotAnObject,
        }
    }
}

/// Reads the file as a JSON object; `None` when it is blank. Judged as the
/// platform's merge judges it: a leading UTF-8 BOM (PowerShell 5, older
/// Notepad) is accepted, anything over [`MAX_BYTES`] is refused.
fn read_file(path: &Path) -> Result<Option<Map<String, Value>>, ReadError> {
    use std::io::Read as _;
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(ReadError::Missing),
        Err(e) => return Err(ReadError::Unreadable(e)),
    };
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(ReadError::Unreadable)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(ReadError::TooLarge);
    }
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok(None);
    }
    match serde_json::from_slice::<Value>(bytes) {
        Ok(Value::Object(map)) => Ok(Some(map)),
        _ => Err(ReadError::NotAnObject),
    }
}

/// Reads the file as a JSON object. The WebView treats an empty file as
/// holding nothing to adopt, so a blank one reads as `{}`.
pub fn read_object(path: &Path) -> Result<Map<String, Value>, ReadError> {
    read_file(path).map(Option::unwrap_or_default)
}

fn object_of(settings: &Settings) -> Map<String, Value> {
    match serde_json::to_value(settings) {
        Ok(Value::Object(map)) => map,
        _ => Map::new(),
    }
}

/// Settings from a persisted object, key by key: a value that does not fit
/// its key, or a number its rule rejects (`NUMERIC_SETTINGS`), keeps that
/// key's default. The result is sanitized.
pub fn settings_from(file: &Map<String, Value>) -> Settings {
    let mut merged = object_of(&Settings::default());
    for (key, value) in file {
        let Some(slot) = merged.get_mut(key) else {
            continue;
        };
        if !crate::domain::settings::persisted_number_ok(key, value) {
            continue;
        }
        let previous = std::mem::replace(slot, value.clone());
        if serde_json::from_value::<Settings>(Value::Object(merged.clone())).is_err() {
            merged.insert(key.clone(), previous);
        }
    }
    let mut settings: Settings = serde_json::from_value(Value::Object(merged)).unwrap_or_default();
    let stored_version = crate::domain::settings::stored_version(file);
    // `settings-migration.ts` v1 (#471/#506): a blob from before it pinned
    // `tabTitleGitRoot` to false by whole-object persistence; it reads as
    // the default, as the WebView migrates it.
    if stored_version < 1 {
        settings.tab_title_git_root = Settings::default().tab_title_git_root;
    }
    // Legacy layout migration (`settings-migration.ts` v2,
    // `legacyLayoutThemeId`, #1306): before layout themes existed,
    // `floatingIslands`, `macOsVibrancy` or a non-"off" `windowsBackdrop` all
    // implied the Floating Islands arrangement. Only below v2, and only when
    // the blob has no `layoutTheme` key at all (`Object.hasOwn`).
    if stored_version < 2 && !file.contains_key("layoutTheme") {
        let legacy_islands = file.get("floatingIslands").and_then(Value::as_bool) == Some(true)
            || file.get("macOsVibrancy").and_then(Value::as_bool) == Some(true)
            || file
                .get("windowsBackdrop")
                .and_then(Value::as_str)
                .is_some_and(|s| s != "off");
        if legacy_islands {
            settings.layout_theme = crate::domain::layout::FLOATING_ISLANDS_ID.into();
        }
    }
    // The platform's reading, legacy keys included (`legacyTranslucency`, #1757).
    settings.translucency =
        explorer_platform::translucency::translucency_enabled(Some(&Value::Object(file.clone())));
    // Legacy Windows Backdrop Opacity migration (`settings-migration.ts` v3):
    // when settingsVersion < 3 and windowsBackdrop is mica/acrylic with a
    // numeric windowsBackdropOpacity, map it to the slider value that keeps
    // the same dark-island alpha.
    if stored_version < 3 {
        let win_backdrop = file.get("windowsBackdrop").and_then(Value::as_str);
        if matches!(win_backdrop, Some("mica" | "acrylic")) {
            if let Some(op) = file
                .get("windowsBackdropOpacity")
                .and_then(Value::as_f64)
                .filter(|v| v.is_finite())
            {
                let alpha = op.clamp(0.0, 100.0) / 100.0;
                settings.translucency_opacity =
                    crate::domain::vibrancy_opacity::opacity_for_island_alpha(alpha);
            }
        }
    }
    settings.sanitize();
    settings
}

/// `current` after the WebView's Reset All: every `DEFAULT_SETTINGS` key
/// at its default, the settings outside it (sidebar and Miller widths, …)
/// as they were.
pub fn reset_settings(current: &Settings) -> Settings {
    let mut map = object_of(current);
    map.extend(crate::domain::settings::webview_defaults());
    settings_from(&map)
}

/// Writes into `target` the parts of `current` that differ from `baseline`,
/// recursing into objects so a nested change leaves its siblings alone. A
/// key `baseline` had and `current` no longer has (an entry removed from a
/// map-valued setting, the WebView's `delete`) is removed from `target`;
/// keys this shell never read are not in `baseline`, so they stay.
fn merge_changes(
    target: &mut Map<String, Value>,
    baseline: &Map<String, Value>,
    current: &Map<String, Value>,
) {
    for key in baseline.keys() {
        if !current.contains_key(key) {
            target.remove(key);
        }
    }
    for (key, now) in current {
        let before = baseline.get(key);
        if before == Some(now) {
            continue;
        }
        match (now, before, target.get_mut(key)) {
            (Value::Object(now), Some(Value::Object(before)), Some(Value::Object(there))) => {
                merge_changes(there, before, now)
            }
            _ => {
                target.insert(key.clone(), now.clone());
            }
        }
    }
}

/// The top-level keys whose value moved from `baseline` to `current`, as
/// the platform's per-key changes against `file` (the object as read just
/// before the merge): an object-valued key is sent as `file`'s value with the
/// entries this shell changed merged in ([`merge_changes`]), so its entries
/// this shell does not model, or never read, survive.
fn key_changes(
    file: &Map<String, Value>,
    baseline: &Map<String, Value>,
    current: &Map<String, Value>,
) -> ConfigChanges {
    let mut merged = file.clone();
    merge_changes(&mut merged, baseline, current);
    let mut changes = ConfigChanges::default();
    let moved = baseline
        .keys()
        .chain(current.keys())
        .filter(|key| baseline.get(*key) != current.get(*key));
    for key in moved {
        match merged.get(key) {
            Some(value) => {
                changes.set.insert(key.clone(), value.clone());
            }
            None if !changes.remove.contains(key) => changes.remove.push(key.clone()),
            None => {}
        }
    }
    changes
}

/// Stamps a write for the WebView's settings migrations: a file stamped
/// below [`CURRENT_SETTINGS_VERSION`] (or new) gets the values those
/// migrations would settle on, which this shell already reads them as
/// (`settings_from`), and the current stamp, so the WebView never migrates
/// it again and never resets a choice made here. A newer stamp is kept. As
/// the WebView's migration write-back (`migrationConfigChanges`): a key the
/// file holds is set, one it lacks (a default filled while parsing) is a
/// fill, which another writer's value of it wins over.
fn stamp(changes: &mut ConfigChanges, file: &Map<String, Value>, current: &Settings) {
    use crate::domain::settings::{stored_version, CURRENT_SETTINGS_VERSION};
    let from = stored_version(file);
    if from >= CURRENT_SETTINGS_VERSION {
        return;
    }
    let now = object_of(current);
    let mut adopt = |key: &str, value: Value| {
        if changes.set.contains_key(key) {
            return;
        }
        let slot = if file.contains_key(key) {
            &mut changes.set
        } else {
            &mut changes.fill
        };
        slot.insert(key.to_string(), value);
    };
    let mut adopt_current = |key: &str| {
        if let Some(v) = now.get(key) {
            adopt(key, v.clone());
        }
    };
    if from < 1 {
        adopt_current("tabTitleGitRoot");
    }
    if from < 2 {
        adopt_current("layoutTheme");
    }
    if from < 3 {
        adopt_current("translucency");
        adopt_current("translucencyOpacity");
    }
    adopt("settingsVersion", Value::from(CURRENT_SETTINGS_VERSION));
}

/// What to do with the settings an older build kept in `gpui-state.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Legacy {
    /// `settings.json` is authoritative (or there was nothing to move).
    Obsolete,
    /// They seeded a missing `settings.json`; drop them once that is saved.
    Pending,
    /// `settings.json` exists but cannot be used: keep them until it can.
    Keep,
}

/// The settings file and what this shell last agreed with it on.
#[derive(Debug, Clone)]
pub struct SettingsFile {
    path: PathBuf,
    /// The settings as last loaded from or saved to the file; a save writes
    /// only what differs from it.
    baseline: Settings,
    /// The file's object as this shell last read or wrote it, every key
    /// included: with this shell's changes applied it is the merge's `seed`,
    /// which recreates a missing or blank file whole.
    known: Map<String, Value>,
    /// The legacy settings ([`Legacy::Pending`]) have not reached the file:
    /// saves send them fill-only, so a file another writer created keeps
    /// its keys, until one lands.
    promoting: bool,
    /// A Reset All the file refused: saves send every `DEFAULT_SETTINGS`
    /// key, as the reset would have, until one lands.
    reset_pending: bool,
}

impl SettingsFile {
    /// Loads `path`. When the file is missing, `legacy` (the `settings`
    /// object of this shell's old `gpui-state.json`) seeds it: the result
    /// carries those values and [`Self::promote`] writes them. Returns
    /// the settings and what to do with `legacy`.
    pub fn load(path: PathBuf, legacy: Option<&Value>) -> (Self, Settings, Legacy) {
        match read_object(&path) {
            Ok(map) => {
                let settings = settings_from(&map);
                let file = Self {
                    path,
                    baseline: settings.clone(),
                    known: map,
                    promoting: false,
                    reset_pending: false,
                };
                (file, settings, Legacy::Obsolete)
            }
            Err(e) => {
                let seeded = match (&e, legacy) {
                    // This shell's own old state never went through the
                    // WebView's whole-object saves that v1 repairs: its
                    // `tabTitleGitRoot` is a real choice.
                    (ReadError::Missing, Some(Value::Object(old))) => {
                        let mut old = old.clone();
                        old.entry("settingsVersion").or_insert(Value::from(1));
                        Some(settings_from(&old))
                    }
                    _ => None,
                };
                if !matches!(e, ReadError::Missing) {
                    eprintln!("explorer-gpui: {}: {e}; using defaults", path.display());
                }
                let fate = match (&e, &seeded) {
                    (ReadError::Missing, Some(s)) if *s != Settings::default() => Legacy::Pending,
                    (ReadError::Missing, _) => Legacy::Obsolete,
                    _ => Legacy::Keep,
                };
                let file = Self {
                    path,
                    baseline: Settings::default(),
                    known: Map::new(),
                    promoting: fate == Legacy::Pending,
                    reset_pending: false,
                };
                (file, seeded.unwrap_or_default(), fate)
            }
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn describe(&self, e: MergeError) -> String {
        format!("{}: {e}", self.path.display())
    }

    /// Applies `changes` through the platform's merge (its lock, re-read,
    /// compare-and-retry and refusals) and records the file it wrote.
    fn merge(&mut self, mut changes: ConfigChanges) -> Result<(), String> {
        let mut seed = self.known.clone();
        changes.apply_to(&mut seed);
        changes.seed = Some(seed);
        let text = crate::model::shared_config::merge_at(&self.path, &changes)
            .map_err(|e| self.describe(e))?;
        self.known = crate::model::shared_config::object_of_text(&text);
        Ok(())
    }

    /// The file as the next merge starts from: what it holds, or for a
    /// missing or blank file what this shell knew it to hold (the seed the
    /// merge recreates it from).
    fn merge_base(&self) -> Result<Map<String, Value>, String> {
        match read_file(&self.path) {
            Ok(Some(map)) => Ok(map),
            Ok(None) | Err(ReadError::Missing) => Ok(self.known.clone()),
            Err(e) => Err(self.describe(e.refusal())),
        }
    }

    /// Persists the keys of `current` that changed since the last load or
    /// save, merged into the file as it is now. On error nothing is written
    /// and the baseline is kept, so the change is retried by the next save.
    pub fn save(&mut self, current: &Settings) -> Result<(), String> {
        if !self.pending(current) {
            return Ok(());
        }
        let file = self.merge_base()?;
        let now = object_of(current);
        let mut changes = key_changes(&file, &object_of(&self.baseline), &now);
        if self.reset_pending {
            for (key, default) in crate::domain::settings::webview_defaults() {
                let value = now.get(&key).cloned().unwrap_or(default);
                changes.set.entry(key).or_insert(value);
            }
        }
        stamp(&mut changes, &file, current);
        if self.promoting {
            changes.fill.extend(std::mem::take(&mut changes.set));
            changes.remove.clear();
        }
        self.merge(changes)?;
        self.baseline = current.clone();
        self.promoting = false;
        self.reset_pending = false;
        Ok(())
    }

    /// Moves the settings an older build kept in `gpui-state.json`
    /// ([`Legacy::Pending`]) into the missing `settings.json`, as the WebView
    /// promotes its localStorage cache: fill-only, so a file another writer
    /// created since [`Self::load`] keeps its keys. Returns the settings the
    /// file holds afterwards, which the shell adopts.
    /// A failed move stays pending, fill-only, for the next save.
    pub fn promote(&mut self, legacy: &Settings) -> Result<Settings, String> {
        self.save(legacy)?;
        let settings = settings_from(&self.known);
        self.baseline = settings.clone();
        Ok(settings)
    }

    /// Reset All Settings as the WebView's `reset()` leaves the file: every
    /// `DEFAULT_SETTINGS` key written with its default, modelled here or
    /// not, and every other key kept. Returns the settings it reads as.
    pub fn reset(&mut self) -> Result<Settings, String> {
        // Every key, not only those that differ here: another writer may have
        // changed one this shell has not adopted yet. A refused reset stays
        // pending, every key of it, for the next save.
        self.reset_pending = true;
        self.merge(ConfigChanges {
            set: crate::domain::settings::webview_defaults(),
            ..ConfigChanges::default()
        })?;
        self.reset_pending = false;
        let settings = settings_from(&self.known);
        self.baseline = settings.clone();
        Ok(settings)
    }

    /// Re-reads the file after it changed on disk. Returns the settings to
    /// adopt when they differ from `current` (our own writes read back equal
    /// and return `None`); an unreadable file changes nothing. Changes that
    /// never reached the file (a failed save) are kept over the file's
    /// values, key by key, and stay pending (see [`Self::pending`]). A blank
    /// file (an editor saving in place truncates before it writes) is not
    /// adopted either, as the WebView's reload skips it: the next save
    /// recreates it whole from what this shell knew.
    pub fn reload(&mut self, current: &Settings) -> Option<Settings> {
        self.reload_read(current).flatten()
    }

    /// [`Self::reload`], `None` when the file was not usable (missing,
    /// blank, unreadable or not an object): the WebView flushes pending
    /// changes only after a usable read.
    fn reload_read(&mut self, current: &Settings) -> Option<Option<Settings>> {
        let mut map = read_file(&self.path).ok()??;
        let on_disk = settings_from(&map);
        self.known = map.clone();
        if self.promoting {
            // A file another writer created: its keys win, the legacy
            // settings only fill its gaps (and stay pending for those).
            let changes = key_changes(&map, &object_of(&self.baseline), &object_of(current));
            for (key, value) in changes.set {
                map.entry(key).or_insert(value);
            }
        } else {
            merge_changes(&mut map, &object_of(&self.baseline), &object_of(current));
        }
        let merged = settings_from(&map);
        self.baseline = on_disk;
        Some((merged != *current).then_some(merged))
    }

    /// Whether `current` holds changes the file does not have yet.
    pub fn pending(&self, current: &Settings) -> bool {
        *current != self.baseline || self.promoting || self.reset_pending
    }
}

/// A [`SettingsFile`] shared by the UI thread and background writes (the
/// WebView's `writeConfigQueued`): one operation at a time, and the newest
/// settings win. Every change of the live settings takes a generation; a
/// save of an older generation than one already written or reloaded is
/// dropped, since that newer state carries its changes.
#[derive(Debug, Clone)]
pub struct SharedSettingsFile {
    path: PathBuf,
    inner: std::sync::Arc<std::sync::Mutex<Guarded>>,
}

#[derive(Debug)]
struct Guarded {
    file: SettingsFile,
    /// The newest generation the file holds (saved, or reloaded over).
    current: u64,
}

impl SharedSettingsFile {
    pub fn new(file: SettingsFile) -> Self {
        Self {
            path: file.path().to_path_buf(),
            inner: std::sync::Arc::new(std::sync::Mutex::new(Guarded { file, current: 0 })),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Guarded> {
        // A panic mid-save leaves the file itself consistent (atomic rename).
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// [`SettingsFile::save`] of `current`, generation `generation`; nothing
    /// when the file already holds a newer one. Safe on any thread.
    pub fn save(&self, current: &Settings, generation: u64) -> Result<(), String> {
        let mut guard = self.lock();
        if generation < guard.current {
            return Ok(());
        }
        guard.file.save(current)?;
        guard.current = generation;
        Ok(())
    }

    /// [`SettingsFile::reset`]; the reset settings are generation `generation`.
    pub fn reset(&self, generation: u64) -> Result<Settings, String> {
        let mut guard = self.lock();
        let reset = guard.file.reset()?;
        guard.current = guard.current.max(generation);
        Ok(reset)
    }

    /// [`SettingsFile::reload`] against `current`, generation `generation`.
    /// Settings it returns to adopt are generation `generation + 1` (the
    /// caller counts the adoption as a change): the file holds them from
    /// here, under the same lock, so a write of `generation` already waiting
    /// cannot merge the older settings over the adopted edit.
    pub fn reload(&self, current: &Settings, generation: u64) -> Reloaded {
        let mut guard = self.lock();
        let read = guard.file.reload_read(current);
        let adopt = read.clone().flatten();
        let held = if adopt.is_some() {
            generation + 1
        } else {
            generation
        };
        guard.current = guard.current.max(held);
        Reloaded {
            adopt,
            usable: read.is_some(),
        }
    }

    /// [`SettingsFile::pending`]: whether `current` holds changes the file
    /// does not have yet (a failed save's, waiting for its retry).
    pub fn pending(&self, current: &Settings) -> bool {
        self.lock().file.pending(current)
    }
}

/// What [`SharedSettingsFile::reload`] found.
#[derive(Debug, Clone, PartialEq)]
pub struct Reloaded {
    /// Settings to adopt, when the file's differ from the live ones.
    pub adopt: Option<Settings>,
    /// Whether the file was usable: a JSON object, not blank or missing.
    /// The WebView flushes pending changes only after such a read.
    pub usable: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Review B: a fraction is kept as the WebView's numbers are (f64), so
    /// stepping 125.3 by 10 writes 135.3, not single-precision noise.
    #[test]
    fn fractional_settings_write_without_float_noise() {
        let mut s = settings_from(
            json!({"zoomLevel": 125.3, "backgroundOpacity": 33.3, "backgroundBlur": 0.1})
                .as_object()
                .unwrap(),
        );
        s.zoom_by(10.);
        let written = object_of(&s);
        let text = |k: &str| serde_json::to_string(&written[k]).unwrap();
        assert_eq!(
            (
                text("zoomLevel"),
                text("backgroundOpacity"),
                text("backgroundBlur")
            ),
            ("135.3".to_string(), "33.3".to_string(), "0.1".to_string())
        );
    }

    /// A background save started before the other shell's edit was reloaded
    /// never writes its older settings over that edit.
    #[test]
    fn a_stale_shared_save_never_lands_over_a_reload() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        let (file, loaded, _) = SettingsFile::load(path.clone(), None);
        let shared = SharedSettingsFile::new(file);
        let stale = Settings {
            show_hidden: true,
            ..loaded.clone()
        };
        shared.save(&stale, 1).unwrap();
        // The other shell turns it off again. The live settings are still
        // generation 1 when the reload runs (what `AppState::reload_settings`
        // passes); adopting the edit makes them generation 2.
        let mut map = read_object(&path).unwrap();
        map.insert("showHidden".into(), json!(false));
        std::fs::write(&path, serde_json::to_vec(&Value::Object(map)).unwrap()).unwrap();
        let adopted = shared.reload(&stale, 1).adopt.expect("the edit is adopted");
        assert!(!adopted.show_hidden);
        // A step of generation 1, already waiting on the file, arrives late:
        // it must not merge the older settings over the adopted edit.
        let late = Settings {
            zoom_level: 150.,
            ..stale
        };
        shared.save(&late, 1).unwrap();
        let on_disk = read_object(&path).unwrap();
        assert_eq!(
            (
                on_disk["showHidden"].clone(),
                on_disk.get("zoomLevel").cloned()
            ),
            (json!(false), None)
        );
        // The newest settings still go out.
        shared
            .save(
                &Settings {
                    zoom_level: 150.,
                    ..adopted
                },
                3,
            )
            .unwrap();
        assert_eq!(read_object(&path).unwrap()["zoomLevel"], json!(150));
    }

    /// `NUMERIC_SETTINGS` accepts any finite zoom in 50..=200 and any
    /// opacity or blur in range, fractions included (`isValidNumericSetting`);
    /// the WebView applies and shows them unrounded.
    #[test]
    fn webview_valid_zoom_opacity_and_blur_load_as_written() {
        for (zoom, opacity, blur) in [(125.0, 35.0, 3.0), (125.5, 33.5, 2.5), (50.25, 0.0, 19.75)] {
            let s = settings_from(
                json!({"zoomLevel": zoom, "backgroundOpacity": opacity, "backgroundBlur": blur})
                    .as_object()
                    .unwrap(),
            );
            assert_eq!(
                (s.zoom_level, s.background_opacity, s.background_blur),
                (zoom, opacity, blur)
            );
            assert_eq!(object_of(&s)["zoomLevel"].as_f64(), Some(zoom));
        }
        // Whole numbers are written as integers, as the WebView writes them.
        assert_eq!(object_of(&Settings::default())["zoomLevel"], json!(100));
    }

    /// `translucency` reads as the platform reads it, legacy keys included
    /// (`legacyTranslucency`); anything else is off.
    #[test]
    fn translucency_follows_the_platform_reading() {
        let read = |json: &str| {
            let map: serde_json::Map<String, serde_json::Value> =
                serde_json::from_str(json).unwrap();
            super::settings_from(&map).translucency
        };
        assert!(read(r#"{"translucency": true}"#));
        assert!(!read(r#"{"translucency": "yes"}"#));
        assert!(read(r#"{"windowsBackdrop": "mica"}"#), "legacy Windows key");
        assert!(read(r#"{"macOsVibrancy": true}"#), "legacy macOS key");
        assert!(
            !read(r#"{"translucency": false, "macOsVibrancy": true}"#),
            "the setting wins"
        );
        assert!(!read("{}"));
    }

    fn write(path: &Path, value: Value) {
        std::fs::write(path, serde_json::to_vec(&value).unwrap()).unwrap();
    }

    fn read(path: &Path) -> Value {
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
    }

    #[test]
    fn webview_files_load_key_by_key_and_unknown_keys_survive_saves() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        write(
            &path,
            json!({
                "showHidden": true,
                "zoomLevel": "huge",
                "theme": "nord",
                "settingsVersion": 3,
                "terminalApp": "kitty",
                "navBarButtons": {"back": false, "forward": true, "up": true, "refresh": false, "extra": 1},
                "previewFontSize": 14
            }),
        );
        let (mut file, settings, legacy) = SettingsFile::load(path.clone(), None);
        assert_eq!(legacy, Legacy::Obsolete);
        assert!(settings.show_hidden, "valid keys load");
        assert_eq!(
            settings.zoom_level, 100.,
            "a mistyped key keeps its default"
        );
        assert_eq!(settings.theme, "nord");
        assert!(!settings.nav_bar_buttons.back);
        assert_eq!(settings.preview_font_size, 14.0);

        let mut next = settings.clone();
        next.confirm_delete = false;
        next.nav_bar_buttons.refresh = true;
        file.save(&next).unwrap();
        let on_disk = read(&path);
        assert_eq!(on_disk["confirmDelete"], json!(false));
        assert_eq!(
            on_disk["terminalApp"],
            json!("kitty"),
            "foreign keys survive"
        );
        assert_eq!(on_disk["settingsVersion"], json!(3));
        assert_eq!(
            on_disk["zoomLevel"],
            json!("huge"),
            "unchanged keys are not rewritten"
        );
        assert_eq!(on_disk["navBarButtons"]["refresh"], json!(true));
        assert_eq!(on_disk["navBarButtons"]["back"], json!(false));
        assert_eq!(
            on_disk["navBarButtons"]["extra"],
            json!(1),
            "nested siblings survive"
        );
        assert!(
            on_disk.get("showSidebar").is_none(),
            "defaults are not written out"
        );
    }

    /// TM review H1: a map entry this shell read and then removed (a reset
    /// line-editing binding, `setTerminalShortcut(id, null)`) leaves the
    /// file, and the watcher's reload does not bring it back; entries it
    /// never read (another shell's, or values it could not take) stay.
    #[test]
    fn a_removed_map_entry_leaves_the_file_and_foreign_entries_stay() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        write(
            &path,
            json!({
                "terminalShortcuts": {"deleteWordBackward": "Ctrl+Y", "endOfLine": "Ctrl+E", "odd": 5},
                "pluginsEnabled": {"demo": true, "ai-rename": false},
                "foreignMap": {"x": 1}
            }),
        );
        let (mut file, settings, _) = SettingsFile::load(path.clone(), None);
        assert_eq!(
            settings.terminal_shortcuts.len(),
            2,
            "`odd` is not a binding"
        );
        let mut next = settings.with_terminal_shortcut("deleteWordBackward", None);
        next.plugins_enabled.remove("demo");
        file.save(&next).unwrap();
        let on_disk = read(&path);
        assert_eq!(
            on_disk["terminalShortcuts"],
            json!({"endOfLine": "Ctrl+E", "odd": 5}),
            "the reset entry is gone, the unread one stays"
        );
        assert_eq!(on_disk["pluginsEnabled"], json!({"ai-rename": false}));
        assert_eq!(on_disk["foreignMap"], json!({"x": 1}));
        assert_eq!(file.reload(&next), None, "the watcher does not restore it");

        // The other shell adds a binding meanwhile; removing ours keeps it.
        let mut disk = read(&path);
        disk["terminalShortcuts"]["wordLeft"] = json!("Alt+B");
        write(&path, disk);
        let adopted = file.reload(&next).expect("the new binding is adopted");
        let last = adopted.with_terminal_shortcut("endOfLine", None);
        file.save(&last).unwrap();
        assert_eq!(
            read(&path)["terminalShortcuts"],
            json!({"wordLeft": "Alt+B", "odd": 5})
        );
    }

    #[test]
    fn a_save_keeps_changes_the_other_shell_made_meanwhile() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        write(&path, json!({"showHidden": false, "theme": "light"}));
        let (mut file, settings, _) = SettingsFile::load(path.clone(), None);
        // The WebView changes the theme while this shell runs.
        write(&path, json!({"showHidden": false, "theme": "gruvbox"}));
        let mut next = settings.clone();
        next.show_hidden = true;
        file.save(&next).unwrap();
        let on_disk = read(&path);
        assert_eq!(
            on_disk["theme"],
            json!("gruvbox"),
            "the untouched key keeps the other write"
        );
        assert_eq!(on_disk["showHidden"], json!(true));
        // The watcher then reloads: the other shell's theme is adopted.
        let adopted = file.reload(&next).expect("external change adopted");
        assert_eq!(adopted.theme, "gruvbox");
        assert!(adopted.show_hidden);
        assert_eq!(
            file.reload(&adopted),
            None,
            "reading our own state back is not a change"
        );
    }

    #[test]
    fn unreadable_files_are_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        for bad in [&b"{not json"[..], b"[1,2]", b"\"text\""] {
            std::fs::write(&path, bad).unwrap();
            let (mut file, settings, legacy) = SettingsFile::load(path.clone(), None);
            assert_eq!(settings, Settings::default());
            assert_eq!(legacy, Legacy::Keep, "old settings are not dropped");
            let mut next = settings.clone();
            next.show_hidden = true;
            assert!(file.save(&next).is_err());
            assert_eq!(
                std::fs::read(&path).unwrap(),
                bad,
                "left as the user wrote it"
            );
            assert_eq!(file.reload(&next), None);
            // Repaired by hand: the reload adopts the file but keeps the
            // change it never received, which then goes out.
            write(&path, json!({"theme": "dark", "terminalApp": "foot"}));
            let merged = file.reload(&next).expect("the file's theme is adopted");
            assert!(merged.show_hidden, "the pending change survives the reload");
            assert_eq!(merged.theme, "dark");
            assert!(file.pending(&merged));
            file.save(&merged).unwrap();
            assert!(!file.pending(&merged));
            let on_disk = read(&path);
            assert_eq!(on_disk["showHidden"], json!(true));
            assert_eq!(on_disk["theme"], json!("dark"));
            assert_eq!(on_disk["terminalApp"], json!("foot"));
        }
        let huge = vec![b' '; (MAX_BYTES + 1) as usize];
        std::fs::write(&path, &huge).unwrap();
        let (mut file, _, _) = SettingsFile::load(path.clone(), None);
        let next = Settings {
            show_hidden: true,
            ..Settings::default()
        };
        assert!(file.save(&next).is_err());
        assert_eq!(std::fs::metadata(&path).unwrap().len(), MAX_BYTES + 1);
    }

    /// The legacy move is fill-only, as the WebView promotes its cache: a
    /// `settings.json` another writer created after this shell found none
    /// keeps its keys, and the shell adopts them.
    #[test]
    fn a_legacy_move_never_overwrites_a_file_created_meanwhile() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        let legacy = json!({"showHidden": true, "theme": "dark"});
        let (mut file, settings, fate) = SettingsFile::load(path.clone(), Some(&legacy));
        assert_eq!(fate, Legacy::Pending);
        // The WebView creates the file before the move lands.
        webview_merge(&path, json!({"theme": "nord", "settingsVersion": 3}));
        let adopted = file.promote(&settings).unwrap();
        let on_disk = read(&path);
        assert_eq!(on_disk["theme"], json!("nord"), "its key wins");
        assert_eq!(on_disk["showHidden"], json!(true), "a gap is filled");
        assert_eq!(
            (adopted.theme.as_str(), adopted.show_hidden),
            ("nord", true)
        );
        assert!(!file.pending(&adopted));
    }

    /// The WebView's merge (`merge_config_file` → `config_merge`), setting
    /// `set`'s keys with its whole document as the seed.
    fn webview_merge(path: &Path, set: Value) {
        let Value::Object(set) = set else {
            unreachable!()
        };
        config_merge::merge_write_at(
            path,
            &ConfigChanges {
                seed: Some(set.clone()),
                set,
                ..ConfigChanges::default()
            },
        )
        .unwrap();
    }

    /// #2093: the shell's saves and the WebView's merges, interleaved, keep
    /// every key each one changed, nested entries included, and a key the
    /// WebView removed stays removed.
    #[test]
    fn shell_saves_and_webview_merges_interleaved_keep_both_keys() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        write(
            &path,
            json!({"settingsVersion": 3, "navBarButtons": {"back": true, "extra": 1}, "old": 1}),
        );
        let (mut file, mut live, _) = SettingsFile::load(path.clone(), None);
        webview_merge(&path, json!({"theme": "gruvbox", "webviewOnly": {"a": 1}}));
        live.show_hidden = true;
        file.save(&live).unwrap();
        config_merge::merge_write_at(
            &path,
            &ConfigChanges {
                remove: vec!["old".into()],
                set: json!({"navBarButtons": {"back": true, "extra": 2}})
                    .as_object()
                    .unwrap()
                    .clone(),
                ..ConfigChanges::default()
            },
        )
        .unwrap();
        live.nav_bar_buttons.refresh = !live.nav_bar_buttons.refresh;
        live.zoom_level = 150.;
        file.save(&live).unwrap();
        let on_disk = read(&path);
        assert_eq!(
            (
                &on_disk["theme"],
                &on_disk["webviewOnly"],
                &on_disk["showHidden"],
                &on_disk["zoomLevel"],
                on_disk.get("old"),
            ),
            (
                &json!("gruvbox"),
                &json!({"a": 1}),
                &json!(true),
                &json!(150),
                None
            )
        );
        assert_eq!(
            on_disk["navBarButtons"]["extra"],
            json!(2),
            "its entry kept"
        );
        assert_eq!(
            on_disk["navBarButtons"]["refresh"],
            json!(live.nav_bar_buttons.refresh)
        );
    }

    /// #2093: the shell's save takes the `.config-merge.lock` the WebView's
    /// merges take. While the WebView holds it (between its read and its
    /// rename) the save waits instead of writing, so the WebView's rename,
    /// computed from its read, cannot drop the shell's key; once the lock is
    /// released the save re-reads and both writers' keys land.
    #[test]
    fn a_shell_save_waits_for_a_webview_merge_holding_the_lock_and_both_land() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        write(&path, json!({"settingsVersion": 3}));
        let (mut file, live, _) = SettingsFile::load(path.clone(), None);
        // The WebView's merge, mid-flight: it holds the lock and has read
        // the file.
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.path().join(config_merge::LOCK_FILE_NAME))
            .unwrap();
        lock.lock().unwrap();
        let webview_read = read(&path);
        let save = std::thread::spawn(move || {
            file.save(&Settings {
                show_hidden: true,
                ..live
            })
        });
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert_eq!(
            read(&path),
            webview_read,
            "the shell did not write while the WebView held the lock"
        );
        // The WebView commits what it computed from its read, then unlocks.
        let mut webview_wrote = webview_read;
        webview_wrote["theme"] = json!("nord");
        write(&path, webview_wrote);
        lock.unlock().unwrap();
        save.join().unwrap().unwrap();
        let on_disk = read(&path);
        assert_eq!(
            (&on_disk["theme"], &on_disk["showHidden"]),
            (&json!("nord"), &json!(true))
        );
    }

    /// #2093 (#2122 review): a `settings.json` deleted or emptied while the
    /// shell runs comes back whole on the next change, every key the shell
    /// last read included, never as the one key that changed. A reload of
    /// the blank file adopts nothing (an editor truncates before it writes).
    #[test]
    fn a_deleted_or_blanked_file_is_recreated_whole_on_the_next_change() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        let original = json!({
            "settingsVersion": 3, "theme": "nord", "terminalApp": "kitty",
            "navBarButtons": {"back": false, "extra": 1}
        });
        for gone in ["deleted", "blank"] {
            write(&path, original.clone());
            let (mut file, mut live, _) = SettingsFile::load(path.clone(), None);
            if gone == "deleted" {
                std::fs::remove_file(&path).unwrap();
            } else {
                std::fs::write(&path, b"").unwrap();
                assert_eq!(file.reload(&live), None, "nothing to adopt");
            }
            live.show_hidden = true;
            live.nav_bar_buttons.refresh = !live.nav_bar_buttons.refresh;
            file.save(&live).unwrap();
            let mut want = original.clone();
            want["showHidden"] = json!(true);
            want["navBarButtons"]["refresh"] = json!(live.nav_bar_buttons.refresh);
            assert_eq!(read(&path), want, "{gone}");
        }
    }

    /// The platform refuses a corrupt file and the change stays pending; once
    /// the file is fixed the next save (the retry, with no reload between)
    /// writes it.
    #[test]
    fn a_corrupt_file_is_refused_and_the_change_lands_once_it_is_fixed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        write(&path, json!({"settingsVersion": 3, "theme": "nord"}));
        let (mut file, mut live, _) = SettingsFile::load(path.clone(), None);
        std::fs::write(&path, b"{broken").unwrap();
        live.show_hidden = true;
        let refused = file.save(&live).unwrap_err();
        assert!(refused.contains("not a JSON object"), "{refused}");
        assert_eq!(std::fs::read(&path).unwrap(), b"{broken");
        assert!(file.pending(&live));
        write(&path, json!({"settingsVersion": 3, "theme": "dark"}));
        file.save(&live).unwrap();
        assert!(!file.pending(&live));
        let on_disk = read(&path);
        assert_eq!(
            (&on_disk["showHidden"], &on_disk["theme"]),
            (&json!(true), &json!("dark"))
        );
    }

    /// Review F3: a legacy move the file refused stays pending and
    /// fill-only: when another writer then creates the file, its keys win
    /// over the legacy values, in memory and on disk, and the gaps land.
    #[test]
    fn a_failed_legacy_move_stays_fill_only_until_it_lands() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        let legacy = json!({"showHidden": true, "theme": "dark"});
        let (mut file, live, fate) = SettingsFile::load(path.clone(), Some(&legacy));
        assert_eq!(fate, Legacy::Pending);
        // The merge cannot take its lock: the move fails.
        let lock = dir.path().join(config_merge::LOCK_FILE_NAME);
        std::fs::create_dir(&lock).unwrap();
        assert!(file.promote(&live).is_err());
        assert!(file.pending(&live));
        std::fs::remove_dir(&lock).unwrap();
        webview_merge(&path, json!({"theme": "nord", "settingsVersion": 3}));
        let adopted = file.reload(&live).expect("the new file is adopted");
        assert_eq!(
            (adopted.theme.as_str(), adopted.show_hidden),
            ("nord", true)
        );
        file.save(&adopted).unwrap();
        let on_disk = read(&path);
        assert_eq!(
            (&on_disk["theme"], &on_disk["showHidden"]),
            (&json!("nord"), &json!(true))
        );
        assert!(!file.pending(&adopted));
    }

    /// Review F4: a Reset All the file refused stays a full reset: once the
    /// file is usable, the retry writes every default key, a value another
    /// writer set meanwhile included, not just the keys that differ here.
    #[test]
    fn a_refused_reset_is_retried_as_a_full_reset() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        write(&path, json!({"settingsVersion": 3, "showHidden": true}));
        let (mut file, live, _) = SettingsFile::load(path.clone(), None);
        std::fs::write(&path, b"{broken").unwrap();
        assert!(file.reset().is_err());
        let reset = reset_settings(&live);
        assert!(file.pending(&reset));
        write(
            &path,
            json!({"settingsVersion": 3, "showHidden": true, "zoomLevel": 150, "mine": 1}),
        );
        file.save(&reset).unwrap();
        let on_disk = read(&path);
        assert_eq!(
            (
                &on_disk["showHidden"],
                &on_disk["zoomLevel"],
                &on_disk["mine"]
            ),
            (&json!(false), &json!(100), &json!(1))
        );
        assert!(!file.pending(&reset));
    }

    /// Review F2: a file with a UTF-8 BOM (PowerShell 5, older Notepad) that
    /// a merge leaves as it is comes back with its BOM; it still reads as
    /// its keys, so a reset keeps the keys outside the defaults.
    #[test]
    fn a_bom_file_left_unchanged_by_a_merge_keeps_its_keys() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        let mut object = crate::domain::settings::webview_defaults();
        object.insert("sidebarWidth".into(), json!(300));
        let text = format!("\u{feff}{}", Value::Object(object));
        std::fs::write(&path, text.as_bytes()).unwrap();
        let (mut file, live, _) = SettingsFile::load(path.clone(), None);
        assert_eq!(live.sidebar_width, 300.0);
        let reset = file.reset().unwrap();
        assert_eq!(reset.sidebar_width, 300.0, "the shell keeps it");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text, "unchanged");
    }

    #[test]
    fn an_empty_file_is_an_empty_object() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        std::fs::write(&path, b"  \n").unwrap();
        let (mut file, settings, legacy) = SettingsFile::load(path.clone(), None);
        assert_eq!(
            (settings.clone(), legacy),
            (Settings::default(), Legacy::Obsolete)
        );
        let next = Settings {
            show_hidden: true,
            ..settings
        };
        file.save(&next).unwrap();
        // With the values the WebView's migrations would settle on and the
        // stamp, so it never migrates the file.
        assert_eq!(
            read(&path),
            json!({
                "showHidden": true, "tabTitleGitRoot": true, "layoutTheme": "default",
                "translucency": false, "translucencyOpacity": 55, "settingsVersion": 3
            })
        );
    }

    #[cfg(unix)]
    #[test]
    fn saves_leave_the_file_owner_only_and_no_temp_behind() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        write(&path, json!({"pluginApiKey": "secret"}));
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        let (mut file, settings, _) = SettingsFile::load(path.clone(), None);
        let next = Settings {
            show_hidden: true,
            ..settings
        };
        file.save(&next).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "the file can hold API keys");
        assert_eq!(read(&path)["pluginApiKey"], json!("secret"));
        let mut names: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        names.sort();
        // The merge lock the WebView's merges share stays; no temp file does.
        assert_eq!(
            names,
            [
                std::ffi::OsString::from(config_merge::LOCK_FILE_NAME),
                std::ffi::OsString::from(FILE_NAME)
            ]
        );
    }

    #[test]
    fn a_missing_file_is_seeded_from_legacy_state_and_created_on_save() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join(FILE_NAME);
        let legacy = json!({"showHidden": true, "theme": "dark", "zoomLevel": 9999});
        let (mut file, settings, fate) = SettingsFile::load(path.clone(), Some(&legacy));
        assert_eq!(fate, Legacy::Pending);
        assert!(settings.show_hidden);
        assert_eq!(
            settings.zoom_level, 100.,
            "an out-of-range legacy number keeps its default"
        );
        assert_eq!(file.promote(&settings).unwrap(), settings);
        let on_disk = read(&path);
        assert_eq!(on_disk["theme"], json!("dark"));
        assert_eq!(on_disk.get("zoomLevel"), None, "the default is not written");
        assert!(!file.pending(&settings));
        // With no legacy state there is nothing to seed.
        let other = dir.path().join("other.json");
        let (_, s, fate) = SettingsFile::load(other.clone(), None);
        assert_eq!(s, Settings::default());
        assert!(fate == Legacy::Obsolete && !other.exists());
    }

    #[test]
    fn preview_settings_persist_and_malformed_values_are_repaired() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        let (mut file, mut s, _) = SettingsFile::load(path.clone(), None);
        assert!(!s.show_preview_pane && s.show_preview_info);
        s.show_preview_pane = true;
        s.preview_pane_position = "bottom".into();
        s.preview_pane_height = 333.0;
        file.save(&s).unwrap();
        assert_eq!(SettingsFile::load(path.clone(), None).1, s);
        write(
            &path,
            json!({"previewPanePosition":"sideways","previewPaneWidth":5000,"previewPaneHeight":0,"previewFontSize":-3}),
        );
        let repaired = SettingsFile::load(path, None).1;
        assert_eq!(
            repaired.dock_mode(),
            crate::domain::preview::DockMode::Right
        );
        assert_eq!(repaired.preview_pane_position, "right");
        assert_eq!(
            repaired.preview_pane_width, 0.0,
            "out of range: the default width (strict, as normalizeSettings)"
        );
        assert_eq!(repaired.preview_pane_height, 0.0, "zero keeps the default");
        assert_eq!(repaired.preview_font_size, 12.0);
    }

    /// `numeric-settings.spec.ts`: persisted numbers are validated
    /// strictly (`normalizeSettings` + `isValidNumericSetting`). One that
    /// is fractional where a count is meant, out of range or not finite
    /// keeps its default instead of being clamped; valid legacy values
    /// stay readable.
    #[test]
    fn malformed_persisted_numbers_keep_their_defaults() {
        let from = |v: Value| match v {
            Value::Object(m) => settings_from(&m),
            _ => unreachable!(),
        };
        let legacy = from(json!({"listViewColumns": 4, "listColumnMaxWidth": 100}));
        assert_eq!(
            (legacy.list_view_columns, legacy.list_column_max_width),
            (4, 100.0)
        );
        let bad = from(json!({
            "listViewColumns": 2.5, "previewPaneWidth": 1, "showPreviewPane": true
        }));
        assert_eq!(bad.list_view_columns, 0, "2.5 columns is Auto");
        assert_eq!(
            bad.preview_pane_width, 0.0,
            "a 1px preview is the default width"
        );
        assert!(bad.show_preview_pane, "the valid keys beside them stay");
        let out = from(json!({
            "listViewColumns": 7, "zoomLevel": 900, "recentItemsCount": 25,
            "previewPaneWidth": 5000, "millerLayers": 1.5, "terminalPanelHeight": 20
        }));
        let d = Settings::default();
        assert_eq!(
            (
                out.list_view_columns,
                out.zoom_level,
                out.recent_items_count,
                out.preview_pane_width,
                out.miller_layers,
                out.terminal_panel_height
            ),
            (
                d.list_view_columns,
                d.zoom_level,
                d.recent_items_count,
                d.preview_pane_width,
                d.miller_layers,
                d.terminal_panel_height
            )
        );
        // Zero is the preview size's "default" sentinel.
        assert_eq!(
            from(json!({"previewPaneHeight": 0})).preview_pane_height,
            0.0
        );
    }

    /// A number the shell rejects keeps its default in memory only: loading
    /// writes nothing, and a later save merges just the keys that changed
    /// (`merge_changes` against the loaded baseline), so the file keeps the
    /// rejected values byte for byte for the WebView (which may accept
    /// some, such as a fractional zoom the shell's integer field cannot hold).
    #[test]
    fn rejected_numbers_are_never_written_back_as_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        let original = json!({
            "listViewColumns": 2.5, "previewPaneWidth": 1, "zoomLevel": 125.5,
            "recentItemsCount": 25, "showHidden": false
        });
        write(&path, original.clone());
        let before = std::fs::read(&path).unwrap();
        let (mut file, loaded, _) = SettingsFile::load(path.clone(), None);
        assert_eq!(loaded.list_view_columns, 0, "the shell uses the default");
        assert_eq!(
            std::fs::read(&path).unwrap(),
            before,
            "loading writes nothing"
        );
        file.save(&loaded).unwrap();
        assert_eq!(
            std::fs::read(&path).unwrap(),
            before,
            "an unchanged save writes nothing"
        );
        file.save(&Settings {
            show_hidden: true,
            ..loaded
        })
        .unwrap();
        let after = read(&path);
        assert_eq!(after["showHidden"], json!(true));
        for key in [
            "listViewColumns",
            "previewPaneWidth",
            "zoomLevel",
            "recentItemsCount",
        ] {
            assert_eq!(after[key], original[key], "{key} kept as the file had it");
        }
    }

    /// The WebView's defaults read as this shell's: a key modelled here has
    /// the same default in both, so a reset agrees.
    #[test]
    fn the_webview_defaults_read_as_the_shell_defaults() {
        assert_eq!(
            settings_from(&crate::domain::settings::webview_defaults()),
            Settings::default()
        );
    }

    /// Reset All leaves the file as the WebView's `reset()` does
    /// (`{ ...extras, ...DEFAULT_SETTINGS }`): every default key written,
    /// unmodelled and rejected ones included; keys outside the defaults
    /// (`sidebarWidth`, `millerWidth`, unknown ones) kept.
    #[test]
    fn reset_all_writes_what_the_webview_reset_writes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        let before = json!({
            "zoomLevel": 125.5, "backgroundOpacity": 50.5, "backgroundBlur": 2.5,
            "pluginsEnabled": {"ai-rename": false}, "terminalShortcuts": {"x": "y"},
            "defaultFileView": "trace", "pluginColumnVisibility": {"c": true},
            "columnVisibility": {"date": false}, "tabTitleGitRoot": false,
            "showHidden": true, "sidebarWidth": 300, "millerWidth": 333,
            "customExtra": {"kept": 1}, "settingsVersion": 3
        });
        write(&path, before.clone());
        let (mut file, _, _) = SettingsFile::load(path.clone(), None);
        let settings = file.reset().unwrap();
        let after = read(&path);
        // The WebView's result, from its DEFAULT_SETTINGS.
        let mut expected = before.as_object().unwrap().clone();
        expected.extend(crate::domain::settings::webview_defaults());
        assert_eq!(after, Value::Object(expected));
        for (key, want) in [
            ("zoomLevel", json!(100)),
            ("backgroundOpacity", json!(100)),
            ("backgroundBlur", json!(0)),
            ("pluginsEnabled", json!({})),
            ("terminalShortcuts", json!({})),
            ("defaultFileView", json!("")),
            ("tabTitleGitRoot", json!(true)),
            ("sidebarWidth", json!(300)),
            ("millerWidth", json!(333)),
            ("customExtra", json!({"kept": 1})),
        ] {
            assert_eq!(after[key], want, "{key}");
        }
        assert_eq!(settings.sidebar_width, 300.0, "the shell keeps them too");
        assert!(!settings.show_hidden);
        let kept = reset_settings(&Settings {
            sidebar_width: 300.0,
            show_hidden: true,
            ..Settings::default()
        });
        assert_eq!((kept.sidebar_width, kept.show_hidden), (300.0, false));
    }

    /// The WebView migrates a file stamped below `CURRENT_SETTINGS_VERSION`
    /// (v1 resets `tabTitleGitRoot`), so every file this shell writes
    /// carries the stamp: a choice made on a fresh profile survives.
    #[test]
    fn written_files_carry_the_settings_version() {
        use crate::domain::settings::{stored_version, CURRENT_SETTINGS_VERSION};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        let (mut file, s, _) = SettingsFile::load(path.clone(), None);
        file.save(&Settings {
            tab_title_git_root: false,
            ..s
        })
        .unwrap();
        let on_disk = read(&path);
        assert_eq!(on_disk["tabTitleGitRoot"], json!(false));
        assert_eq!(
            stored_version(on_disk.as_object().unwrap()),
            CURRENT_SETTINGS_VERSION,
            "the WebView will not migrate it"
        );
        assert!(!SettingsFile::load(path.clone(), None).1.tab_title_git_root);

        // Seeded from this shell's old state: its choice is kept and stamped.
        let seeded = dir.path().join("seeded").join(FILE_NAME);
        let legacy = json!({"tabTitleGitRoot": false});
        let (mut file, s, _) = SettingsFile::load(seeded.clone(), Some(&legacy));
        assert!(!s.tab_title_git_root);
        file.save(&s).unwrap();
        let on_disk = read(&seeded);
        assert_eq!(on_disk["tabTitleGitRoot"], json!(false));
        assert_eq!(on_disk["settingsVersion"], json!(CURRENT_SETTINGS_VERSION));

        // An unstamped WebView file reads as migrated, and is written so.
        write(&path, json!({"tabTitleGitRoot": false}));
        let (mut file, s, _) = SettingsFile::load(path.clone(), None);
        assert!(s.tab_title_git_root, "v1 resets it, as in the WebView");
        file.save(&Settings {
            show_hidden: true,
            ..s
        })
        .unwrap();
        let on_disk = read(&path);
        assert_eq!(on_disk["tabTitleGitRoot"], json!(true));
        assert_eq!(on_disk["settingsVersion"], json!(CURRENT_SETTINGS_VERSION));
        // A newer stamp is never lowered.
        write(&path, json!({"settingsVersion": 9}));
        let (mut file, s, _) = SettingsFile::load(path.clone(), None);
        file.save(&Settings {
            show_hidden: !s.show_hidden,
            ..s
        })
        .unwrap();
        assert_eq!(read(&path)["settingsVersion"], json!(9));
    }

    #[cfg(unix)]
    #[test]
    fn writes_go_through_a_symlink_to_its_target() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("managed-settings.json");
        let link = dir.path().join(FILE_NAME);
        write(&target, json!({"terminalApp": "foot"}));
        std::os::unix::fs::symlink("managed-settings.json", &link).unwrap();
        let (mut file, settings, _) = SettingsFile::load(link.clone(), None);
        let next = Settings {
            show_hidden: true,
            ..settings
        };
        file.save(&next).unwrap();
        assert!(std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(read(&target)["showHidden"], json!(true));
        assert_eq!(read(&target)["terminalApp"], json!("foot"));
        // A dangling link's target is created; the link stays a link.
        std::fs::remove_file(&target).unwrap();
        let mut next2 = next.clone();
        next2.confirm_delete = false;
        file.save(&next2).unwrap();
        assert!(std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(read(&target)["confirmDelete"], json!(false));
        let leftovers: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().as_encoded_bytes().starts_with(b".settings"))
            .collect();
        assert!(leftovers.is_empty(), "no temporary files left behind");
    }

    /// A `settings.json` linked into a dotfiles folder: the change reaches
    /// the link's target and the link stays, and the merge lock the WebView
    /// shares lives in the config folder, never among the dotfiles.
    #[cfg(unix)]
    #[test]
    fn a_change_reaches_a_symlinked_target_and_the_lock_stays_in_the_config_folder() {
        let dir = tempfile::tempdir().unwrap();
        let (config, dotfiles) = (dir.path().join("config"), dir.path().join("dotfiles"));
        std::fs::create_dir_all(&config).unwrap();
        std::fs::create_dir_all(&dotfiles).unwrap();
        let target = dotfiles.join(FILE_NAME);
        write(
            &target,
            json!({"settingsVersion": 3, "terminalApp": "foot"}),
        );
        let link = config.join(FILE_NAME);
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let (mut file, live, _) = SettingsFile::load(link.clone(), None);
        webview_merge(&link, json!({"theme": "nord"}));
        file.save(&Settings {
            show_hidden: true,
            ..live
        })
        .unwrap();
        assert!(std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink());
        let on_disk = read(&target);
        assert_eq!(
            (
                &on_disk["showHidden"],
                &on_disk["theme"],
                &on_disk["terminalApp"]
            ),
            (&json!(true), &json!("nord"), &json!("foot"))
        );
        assert!(config.join(config_merge::LOCK_FILE_NAME).exists());
        let in_dotfiles: Vec<_> = std::fs::read_dir(&dotfiles)
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert_eq!(in_dotfiles, [std::ffi::OsString::from(FILE_NAME)]);
    }

    #[test]
    fn legacy_macos_vibrancy_and_windows_backdrop_migrate_layout_translucency_and_opacity() {
        let from_json = |val: Value| match val {
            Value::Object(m) => settings_from(&m),
            _ => unreachable!(),
        };
        // macOsVibrancy: true -> Floating Islands + translucency on.
        let mac = from_json(json!({"macOsVibrancy": true}));
        assert_eq!(mac.layout_theme, "floating-islands");
        assert!(mac.translucency);

        // windowsBackdrop: "acrylic" + windowsBackdropOpacity: 65 -> Floating
        // Islands + translucency on + opacity 81 (matching v0.29 dark-island alpha).
        let win = from_json(json!({
            "windowsBackdrop": "acrylic",
            "windowsBackdropOpacity": 65,
            "settingsVersion": 1
        }));
        assert_eq!(win.layout_theme, "floating-islands");
        assert!(win.translucency);
        assert_eq!(win.translucency_opacity, 81);

        // windowsBackdrop: "mica" also migrates.
        let mica = from_json(json!({"windowsBackdrop": "mica"}));
        assert_eq!(mica.layout_theme, "floating-islands");
        assert!(mica.translucency);

        // windowsBackdrop: "off" stays Default + translucency off.
        let off = from_json(json!({"windowsBackdrop": "off"}));
        assert_eq!(off.layout_theme, "default");
        assert!(!off.translucency);

        // A v2+ blob was already migrated: its legacy keys no longer move it.
        let v2 = from_json(json!({"settingsVersion": 2, "macOsVibrancy": true}));
        assert_eq!(v2.layout_theme, "default");

        // Explicit layoutTheme and settingsVersion >= 3 win over legacy keys.
        let explicit = from_json(json!({
            "settingsVersion": 3,
            "layoutTheme": "soft-cards",
            "translucency": false,
            "translucencyOpacity": 40,
            "windowsBackdrop": "acrylic",
            "windowsBackdropOpacity": 65
        }));
        assert_eq!(explicit.layout_theme, "soft-cards");
        assert!(!explicit.translucency);
        assert_eq!(explicit.translucency_opacity, 40);
    }
}
