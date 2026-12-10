/**
 * Settings state management using Svelte 5 runes.
 * Issue: tauri-explorer-npjh
 *
 * Stores UI preferences and hotkey customization.
 * Persisted to ~/.config/tauri-explorer/settings.json with
 * localStorage as synchronous fallback for immediate state.
 */

import { isFileViewId } from "$lib/domain/file-view-id";
import { THUMBNAIL_SIZE_CONFIG, type ThumbnailSize, type ThumbnailSizeConfig } from "$lib/domain/tile-layout";
import {
  configWriteActivity,
  configWriteRaced,
  lastWrittenConfig,
  loadPersisted,
  mergeConfigQueued,
  savePersisted,
} from "./persisted";
import {
  canonicalJson,
  changedConfigKeys,
  configChangesForKeys,
  isEmptyConfigChanges,
  type ConfigChanges,
} from "$lib/domain/config-changes";
import { decideConfigReload, type ConfigReloadReason } from "$lib/domain/config-reload";
import { readConfigFile } from "$lib/api/config";
import { NUMERIC_SETTINGS, clampNumericSetting } from "$lib/domain/settings-numbers";
import {
  boundedPersistedInput,
  isRecord,
  MAX_PERSISTED_SETTINGS_BYTES,
  normalizeSettingsInput as normalizeInput,
  type NumericSettingsKey,
  persistedExtras,
  persistedSettings,
} from "./settings-input";
import type { ViewMode } from "./types";
import {
  type PreviewPanePositionMode,
  normalizePreviewPanePositionMode,
  cyclePreviewPanePositionMode,
  resolveEffectivePreviewPanePosition,
} from "$lib/domain/preview-pane-position";
import { windowSizeStore } from "./window-size.svelte";
import { DEFAULT_LAYOUT_ID, foldLegacyCompactLayout, legacyLayoutThemeId, withLegacyLayoutMirror } from "$lib/domain/layout-theme-ids";
import { legacyTranslucency } from "$lib/domain/translucency";
import {
  CURRENT_SETTINGS_VERSION,
  SETTINGS_VERSION_KEY,
  migrateSettings,
} from "$lib/domain/settings-migration";

/** Which navigation bar buttons to display */
export interface NavBarButtons {
  back: boolean;
  forward: boolean;
  up: boolean;
  refresh: boolean;
}

export type { IconTheme } from '$lib/domain/icon-themes';
import type { IconTheme } from '$lib/domain/icon-themes';

// Tile sizes are pure layout data shared by every tile grid; re-exported here
// for existing importers.
export { THUMBNAIL_SIZE_CONFIG, type ThumbnailSize, type ThumbnailSizeConfig };

/** Which columns are visible in details view (name is always shown). Prompt
 * applies only while a lineage provider supplies labels (#1449). */
export interface ColumnVisibility { prompt: boolean; date: boolean; type: boolean; size: boolean; length: boolean; resolution: boolean; opened: boolean }

