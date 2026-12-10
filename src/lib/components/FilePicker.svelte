<!--
  FilePicker - system file-picker window (portal mode).

  Rendered instead of the full app when the URL carries ?picker=...
  (window spawned by the xdg-desktop-portal FileChooser backend in
  src-tauri/src/portal.rs). Reuses the real Explorer Sidebar (with bookmarks),
  NavigationBar (with BreadcrumbAutocomplete and Ctrl+F FilterBar), 1-layer
  MillerColumns, FileList, and PickerQuickOpen inside an ephemeral session.
-->
<script lang="ts">
  import { onMount, onDestroy, tick, untrack } from "svelte";
  import { flushSharedHistory } from "$lib/state/shared-history";
  import { toastStore } from "$lib/state/toast.svelte";
  import { verifyPathsExist } from "$lib/api/files";
  import { getHomeDirectory } from "$lib/api/environment";
  import { pickerRespond } from "$lib/api/system";
  import { extractError } from "$lib/api/common";
  import type { FileEntry, ViewMode } from "$lib/domain/file";
  import { basename, joinPath, parentDir } from "$lib/domain/path";
  import { isVirtualPath } from "$lib/domain/virtual-path";
  import type { SearchResult } from "$lib/api/search";
  import { recentFilesStore } from "$lib/state/recent-files.svelte";
  import { frecencyStore } from "$lib/state/frecency.svelte";
  import { matchesPickerExtensions } from "$lib/domain/file-picker";
  import { windowTabsManager } from "$lib/state/window-tabs.svelte";
  import { loadFilePickerPrefs, saveFilePickerPrefs } from "$lib/state/file-picker-prefs";
  import type { PaneId } from "$lib/state/types";
  import Sidebar from "./Sidebar.svelte";
  import PickerPane from "./PickerPane.svelte";
  import PickerQuickOpen from "./PickerQuickOpen.svelte";

  export interface PickerInfo {
    mode: "open" | "save";
    token: string;
    multiple: boolean;
    directory: boolean;
    folder: string | null;
    name: string;
    title: string;
    extensions?: readonly string[];
  }

  interface Props {
    info: PickerInfo;
  }

  let { info }: Props = $props();

  const initialPrefs = loadFilePickerPrefs();
  // info comes from the window URL and never changes — initial capture is fine.
  // svelte-ignore state_referenced_locally
  let saveName = $state(info.name);
  let paneId = $state<PaneId | null>(null);
  let showSidebar = $state(initialPrefs.showSidebar);
  let quickOpenOpen = $state(false);
  let intentRevision = 0;
  /** Root the quick-open searches under: the picker's starting folder. */
  let searchRoot = $state("/");
  let focusPaneEntry = $state<((entry: FileEntry) => void) | undefined>();
  let clearSession: (() => void) | null = null;
  let lastObservedPath = "";

  const explorer = $derived(paneId ? windowTabsManager.getExplorer(paneId) : undefined);
  const currentDir = $derived(explorer?.currentPath ?? "");
  const showMiller = $derived(explorer ? explorer.millerLayers > 0 : initialPrefs.showMiller);
  const viewMode = $derived<ViewMode>(explorer?.viewMode ?? "list");

  function toggleSidebar(): void {
    showSidebar = !showSidebar;
    saveFilePickerPrefs({ showSidebar, showMiller });
  }

  function toggleMiller(): void {
    const next = !showMiller;
    explorer?.setMillerLayers(next ? 1 : 0);
    saveFilePickerPrefs({ showSidebar, showMiller: next });
  }

  function setPickerViewMode(mode: ViewMode): void {
    explorer?.setViewMode(mode);
  }

  const selectedFiles = $derived.by(() => {
    if (!explorer || info.directory) return [] as FileEntry[];
    const files = explorer
      .getSelectedEntries()
      .filter((e) => e.kind !== "directory" && !isVirtualPath(e.path));
    return info.multiple ? files : files.slice(0, 1);
  });

  const heading = $derived(
    info.title ||
      (info.directory ? "Select Folder" : info.mode === "save" ? "Save File" : "Select File"),
  );

  const canConfirm = $derived(
    info.directory
      ? currentDir.length > 0 && !isVirtualPath(currentDir)
      : info.mode === "save"
        ? currentDir.length > 0
          && !isVirtualPath(currentDir)
          && saveName.trim().length > 0
          && matchesPickerExtensions({ name: saveName.trim(), kind: "file" }, info.extensions)
        : selectedFiles.length > 0,
  );

  function pickerEntryFilter(entry: FileEntry): boolean {
    if (info.directory && entry.kind !== "directory") return false;
    return matchesPickerExtensions(entry, info.extensions);
  }

  function noteUserIntent(): void {
    intentRevision++;
  }

  // Any navigation (sidebar bookmark, Miller column, breadcrumb, Back/Forward)
  // supersedes any older in-flight Quick Open validation.
  $effect(() => {
    const path = explorer?.currentPath ?? "";
    if (path && path !== lastObservedPath) {
      if (lastObservedPath) intentRevision++;
      lastObservedPath = path;
    }
  });

  function handleUserSelect(entry: FileEntry): void {
    if (info.mode === "save" && entry.kind !== "directory") {
      saveName = entry.name;
    }
  }

  function handleFileActivate(entry: FileEntry): void {
    if (info.directory) return;
    if (info.mode === "save") {
      saveName = entry.name;
      return;
    }
    void respond([entry.path]);
  }

  async function respond(paths: string[]): Promise<void> {
    const revision = ++intentRevision;
    if (paths.some((path) => isVirtualPath(path))) return;
    if (!info.directory && paths.some((path) => !matchesPickerExtensions({ name: basename(path), kind: "file" }, info.extensions))) return;
    if (info.mode === "open") {
      const validation = await verifyPathsExist(paths, info.directory ? "directory" : "file");
      if (revision !== intentRevision) return;
      if (!validation.ok || !validation.data) {
        toastStore.error(validation.ok ? "The selected file or folder no longer exists or has changed type." : "Could not verify the selected file or folder.");
        return;
      }
    }
    // Persist before the terminal IPC reply: the native backend closes this window.
    for (const path of paths) {
      recentFilesStore.add(path, basename(path), info.directory ? "directory" : "file");
      if (info.directory) frecencyStore.recordAccess(path);
      else frecencyStore.recordFileAction(path);
    }
    await flushSharedHistory();
    if (revision !== intentRevision) return;
    await pickerRespond(info.token, paths, false).catch((error) => toastStore.error(extractError(error)));
  }

  async function confirm(): Promise<void> {
    if (!canConfirm) return;
    if (info.directory) {
      await respond([currentDir]);
    } else if (info.mode === "save") {
      await respond([joinPath(currentDir, saveName.trim())]);
    } else {
      await respond(selectedFiles.map((entry) => entry.path));
    }
  }

  async function cancel(): Promise<void> {
    intentRevision++;
    await pickerRespond(info.token, [], true).catch(() => {});
  }

  function handleKeydown(event: KeyboardEvent): void {
    if (event.defaultPrevented || event.isComposing || quickOpenOpen) return;
    const target = event.target as HTMLElement | null;
    const modifier = (event.ctrlKey || event.metaKey) && !event.altKey;

    if (modifier && event.key.toLowerCase() === "p") {
      intentRevision++;
      event.preventDefault();
      quickOpenOpen = true;
      return;
    }

    if (modifier && event.key.toLowerCase() === "f") {
      event.preventDefault();
      explorer?.openFilter();
      return;
    }

    if ((modifier && event.key.toLowerCase() === "l") || (event.altKey && !event.ctrlKey && !event.metaKey && event.key.toLowerCase() === "d")) {
      event.preventDefault();
      window.dispatchEvent(new Event("explorer:focus-address-bar"));
      return;
    }

    if (event.altKey && !event.ctrlKey && !event.metaKey) {
      if (event.key === "ArrowLeft") { event.preventDefault(); noteUserIntent(); void explorer?.goBack(); return; }
      if (event.key === "ArrowRight") { event.preventDefault(); noteUserIntent(); void explorer?.goForward(); return; }
      if (event.key === "ArrowUp") { event.preventDefault(); noteUserIntent(); void explorer?.goUp(); return; }
    }

    if (event.key === "Escape") {
      event.preventDefault();
      if (explorer?.showFilter) {
        explorer.closeFilter();
      } else {
        void cancel();
      }
      return;
    }

    if (target?.closest("input, textarea, select, [contenteditable=true]")) {
      if (event.key === "Enter" && target.matches(".name-input") && canConfirm) {
        event.preventDefault();
        void confirm();
      } else if (event.key === "Enter" && target.matches(".filter-input")) {
        event.preventDefault();
        const first = explorer?.displayEntries[0];
        if (first) focusPaneEntry?.(first);
      }
      return;
    }
  }

  /** Quick-open pick: files confirm (open) or prefill (save); dirs navigate. */
  async function handleQuickOpenPick(result: SearchResult): Promise<void> {
    const revision = ++intentRevision;
    if (result.kind === "directory") {
      const validation = await verifyPathsExist([result.path], "directory");
      if (revision !== intentRevision) return;
      if (!validation.ok || !validation.data) {
        toastStore.error(validation.ok ? "This folder no longer exists or has changed type." : "Could not verify this folder.");
        return;
      }
      await explorer?.navigateTo(result.path, { autoEnterSingleSubdir: false });
      await tick();
      return;
    }
    if (info.mode === "save") {
      await explorer?.navigateTo(parentDir(result.path), { autoEnterSingleSubdir: false });
      saveName = result.name;
      return;
    }
    await respond([result.path]);
  }

  async function startWindowDrag(event: MouseEvent): Promise<void> {
    if (event.button !== 0) return;
    if ((event.target as HTMLElement).closest("input, button")) return;
    try {
      const { getCurrentWindow } = await import("@tauri-apps/api/window");
      await getCurrentWindow().startDragging();
    } catch {
      // Browser mode
    }
  }

  function startSession(base: string): void {
    searchRoot = base;
    const handle = windowTabsManager.initEphemeral(base, {
      isFileListingSurface: () => false,
      configure: (exp) => {
        exp.setViewMode("list");
        exp.setMillerLayers(initialPrefs.showMiller ? 1 : 0);
        exp.setFileView(null);
        exp.setEntryFilter(pickerEntryFilter);
      },
    });
    clearSession = handle.clear;
    paneId = handle.paneId;
  }

  onMount(() => {
    let active = true;
    const requested = untrack(() => info.folder);
    if (requested) {
      startSession(requested);
    } else {
      void getHomeDirectory().then((home) => {
        if (!active) return;
        startSession(home.ok ? home.data : "/");
      });
    }
    return () => { active = false; };
  });

  onDestroy(() => {
    intentRevision++;
    clearSession?.();
    clearSession = null;
  });
