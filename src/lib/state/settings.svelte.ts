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
import { loadPersisted, savePersisted } from "./persisted";
import { changedConfigKeys, migrationConfigChanges } from "$lib/domain/config-changes";
import { createConfigMergeSync } from "./config-merge-sync";
import type { ConfigReloadReason } from "$lib/domain/config-reload";
import { NUMERIC_SETTINGS, clampNumericSetting } from "$lib/domain/settings-numbers";
import {
  boundedPersistedInput,
  keepLocal,
  normalizeSettingsInput as normalizeInput,
  type NumericSettingsKey,
  type ParsedSettingsBlob,
  parseSettingsBlob as parseBlob,
  persistedExtras,
  persistedSettings,
} from "./settings-input";
import type { ViewMode } from "./types";
import {
  normalizePreviewPanePositionMode,
  cyclePreviewPanePositionMode,
  resolveEffectivePreviewPanePosition,
} from "$lib/domain/preview-pane-position";
import { windowSizeStore } from "./window-size.svelte";
import { DEFAULT_LAYOUT_ID, foldLegacyCompactLayout, legacyLayoutThemeId, withLegacyLayoutMirror } from "$lib/domain/layout-theme-ids";
import { legacyTranslucency } from "$lib/domain/translucency";
import { CURRENT_SETTINGS_VERSION, SETTINGS_VERSION_KEY } from "$lib/domain/settings-migration";

export type { IconTheme } from '$lib/domain/icon-themes';
export type { ColumnVisibility, NavBarButtons, PaneLayoutMode, Settings } from "./settings-types";
import type { ColumnVisibility, NavBarButtons, PaneLayoutMode, Settings } from "./settings-types";

// Tile sizes are pure layout data shared by every tile grid; re-exported here
// for existing importers.
export { THUMBNAIL_SIZE_CONFIG, type ThumbnailSize, type ThumbnailSizeConfig };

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
  tileNames: true,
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
  // settings.json has other writers (other windows, the native shell, the
  // user's editor), so a save sends only the keys this window changed; they
  // stay dirty until a write confirms them, and a re-read of the file never
  // reverts a change still on its way to disk (#2093, `config-merge-sync`).
  // Seeded, unlike folder views (#2130): a missing settings.json is a fresh
  // install, not a reset, and its first write must carry the migration stamp
  // or the next launch re-runs every migration (#2122 review).
  const sync = createConfigMergeSync({ filename: CONFIG_FILENAME, document: persistedNow, adopt: adoptWritten, seed: true });
  const externalChangeListeners = new Set<() => void>();

  function persistedNow(): Record<string, unknown> {
    return persistedSettings(settings, extras);
  }

  /** Persist the change from `before` to the live settings. */
  function saveSettings(before: Record<string, unknown>, alsoWrite: Iterable<string> = []): void {
    const persisted = persistedNow();
    savePersisted(STORAGE_KEY, persisted);
    if (!loaded) return;
    sync.markDirty([...changedConfigKeys(before, persisted), ...alsoWrite]);
    sync.flush();
  }

  /** The file as read, with this window's dirty keys and preview pane kept. */
  function keepLocalOf(file: { settings: Settings; extras: Record<string, unknown> }) {
    return keepLocal(file, { settings, extras }, sync.dirtyKeys());
  }

  /**
   * Adopt settings.json text: a merge's result, or a read (#2130). It holds
   * every other writer's keys; keys this window has not written yet and the
   * per-window preview pane are kept (`keepLocal`).
   *
   * As written, without migrating: the live settings already went through
   * the load's migration, and a file that still wants one is either the cache
   * promotion's deliberate stamp 0 (the next launch migrates it, see
   * `loadFromDisk`) or an older build's write. Migrating it here would change
   * settings in memory that no write records.
   */
  function adoptText(content: string): ConfigReloadReason {
    const parsed = parseBlob(content, DEFAULT_SETTINGS, []);
    if (!parsed) return "unusable";
    const next = keepLocalOf(parsed);
    if (changedConfigKeys(persistedSettings(next.settings, next.extras), persistedNow()).length === 0) return "unchanged";
    adoptSettings(next.settings, next.extras, null);
    return "external-change";
  }

  function adoptWritten(content: string): void {
    if (adoptText(content) !== "external-change") return;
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

  function parseSettingsBlob(raw: string): ParsedSettingsBlob | null {
    return parseBlob(raw, DEFAULT_SETTINGS);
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
    if (migration) void sync.writeOnce(migrationConfigChanges(migration.from, migration.to));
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
    // Queued with this window's merges, as every read is (#2130).
    const raw = await sync.read();
    const blob = raw ? parseSettingsBlob(raw) : null;
    if (blob) {
      adoptSettings(blob.settings, blob.extras, blob.migration);
      return blob.fileKeys;
    }
    // settings.json exists but is not usable here (corrupt, blank, not an
    // object, unreadable): leave it for the user to fix rather than promote
    // the cache into it (#2093). Memory keeps the cache; a reload adopts the
    // fix, and the first save's seed fills a blank file.
    if (raw !== "") return new Set();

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
      void sync.writeOnce({ set: {}, remove: [], fill: persistedNow() });
    }
    return new Set();
  }

  /**
   * Re-read settings.json after it changed on disk and adopt it (#599).
   *
   * Returns "external-change" only when in-memory settings actually moved, so
   * callers can skip the imperative follow-up work (re-applying the theme) on
   * a no-op. The read is queued with this window's merges (#2130): it never
   * overlaps our own write, and our own write's echo matches memory, which
   * already adopted the merge's text. A missing, blank or corrupt file is
   * "unusable" and changes nothing.
   */
  async function reloadFromDisk(): Promise<ConfigReloadReason> {
    const raw = await sync.read();
    return raw ? adoptText(raw) : "unusable";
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