export interface Settings {
  showSidebar: boolean;
  showHidden: boolean;
  showWindowControls: boolean;
  showAddressBar: boolean;
  showPreviewPane: boolean;
  confirmDelete: boolean;
  zoomLevel: number; // percentage, e.g. 100 = 100%
  terminalApp: string; // terminal emulator command, empty = auto-detect
  backgroundOpacity: number; // 0-100, percentage of background opacity
  navBarButtons: NavBarButtons;
  showStatusBar: boolean;
  iconTheme: IconTheme;
  backgroundImage: string; // absolute path to wallpaper image, empty = none
  backgroundBlur: number; // 0-20, blur in px for custom wallpaper
  columnVisibility: ColumnVisibility;
  pluginColumnVisibility: Record<string, boolean>; // plugin Details column id → shown; absent id is shown (#1523)
  listViewColumns: number; // List column count (0 = auto, 1-6 fixed); classic List only, i.e. when folderPeek is off
  listColumnMaxWidth: number; // max width per column in px (auto mode); classic List only, i.e. when folderPeek is off
  viewMode: ViewMode; // default view mode for new panes
  defaultFileView: string; // plugin file view id for new panes, "" = built-in view mode
  previewPaneWidth: number; // width in px when docked right, 0 = default (280px)
  previewPaneHeight: number; // height in px when docked top/bottom, 0 = default (240px)
  previewPanePosition: PreviewPanePositionMode; // preview pane dock edge: right (default), bottom, top, or auto (#467, picks the edge from window size)
  terminalPanelHeight: number; // embedded terminal panel height in px
  // Terminal line-editing shortcuts (#375): action id → binding string
  // ("Alt+Backspace"). Empty/missing = disabled (native key behavior).
  terminalShortcuts: Record<string, string>;
  theme: string; // active theme id, e.g. "dark", "golden-hour"
  premiumTheme: boolean; // opt-in "premium/aurora" surface treatment (accent-tinted hairlines, glow shadows, breadcrumb pills, translucent surfaces, static depth backdrop). Off = flatter/high-contrast look (#437)
  thumbnailSize: ThumbnailSize; // tile thumbnail size tier
  rowThumbnails: boolean; // Details/List rows show 48px image/video thumbnails in taller rows (#1465)
  showGitStatus: boolean; // show git indicators on files
  recentItemsCount: number; // number of recent locations in sidebar (0 = hidden)
  showRecycleBin: boolean; // show the native recycle-bin launcher in the sidebar
  millerLayers: number; // 0-3, number of ancestor columns in miller view
  millerLayersPreferred: number; // 1-3, remembered layer count for toggle
  millerHideEmpty: boolean; // hide folders containing no visible entries from miller columns
  showManuallyHidden: boolean; // reveal manually-hidden entries (dimmed)
  showScmPanel: boolean; // show SCM panel (independent of sidebar)
  enableTerminal: boolean; // feature flag: integrated terminal panel (Ctrl+`)
  enableGitGraph: boolean; // feature flag: git commit graph tab
  f5SyncsLocalBranches: boolean; // graph F5 also fetches + fast-forwards local branches behind their upstream (#432)
  scmTreeView: boolean; // group SCM file rows by folder hierarchy
  quickOpenDebug: boolean; // show score breakdown in QuickOpen results
  integratedTitleBar: boolean; // macOS: render tabs in title bar with overlay traffic lights
  translucency: boolean; // window material (macOS vibrancy, Windows acrylic/Mica) where the platform has one; applies to new windows (#1757)
  /** @deprecated Superseded by `layoutTheme` (#1306): read by the migration,
   *  mirrored from built-in layout choices for downgraded builds. */
  floatingIslands: boolean;
  layoutTheme: string; // layout theme id: a built-in ("default", "floating-islands", "hairline-ledger", "soft-cards") or a `<config>/layouts/*.css` file name (#1306)
  compact: boolean; // compact density on any layout: tighter title bar, toolbar, status bar, rows and tile spacing (#1878; was the Compact layout, #1548)
  translucencyOpacity: number; // how much of the window material surfaces hide, 20-100 (%), see domain/vibrancy-opacity
  yaziNavigation: boolean; // left/right arrows navigate up/into folders in Details view (and List when folderPeek is off)
  folderPeek: boolean; // folder peek (inline expansion, List column flow); off = classic views (#1238)
  osRecentSources: boolean; // Date opened also reads the OS's own recent-files record (#1526)
  folderPeekCarets: boolean; // expand carets beside folders; off = a plain click on a folder toggles its peek (#1248)
  previewFontSize: number; // base font size (px) for text/code/markdown previews
  showPreviewInfo: boolean; // preview pane chrome: file name, type badge, size and modified rows (off = content only, #494)
  autoEnterSingleSubdir: boolean; // when entering a dir with exactly one visible subdir (and nothing else), descend into it recursively
  ffmpegPath: string; // explicit path to ffmpeg binary for video/audio thumbnails (empty = auto-detect)
  tabTitleGitRoot: boolean; // when the folder is inside a git repo, show the repo root name + git icon in the tab title (default on, #471)
  autoUpdate: boolean; // download signed updates in the background and offer a restart; off = notify only (default on, #1679)
  settingsVersion: number; // schema stamp on the persisted blob; drives one-shot migrations when a default flips (#506)
  warmWindow: boolean; // keep a hidden pre-warmed window pooled so Ctrl+N is near-instant
  terminalFollowsExplorer: boolean; // auto-cd the embedded terminal when the active pane navigates (#149)
  explorerFollowsTerminal: boolean; // navigate the active pane when the terminal's shell changes cwd (OSC 7) (#149)
  pluginsEnabled: Record<string, boolean>; // per-plugin enable state (id → enabled); absent id falls back to the plugin's default (#142)
  defaultPaneLayout: PaneLayoutMode; // how the generic "New Pane" command splits (#228)
}

/** How the generic "New Pane" command places new panes (#228):
 *  dwindle = split the focused pane along its longer axis (Hyprland-style);
 *  right/down = always split that way. */
export type PaneLayoutMode = "dwindle" | "right" | "down";

const MIN_ZOOM = NUMERIC_SETTINGS.zoomLevel.min;
const MAX_ZOOM = NUMERIC_SETTINGS.zoomLevel.max;
const ZOOM_STEP = 10;