</script>

<svelte:window onkeydown={handleKeydown} />

<div class="picker" data-region="app">
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <header class="picker-header" onmousedown={startWindowDrag}>
    <div class="picker-header-left">
      <div class="icon-group" role="group" aria-label="Panels">
        <button
          type="button"
          class="icon-toggle"
          class:active={showSidebar}
          onclick={toggleSidebar}
          aria-label="Toggle sidebar"
          aria-pressed={showSidebar}
          title={showSidebar ? "Collapse sidebar" : "Expand sidebar"}
        >
          <svg width="14" height="14" viewBox="0 0 16 16" fill="none" aria-hidden="true">
            <rect x="1.5" y="2.5" width="13" height="11" rx="2" stroke="currentColor" stroke-width="1.3" />
            {#if showSidebar}
              <path d="M2 4.5C2 3.67 2.67 3 3.5 3H5.5V13H3.5C2.67 13 2 12.33 2 11.5V4.5Z" fill="currentColor" opacity="0.28" />
            {/if}
            <path d="M5.5 2.5V13.5" stroke="currentColor" stroke-width="1.3" />
          </svg>
        </button>
        <button
          type="button"
          class="icon-toggle"
          class:active={showMiller}
          onclick={toggleMiller}
          aria-label="Toggle Miller column"
          aria-pressed={showMiller}
          title={showMiller ? "Collapse Miller column" : "Expand Miller column"}
        >
          <svg width="14" height="14" viewBox="0 0 16 16" fill="none" aria-hidden="true">
            <rect x="1.5" y="2.5" width="13" height="11" rx="2" stroke="currentColor" stroke-width="1.3" />
            {#if showMiller}
              <rect x="5.5" y="3" width="4" height="10" fill="currentColor" opacity="0.28" />
            {/if}
            <path d="M5.5 2.5V13.5M9.5 2.5V13.5" stroke="currentColor" stroke-width="1.3" />
          </svg>
        </button>
      </div>
      <span class="picker-title">{heading}</span>
    </div>
    <div class="picker-header-controls">
      <div class="icon-group" role="group" aria-label="View mode">
        <button
          type="button"
          class="icon-toggle"
          class:active={viewMode === "list"}
          onclick={() => setPickerViewMode("list")}
          aria-label="List view"
          aria-pressed={viewMode === "list"}
          title="List view"
        >
          <svg width="14" height="14" viewBox="0 0 16 16" fill="none" aria-hidden="true">
            <path d="M2 4H6.5M2 8H6.5M2 12H6.5M9.5 4H14M9.5 8H14M9.5 12H14" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" />
          </svg>
        </button>
        <button
          type="button"
          class="icon-toggle"
          class:active={viewMode === "details"}
          onclick={() => setPickerViewMode("details")}
          aria-label="Details view"
          aria-pressed={viewMode === "details"}
          title="Details view"
        >
          <svg width="14" height="14" viewBox="0 0 16 16" fill="none" aria-hidden="true">
            <path d="M2 3.5H14M2 7.5H9.5M11.5 7.5H14M2 11.5H9.5M11.5 11.5H14" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" />
          </svg>
        </button>
        <button
          type="button"
          class="icon-toggle"
          class:active={viewMode === "tiles"}
          onclick={() => setPickerViewMode("tiles")}
          aria-label="Tiles view"
          aria-pressed={viewMode === "tiles"}
          title="Tiles view"
        >
          <svg width="14" height="14" viewBox="0 0 16 16" fill="none" aria-hidden="true">
            <rect x="2" y="2" width="4.8" height="4.8" rx="1.2" stroke="currentColor" stroke-width="1.3" />
            <rect x="9.2" y="2" width="4.8" height="4.8" rx="1.2" stroke="currentColor" stroke-width="1.3" />
            <rect x="2" y="9.2" width="4.8" height="4.8" rx="1.2" stroke="currentColor" stroke-width="1.3" />
            <rect x="9.2" y="9.2" width="4.8" height="4.8" rx="1.2" stroke="currentColor" stroke-width="1.3" />
          </svg>
        </button>
      </div>
      <button
        type="button"
        class="quick-open-trigger"
        onclick={() => { intentRevision++; quickOpenOpen = true; }}
        title="Quick Open (Ctrl+P)"
      >
        <span>Quick Open</span>
        <kbd>Ctrl+P</kbd>
      </button>
      <button
        type="button"
        class="close-btn"
        onclick={cancel}
        aria-label="Close"
        title="Cancel (Esc)"
      >
        <svg width="12" height="12" viewBox="0 0 12 12" fill="none">
          <path d="M2.5 2.5L9.5 9.5M9.5 2.5L2.5 9.5" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" />
        </svg>
      </button>
    </div>
  </header>

  <div class="picker-main" data-region="main" class:no-sidebar={!showSidebar}>
    {#if showSidebar}
      <Sidebar />
    {/if}
    <div class="picker-panes" data-region="panes">
      {#if paneId && explorer}
        <PickerPane
          {paneId}
          {explorer}
          singleSelect={!info.multiple && info.mode === "open" && !info.directory}
          disabled={quickOpenOpen}
          onActivateFile={handleFileActivate}
          onUserSelect={handleUserSelect}
          onConfirm={confirm}
          onUserIntent={noteUserIntent}
          bind:focusEntry={focusPaneEntry}
        />
      {/if}
    </div>
  </div>

  <div class="picker-actions">
    {#if info.mode === "save"}
      <input
        autocorrect="off"
        autocapitalize="none"
        class="name-input"
        type="text"
        placeholder="File name"
        spellcheck="false"
        autocomplete="off"
        bind:value={saveName}
      />
    {:else if info.directory}
      <span class="selection-hint">{currentDir}</span>
    {:else}
      <span class="selection-hint">
        {selectedFiles.length > 0
          ? selectedFiles.map((entry) => entry.name).join(", ")
          : "No file selected"}
      </span>
    {/if}
    <div class="actions">
      <button type="button" class="btn-cancel" onclick={cancel}>Cancel</button>
      <button type="button" class="btn-select" onclick={confirm} disabled={!canConfirm}>
        {info.mode === "save" ? "Save" : "Select"}
      </button>
    </div>
  </div>
</div>

<PickerQuickOpen
  open={quickOpenOpen}
  onClose={() => (quickOpenOpen = false)}
  root={searchRoot}
  directoriesOnly={info.directory}
  extensions={info.extensions}
  onPick={handleQuickOpenPick}
/>

<style>
  .picker {
    display: flex;
    flex-direction: column;
    height: 100%;
    background: color-mix(in srgb, var(--background-mica, var(--background-solid, #1e1e1e)) calc(var(--bg-opacity, 1) * 100%), transparent);
    color: var(--text-primary, #eee);
    font-size: 13px;
    overflow: hidden;
  }

  .picker-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    height: 38px;
    padding: 0 12px;
    border-bottom: 1px solid var(--layout-hairline, var(--divider, rgba(128, 128, 128, 0.25)));
    user-select: none;
    flex-shrink: 0;
  }

  .picker-header-left {
    display: flex;
    align-items: center;
    gap: 10px;
    min-width: 0;
  }

  .picker-title {
    font-weight: var(--font-weight-semibold, 600);
    font-size: 13px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .picker-header-controls {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-shrink: 0;
  }

  .icon-group {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    padding: 2px;
    border-radius: var(--radius-sm, 6px);
    background: var(--control-fill, rgba(128, 128, 128, 0.08));
    border: 1px solid var(--control-stroke, rgba(128, 128, 128, 0.22));
  }

  .icon-toggle {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 24px;
    height: 22px;
    border: none;
    border-radius: calc(var(--radius-sm, 6px) - 2px);
    background: transparent;
    color: var(--text-secondary, #aaa);
    cursor: pointer;
  }

  .icon-toggle:hover {
    background: var(--subtle-fill-secondary, rgba(128, 128, 128, 0.16));
    color: var(--text-primary, #eee);
  }

  .icon-toggle.active {
    background: color-mix(in srgb, var(--accent, #0078d4) 22%, transparent);
    color: var(--accent-text, var(--accent, #60cdff));
  }

  .quick-open-trigger {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 24px;
    padding: 0 8px;
    border-radius: var(--radius-sm, 6px);
    border: 1px solid var(--control-stroke, rgba(128, 128, 128, 0.3));
    background: var(--control-fill, rgba(128, 128, 128, 0.1));
    color: var(--text-secondary, #bbb);
    font: inherit;
    font-size: 12px;
    cursor: pointer;
  }

  .quick-open-trigger:hover {
    background: var(--control-fill-secondary, rgba(128, 128, 128, 0.18));
    color: var(--text-primary, #eee);
  }

  .quick-open-trigger kbd {
    font-family: inherit;
    font-size: 11px;
    opacity: 0.75;
  }

  .close-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 26px;
    height: 26px;
    border: none;
    border-radius: var(--radius-sm, 6px);
    background: transparent;
    color: var(--text-secondary, #bbb);
    cursor: pointer;
  }

  .close-btn:hover {
    background: var(--subtle-fill-secondary, rgba(128, 128, 128, 0.16));
    color: var(--text-primary, #eee);
  }

  .picker-main {
    display: flex;
    flex: 1;
    min-height: 0;
    overflow: hidden;
  }

  .picker-panes {
    display: flex;
    flex: 1;
    min-width: 0;
    min-height: 0;
    overflow: hidden;
  }

  .picker-actions {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 8px 12px;
    border-top: 1px solid var(--layout-hairline, var(--divider, rgba(128, 128, 128, 0.25)));
    background: var(--layout-chrome-surface, var(--background-card-secondary, transparent));
    flex-shrink: 0;
  }

  .name-input {
    flex: 1;
    min-width: 0;
    padding: 6px 10px;
    background: var(--control-fill, rgba(128, 128, 128, 0.1));
    border: 1px solid var(--control-stroke, rgba(128, 128, 128, 0.3));
    border-radius: var(--radius-sm, 6px);
    color: inherit;
    font: inherit;
    outline: none;
  }

  .name-input:focus {
    border-color: var(--accent, #0078d4);
  }

  .selection-hint {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--text-secondary, #bbb);
    font-size: 12px;
  }

  .actions {
    display: flex;
    gap: 8px;
    flex-shrink: 0;
  }

  .actions button {
    padding: 5px 16px;
    border-radius: var(--radius-sm, 6px);
    border: 1px solid var(--control-stroke, rgba(128, 128, 128, 0.3));
    background: var(--control-fill, rgba(128, 128, 128, 0.1));
    color: inherit;
    font: inherit;
    cursor: pointer;
  }

  .actions button:hover:not(:disabled) {
    background: var(--control-fill-secondary, rgba(128, 128, 128, 0.18));
  }

  .btn-select {
    background: var(--accent, #0078d4) !important;
    color: var(--text-on-accent, #fff) !important;
    border-color: transparent !important;
  }

  .btn-select:hover:not(:disabled) {
    filter: brightness(1.08);
  }

  .btn-select:disabled {
    opacity: 0.45;
    cursor: not-allowed;
  }
</style>