const DEFAULT_SETTINGS: Settings = {
  showSidebar: true,
  showHidden: false,
  showWindowControls: true,
  showAddressBar: true,
  showPreviewPane: false,
  confirmDelete: true,
  zoomLevel: 100,
  terminalApp: "",
  backgroundOpacity: 100,
  navBarButtons: {
    back: true,
    forward: true,
    up: true,
    refresh: false, // omitted by default per tauri-k4ec
  },
  showStatusBar: true,
  iconTheme: "default",
  backgroundImage: "",
  backgroundBlur: 0,
  columnVisibility: { prompt: true, date: true, type: true, size: true, length: true, resolution: true, opened: false },
  listViewColumns: 0,
  listColumnMaxWidth: 250,
  viewMode: "details",
  defaultFileView: "",
  previewPaneWidth: 0,
  previewPaneHeight: 0,
  previewPanePosition: "right",
  terminalPanelHeight: 240,
  terminalShortcuts: {},
  theme: "light",
  premiumTheme: false,
  thumbnailSize: "small",
  rowThumbnails: false,
  showGitStatus: false,
  recentItemsCount: 6,
  showRecycleBin: true,
  millerLayers: 0,
  millerLayersPreferred: 2,
  millerHideEmpty: false,
  showManuallyHidden: false,
  showScmPanel: false,
  enableTerminal: true,
  enableGitGraph: false, // experimental: opt-in via Settings → Experimental (#1675)
  f5SyncsLocalBranches: false,
  scmTreeView: false,
  quickOpenDebug: false,
  integratedTitleBar: false,
  translucency: false,
  floatingIslands: false,
  layoutTheme: DEFAULT_LAYOUT_ID,
  compact: false,
  translucencyOpacity: 55,
  yaziNavigation: true,
  folderPeek: true,
  folderPeekCarets: true,
  osRecentSources: true,
  previewFontSize: 12,
  showPreviewInfo: true,
  autoEnterSingleSubdir: false,
  ffmpegPath: "",
  tabTitleGitRoot: true,
  autoUpdate: true,
  warmWindow: true,
  terminalFollowsExplorer: true,
  explorerFollowsTerminal: true,
  pluginsEnabled: {},
  pluginColumnVisibility: {},
  defaultPaneLayout: "dwindle",
  settingsVersion: CURRENT_SETTINGS_VERSION,
};

const STORAGE_KEY = "explorer-settings";
const CONFIG_FILENAME = "settings.json";

/** Keep only values satisfying the existing Settings contract. */
export function normalizeSettingsInput(value: unknown): Partial<Settings> {
  return normalizeInput(value, DEFAULT_SETTINGS);
}

function createSettingsStore() {
  const initialPersisted = boundedPersistedInput(loadPersisted<unknown>(STORAGE_KEY, {}));
  // A cache written before #1306 has no layoutTheme (nor, before #1757, a
  // translucency); derive them as the ledger will when settings.json loads,
  // so first paint already shows that layout and window material.
  let settings = $state<Settings>(foldLegacyCompactLayout({
    ...DEFAULT_SETTINGS,
    layoutTheme: legacyLayoutThemeId(initialPersisted),
    translucency: legacyTranslucency(initialPersisted),
    ...normalizeSettingsInput(initialPersisted),
  }));
  let extras: Record<string, unknown> = persistedExtras(initialPersisted, DEFAULT_SETTINGS);
  // settings.json is not adopted until init() resolves. Until then the live
  // object is DEFAULT_SETTINGS plus the localStorage cache, which a reinstall
  // can leave empty, so writing it to settings.json would replace the user's
  // file with defaults (#1986). Pre-load writes are recorded here instead and
  // folded into the loaded file by `settlePreLoadWrites`.
  let loaded = false;
  let preLoadPatch: Partial<Settings> = {};
  // settings.json has other writers: other windows, the native shell, the
  // user's editor, sync tools. A save therefore sends only the keys this
  // window changed, and the platform merges them into the file as it is now
  // (#2093). `dirty` holds those keys until a write confirms them, each with
  // the revision of its latest change, so a failed write is retried by the
  // next save and a re-read of the file never reverts a change still on its
  // way to disk.
  const dirty = new Map<string, number>();
  let revision = 0;
  const externalChangeListeners = new Set<() => void>();

  function persistedNow(): Record<string, unknown> {
    return persistedSettings(settings, extras);
  }

  /** Persist the change from `before` to the live settings. */
  function saveSettings(before: Record<string, unknown>, alsoWrite: Iterable<string> = []): void {
    const persisted = persistedNow();
    savePersisted(STORAGE_KEY, persisted);
    if (!loaded) return;
    markDirty([...changedConfigKeys(before, persisted), ...alsoWrite]);
    flushDirty();
  }

  function markDirty(keys: readonly string[]): void {
    if (keys.length === 0) return;
    const current = ++revision;
    for (const key of keys) dirty.set(key, current);
  }

  /**
   * Merge `changes` with this window's whole document as the seed: a file
   * that is missing or blank (a fresh install, deleted while running) gets
   * every setting and the migration stamp, not just the changed keys, or the
   * next launch would migrate it again (#2122 review).
   */
  function merge(changes: ConfigChanges): Promise<string | null> {
    return mergeConfigQueued(CONFIG_FILENAME, { ...changes, seed: persistedNow() });
  }

  // A failed write (sharing violation, a corrupt file, contention) is retried
  // with backoff until it lands, not only on the next change.
  let retryTimer: ReturnType<typeof setTimeout> | undefined;
  let failedFlushes = 0;

  function scheduleRetry(): void {
    if (retryTimer !== undefined) return;
    const delay = Math.min(30_000, 1_000 * 2 ** failedFlushes);
    failedFlushes += 1;
    retryTimer = setTimeout(() => {
      retryTimer = undefined;
      flushIfIdle();
    }, delay);
  }

  /** Flush pending keys unless a write is already carrying them. */
  function flushIfIdle(): void {
    if (dirty.size > 0 && !configWriteActivity(CONFIG_FILENAME).pending) flushDirty();
  }

  /** Send every key this window changed and the file has not confirmed. */
  function flushDirty(): void {
    if (dirty.size === 0) return;
    const sent = new Map(dirty);
    void merge(configChangesForKeys(sent.keys(), persistedNow())).then((content) => {
      if (content === null) {
        scheduleRetry();
        return;
      }
      failedFlushes = 0;
      for (const [key, sentRevision] of sent) {
        if (dirty.get(key) === sentRevision) dirty.delete(key);
      }
      adoptWritten(content);
      flushIfIdle();
    });
  }

  /** A write that is not a change of this window's (a migration stamp, the
   *  cache promoted into a missing file): sent once, never retried. */
  function writeOnce(changes: ConfigChanges): void {
    if (isEmptyConfigChanges(changes)) return;
    void merge(changes).then((content) => {
      if (content !== null) adoptWritten(content);
    });
  }

  /**
   * The file as read, with what belongs to this window kept: keys it changed
   * that the file may not hold yet, and the per-window preview pane (#2110).
   */
  function keepLocal(
    fileSettings: Settings,
    fileExtras: Record<string, unknown>,
  ): { settings: Settings; extras: Record<string, unknown> } {
    const next: Record<string, unknown> = { ...fileSettings, showPreviewPane: settings.showPreviewPane };
    const nextExtras = { ...fileExtras };
    const live = settings as unknown as Record<string, unknown>;
    for (const key of dirty.keys()) {
      if (Object.hasOwn(DEFAULT_SETTINGS, key)) next[key] = live[key];
      else if (Object.hasOwn(extras, key)) nextExtras[key] = extras[key];
      else delete nextExtras[key];
    }
    return { settings: next as unknown as Settings, extras: nextExtras };
  }

  /**
   * Adopt the file text a merge wrote. It holds every other writer's keys as
   * of the write, which this window would otherwise only learn from a watcher
   * event that the write itself may have hidden (a read overlapping the
   * write is refused, and the write's own echo matches what was written).
   */
  function adoptWritten(content: string): void {
    const parsed = parseSettingsBlob(content);
    if (!parsed) return;
    const next = keepLocal(parsed.settings, parsed.extras);
    if (changedConfigKeys(persistedSettings(next.settings, next.extras), persistedNow()).length === 0) return;
    adoptSettings(next.settings, next.extras, null);
    for (const listener of externalChangeListeners) listener();
  }

  /**
   * Fold writes made before settings.json loaded into the adopted settings.
   * The file is authoritative for every key it holds: a pre-load write was
   * computed against defaults (a size clamped on mount, a legacy theme
   * migration), not against the user's settings. It only fills keys the file
   * lacks, or everything when there was no file to adopt.
   */
  function settlePreLoadWrites(fileKeys: ReadonlySet<string>): void {
    const patch = preLoadPatch;
    preLoadPatch = {};
    loaded = true;
    const gaps = Object.fromEntries(Object.entries(patch).filter(([key]) => !fileKeys.has(key)));
    if (Object.keys(gaps).length === 0) return;
    const before = persistedNow();
    settings = { ...settings, ...gaps };
    saveSettings(before, Object.keys(gaps));
  }

  /**
   * Parse and migrate a settings.json blob. Returns null when the text is not
   * a usable settings object, so callers can distinguish "nothing to adopt"
   * from "adopted".
   */
  function parseSettingsBlob(
    raw: string,
  ): {
    settings: Settings;
    extras: Record<string, unknown>;
    migrationChanged: boolean;
    fileKeys: ReadonlySet<string>;
    file: Record<string, unknown>;
  } | null {
    try {
      if (raw.length > MAX_PERSISTED_SETTINGS_BYTES) return null;
      // A Windows editor's UTF-8 BOM; the merge writer drops it on rewrite.
      const parsed = JSON.parse(raw.replace(/^\uFEFF/, "")) as unknown;
      if (!isRecord(parsed)) return null;
      const loaded = normalizeSettingsInput(parsed);
      const { settings: migrated, changed } = migrateSettings(loaded, DEFAULT_SETTINGS, undefined, parsed);
      // The Compact layout became the compact setting (#1878). Not a ledger
      // entry: a downgraded build can write the old id under a newer stamp.
      const folded = foldLegacyCompactLayout(migrated);
      return {
        settings: folded,
        extras: persistedExtras(parsed, DEFAULT_SETTINGS),
        migrationChanged: changed || folded !== migrated,
        fileKeys: new Set(Object.keys(loaded)),
        file: parsed,
      };
    } catch {
      return null;
    }
  }

  /**
   * Adopt a parsed blob as the live settings and refresh the localStorage
   * cache. `migration` is the file object a migration changed and the
   * migrated object, if a migration ran.
   */
  function adoptSettings(
    next: Settings,
    nextExtras: Record<string, unknown>,
    migration: { from: Record<string, unknown>; to: Record<string, unknown> } | null,
  ): void {
    settings = next;
    extras = nextExtras;
    savePersisted(STORAGE_KEY, persistedSettings(settings, extras));
    // Write the migrated keys (and the version stamp) straight back, so
    // the migration applies once rather than on every launch — that is
    // what lets a user switch the setting off again afterwards (#506).
    // Only what the migration changed: never this window's own values
    // (`keepLocal`), which a reload adopts on top of the file.
    if (migration) {
      writeOnce(migrationChanges(migration.from, migration.to));
    }
  }

  /**
   * What a migration writes back: keys it changed are set, keys the file
   * lacked (filled from defaults while parsing) only fill, so a value another
   * writer stored meanwhile is not overwritten with a default.
   */
  function migrationChanges(from: Record<string, unknown>, to: Record<string, unknown>): ConfigChanges {
    const changes = configChangesForKeys(changedConfigKeys(from, to), to);
    const fill: Record<string, unknown> = {};
    for (const [key, value] of Object.entries(changes.set)) {
      if (!Object.hasOwn(from, key)) {
        fill[key] = value;
        delete changes.set[key];
      }
    }
    return { ...changes, fill };
  }

  /** The migration a parsed blob carries, for `adoptSettings`. */
  function migrationOf(parsed: NonNullable<ReturnType<typeof parseSettingsBlob>>) {
    return parsed.migrationChanged
      ? { from: parsed.file, to: persistedSettings(parsed.settings, parsed.extras) }
      : null;
  }

  /**
   * Load settings from config file, migrating from localStorage if needed.
   * Called once during app initialization.
   *
   * settings.json is the durable store of record; localStorage is a
   * synchronous cache of it that this overwrites on every load. Schema
   * migrations therefore run HERE and only here — on the authoritative blob,
   * once, with the result written back to both stores (#506).
   */
  async function init() {
    let fileKeys: ReadonlySet<string> = new Set();
    try {
      fileKeys = await loadFromDisk();
    } finally {
      settlePreLoadWrites(fileKeys);
    }
  }

  /** Adopt settings.json (or promote the cache); returns the keys the file held. */
  async function loadFromDisk(): Promise<ReadonlySet<string>> {
    const result = await readConfigFile(CONFIG_FILENAME);
    const blob = result.ok && result.data ? parseSettingsBlob(result.data) : null;
    if (blob) {
      adoptSettings(blob.settings, blob.extras, migrationOf(blob));
      return blob.fileKeys;
    }
    // settings.json exists but is not usable here (corrupt, not an object,
    // too large): leave it for the user to fix rather than promote the cache
    // into it (#2093). Memory keeps the cache; a reload adopts the fix.
    if (result.ok && typeof result.data === "string" && result.data.trim() !== "") return new Set();

    // settings.json is missing or unreadable, so promote the localStorage
    // cache into it. This blob has never been through the ledger, but
    // DEFAULT_SETTINGS supplies the current stamp, so promoting it as-is would
    // mark a legacy blob as already migrated and disarm the ledger for this
    // install forever. Reset the stamp on the LIVE object, not just on the
    // serialized copy: `saveSettings` is the other writer of it, so a
    // de-stamped write alone would be undone by the first ordinary settings
    // change in this session. Stamp 0 leaves the value alone on this launch
    // and lets the next one migrate normally. A cache that carries a real
    // stamp is NOT a legacy blob, so its own stamp is promoted instead —
    // otherwise losing settings.json would revive a decoration the user
    // turned off after the migration had already run (#506).
    const cachedBlob = boundedPersistedInput(loadPersisted<unknown>(STORAGE_KEY, {}));
    const saved = normalizeSettingsInput(cachedBlob);
    if (Object.keys(saved).length > 0) {
      extras = persistedExtras(cachedBlob, DEFAULT_SETTINGS);
      const cached = (saved as Record<string, unknown>)[SETTINGS_VERSION_KEY];
      const stamp = typeof cached === "number" && Number.isFinite(cached) ? cached : 0;
      settings = { ...settings, [SETTINGS_VERSION_KEY]: stamp };
      // Fill-only: another writer (a warm window, the native shell) may
      // create settings.json between our read and this write, and its keys
      // win. An unreadable file is refused by the platform (#2093).
      writeOnce({ set: {}, remove: [], fill: persistedNow() });
    }
    return new Set();
  }

  /**
   * Re-read settings.json after it changed on disk and adopt the result if it
   * is a genuine external edit (#599).
   *
   * Returns true only when in-memory settings actually moved, so callers can
   * skip the imperative follow-up work (re-applying the theme) on a no-op.
   * See `decideConfigReload` for why our own writes must be filtered out here
   * rather than at the watcher.
   */
  async function reloadFromDisk(): Promise<ConfigReloadReason> {
    // Sampled on both sides of the read: a settings change made while the file
    // was in flight would otherwise be clobbered by the older disk contents,
    // and a write that both starts and finishes inside the read window leaves
    // no trace in a simple "is a write pending" flag.
    const beforeRead = configWriteActivity(CONFIG_FILENAME);
    const result = await readConfigFile(CONFIG_FILENAME);
    if (!result.ok) return "unusable";
    const raw = result.data;
    const parsed = parseSettingsBlob(raw);
    // Preview pane visibility is per-window (#2110): every window writes the
    // shared file, so another window's toggle must not open or close this
    // one's. The file value only seeds new windows through `init`. Keys this
    // window changed that the file does not confirm yet are kept too (#2093).
    const next = parsed ? keepLocal(parsed.settings, parsed.extras) : null;
    const decision = decideConfigReload({
      raw,
      normalized: next ? canonicalJson(persistedSettings(next.settings, next.extras)) : null,
      currentNormalized: canonicalJson(persistedNow()),
      lastWritten: lastWrittenConfig(CONFIG_FILENAME),
      selfWriteRaced: configWriteRaced(CONFIG_FILENAME, beforeRead),
    });
    if (!decision.apply || !parsed || !next) {
      // A readable file, even one this window already matches: a change whose
      // write failed (say, while the file was corrupt) goes out again now.
      if (decision.reason !== "unusable") flushIfIdle();
      return decision.reason;
    }
    adoptSettings(next.settings, next.extras, migrationOf(parsed));
    flushIfIdle();
    return decision.reason;
  }

  function update(partial: Partial<Settings>): void {
    const normalized = withLegacyLayoutMirror(normalizeSettingsInput(partial));
    if (!loaded) preLoadPatch = { ...preLoadPatch, ...normalized };
    const before = persistedNow();
    settings = { ...settings, ...normalized };
    saveSettings(before);
  }

  function updateNumber(key: NumericSettingsKey, value: number): void {
    const clamped = clampNumericSetting(key, value);
    if (clamped !== undefined) update({ [key]: clamped });
  }

  function toggleSidebar(): void {
    update({ showSidebar: !settings.showSidebar });
  }

  function toggleHidden(): void {
    update({ showHidden: !settings.showHidden });
  }

  function toggleWindowControls(): void {
    update({ showWindowControls: !settings.showWindowControls });
  }

  function toggleAddressBar(): void {
    update({ showAddressBar: !settings.showAddressBar });
  }

  function togglePreviewPane(): void {
    update({ showPreviewPane: !settings.showPreviewPane });
  }

  function openPreviewPane(): void {
    if (!settings.showPreviewPane) update({ showPreviewPane: true });
  }

  function toggleConfirmDelete(): void {
    update({ confirmDelete: !settings.confirmDelete });
  }

  function zoomIn(): void {
    update({ zoomLevel: Math.min(MAX_ZOOM, settings.zoomLevel + ZOOM_STEP) });
  }

  function zoomOut(): void {
    update({ zoomLevel: Math.max(MIN_ZOOM, settings.zoomLevel - ZOOM_STEP) });
  }

  function zoomReset(): void {
    update({ zoomLevel: DEFAULT_SETTINGS.zoomLevel });
  }

  function reset(): void {
    if (!loaded) preLoadPatch = { ...DEFAULT_SETTINGS };
    const before = persistedNow();
    settings = { ...DEFAULT_SETTINGS };
    // Every key, not only those that differ here: another writer may have
    // changed one this window has not adopted yet.
    saveSettings(before, Object.keys(DEFAULT_SETTINGS));
  }

  /**
   * Call `listener` when a settings write brought back another writer's
   * changes and the live settings adopted them. Watcher reloads report the
   * same through `reloadFromDisk`'s result. Returns an unsubscribe function.
   */
  function onExternalChange(listener: () => void): () => void {
    externalChangeListeners.add(listener);
    return () => externalChangeListeners.delete(listener);
  }

  return {
    get state() {
      return settings;
    },
    get showSidebar() {
      return settings.showSidebar;
    },
    get showHidden() {
      return settings.showHidden;
    },
    get showWindowControls() {
      return settings.showWindowControls;
    },
    get showAddressBar() {
      return settings.showAddressBar;
    },
    get showPreviewPane() {
      return settings.showPreviewPane;
    },
    get confirmDelete() {
      return settings.confirmDelete;
    },
    get zoomLevel() {
      return settings.zoomLevel;
    },
    get terminalApp() {
      return settings.terminalApp;
    },
    get backgroundOpacity() {
      return settings.backgroundOpacity;
    },
    get navBarButtons() {
      return settings.navBarButtons;
    },
    get showStatusBar() {
      return settings.showStatusBar;
    },
    get iconTheme() {
      return settings.iconTheme;
    },
    get backgroundImage() {
      return settings.backgroundImage;
    },
    get backgroundBlur() {
      return settings.backgroundBlur;
    },
    get columnVisibility() {
      return settings.columnVisibility;
    },
    get listViewColumns() {
      return settings.listViewColumns;
    },
    get listColumnMaxWidth() {
      return settings.listColumnMaxWidth;
    },
    get viewMode() {
      return settings.viewMode;
    },
    get defaultFileView() {
      return settings.defaultFileView;
    },
    get previewPaneWidth() {
      return settings.previewPaneWidth;
    },
    get previewPaneHeight() {
      return settings.previewPaneHeight;
    },
    // Normalize on read so a malformed persisted value can never break layout.
    // This is the raw stored *mode* (may be "auto") — for the concrete edge
    // to actually render at, read `resolvedPreviewPanePosition` instead.
    get previewPanePosition() {
      return normalizePreviewPanePositionMode(settings.previewPanePosition);
    },
    // Concrete dock edge components render at: "auto" resolves via the
    // window's current size, everything else passes through unchanged.
    // A single derived seam so `+page.svelte`/`PreviewPane.svelte` never
    // have to think about "auto" themselves (#467).
    get resolvedPreviewPanePosition() {
      return resolveEffectivePreviewPanePosition(
        normalizePreviewPanePositionMode(settings.previewPanePosition),
        windowSizeStore.width,
        windowSizeStore.height,
      );
    },
    get terminalPanelHeight() {
      return settings.terminalPanelHeight;
    },
    get terminalShortcuts() {
      return settings.terminalShortcuts;
    },
    get theme() {
      return settings.theme;
    },
    get premiumTheme() {
      return settings.premiumTheme;
    },
    get thumbnailSize() {
      return settings.thumbnailSize;
    },
    get showGitStatus() {
      return settings.showGitStatus;
    },
    toggleGitStatus(): void {
      update({ showGitStatus: !settings.showGitStatus });
    },
    get recentItemsCount() {
      return settings.recentItemsCount;
    },
    setRecentItemsCount(count: number): void {
      updateNumber("recentItemsCount", count);
    },
    get showRecycleBin() {
      return settings.showRecycleBin;
    },
    toggleRecycleBin(): void {
      update({ showRecycleBin: !settings.showRecycleBin });
    },
    get millerLayers() {
      return settings.millerLayers;
    },
    setMillerLayers(n: number): void {
      const clamped = clampNumericSetting("millerLayers", n);
      if (clamped === undefined) return;
      const updates: Partial<Settings> = { millerLayers: clamped };
      if (clamped > 0) updates.millerLayersPreferred = clamped;
      update(updates);
    },
    get millerHideEmpty() {
      return settings.millerHideEmpty;
    },
    toggleMillerHideEmpty(): void {
      update({ millerHideEmpty: !settings.millerHideEmpty });
    },
    get showManuallyHidden() {
      return settings.showManuallyHidden;
    },
    toggleShowManuallyHidden(): void {
      update({ showManuallyHidden: !settings.showManuallyHidden });
    },
    get enableTerminal() {
      return settings.enableTerminal;
    },
    toggleEnableTerminal(): void {
      update({ enableTerminal: !settings.enableTerminal });
    },
    get enableGitGraph() {
      return settings.enableGitGraph;
    },
    toggleEnableGitGraph(): void {
      update({ enableGitGraph: !settings.enableGitGraph });
    },
    // Global default new panes fall back to; per-pane visibility (#434) lives
    // on the pane node (see windowTabsManager.getPaneScmVisible).
    get f5SyncsLocalBranches() {
      return settings.f5SyncsLocalBranches;
    },
    toggleF5SyncsLocalBranches(): void {
      update({ f5SyncsLocalBranches: !settings.f5SyncsLocalBranches });
    },
    get showScmPanel() {
      return settings.showScmPanel;
    },
    get scmTreeView() {
      return settings.scmTreeView;
    },
    toggleScmTreeView(): void {
      update({ scmTreeView: !settings.scmTreeView });
    },
    get quickOpenDebug() {
      return settings.quickOpenDebug;
    },
    toggleQuickOpenDebug(): void {
      update({ quickOpenDebug: !settings.quickOpenDebug });
    },
    get integratedTitleBar() {
      return settings.integratedTitleBar;
    },
    get translucency() {
      return settings.translucency;
    },
    get layoutTheme() {
      return settings.layoutTheme;
    },
    get compact() {
      return settings.compact;
    },
    get translucencyOpacity() {
      return settings.translucencyOpacity;
    },
    get yaziNavigation() {
      return settings.yaziNavigation;
    },
    get folderPeek() {
      return settings.folderPeek;
    },
    get osRecentSources() {
      return settings.osRecentSources;
    },
    get folderPeekCarets() {
      return settings.folderPeekCarets;
    },
    get previewFontSize() {
      return settings.previewFontSize;
    },
    get showPreviewInfo() {
      return settings.showPreviewInfo;
    },
    togglePreviewInfo(): void {
      update({ showPreviewInfo: !settings.showPreviewInfo });
    },
    setPreviewFontSize(px: number): void {
      updateNumber("previewFontSize", Math.round(px));
    },
    get autoEnterSingleSubdir() {
      return settings.autoEnterSingleSubdir;
    },
    get ffmpegPath() {
      return settings.ffmpegPath;
    },
    get defaultPaneLayout() {
      return settings.defaultPaneLayout;
    },
    setDefaultPaneLayout(mode: PaneLayoutMode): void {
      update({ defaultPaneLayout: mode });
    },
    get tabTitleGitRoot() {
      return settings.tabTitleGitRoot;
    },
    get autoUpdate() {
      return settings.autoUpdate;
    },
    get warmWindow() {
      return settings.warmWindow;
    },
    get terminalFollowsExplorer() {
      return settings.terminalFollowsExplorer;
    },
    toggleTerminalFollowsExplorer(): void {
      update({ terminalFollowsExplorer: !settings.terminalFollowsExplorer });
    },
    get explorerFollowsTerminal() {
      return settings.explorerFollowsTerminal;
    },
    toggleExplorerFollowsTerminal(): void {
      update({ explorerFollowsTerminal: !settings.explorerFollowsTerminal });
    },
    get pluginsEnabled() {
      return settings.pluginsEnabled;
    },
    setPluginEnabled(id: string, enabled: boolean): void {
      update({ pluginsEnabled: { ...settings.pluginsEnabled, [id]: enabled } });
    },
    toggleMillerColumns(): void {
      const on = settings.millerLayers > 0;
      update({ millerLayers: on ? 0 : settings.millerLayersPreferred });
    },
    setTheme(themeId: string): void {
      update({ theme: themeId });
    },
    setPreviewPaneWidth(px: number): void {
      updateNumber("previewPaneWidth", px);
    },
    setPreviewPaneHeight(px: number): void {
      updateNumber("previewPaneHeight", px);
    },
    setPreviewPanePosition(position: string): void {
      update({ previewPanePosition: normalizePreviewPanePositionMode(position) });
    },
    cyclePreviewPanePosition(): void {
      update({ previewPanePosition: cyclePreviewPanePositionMode(settings.previewPanePosition) });
    },
    setTerminalPanelHeight(px: number): void {
      updateNumber("terminalPanelHeight", Math.round(px));
    },
    /** Bind a terminal line-editing action (#375, #404). An empty string is
     *  STORED — it disables the action, masking any platform default; `null`
     *  removes the user entry so the platform default applies again. */
    setTerminalShortcut(actionId: string, binding: string | null): void {
      const next = { ...settings.terminalShortcuts };
      if (binding === null) delete next[actionId];
      else next[actionId] = binding.trim();
      update({ terminalShortcuts: next });
    },
    setViewMode(mode: ViewMode): void {
      update({ viewMode: mode });
    },
    setDefaultFileView(id: string | null): void {
      update({ defaultFileView: id !== null && isFileViewId(id) ? id : "" });
    },
    setListViewColumns(n: number): void {
      updateNumber("listViewColumns", n);
    },
    setListColumnMaxWidth(px: number): void {
      updateNumber("listColumnMaxWidth", px);
    },
    toggleColumn(column: keyof ColumnVisibility): void {
      update({
        columnVisibility: {
          ...settings.columnVisibility,
          [column]: !settings.columnVisibility[column],
        },
      });
    },
    toggleStatusBar(): void {
      update({ showStatusBar: !settings.showStatusBar });
    },
    toggleNavButton(button: keyof NavBarButtons): void {
      update({
        navBarButtons: {
          ...settings.navBarButtons,
          [button]: !settings.navBarButtons[button],
        },
      });
    },
    init,
    reloadFromDisk,
    onExternalChange,
    update,
    toggleSidebar,
    toggleHidden,
    toggleWindowControls,
    toggleAddressBar,
    togglePreviewPane,
    openPreviewPane,
    toggleConfirmDelete,
    zoomIn,
    zoomOut,
    zoomReset,
    reset,
  };
}

export const settingsStore = createSettingsStore();
