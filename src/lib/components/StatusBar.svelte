<!--
  StatusBar component - Bottom status information bar
  Issue: tauri-on1c

  Shows file count, selected items, and current path info.
  Toggleable with Alt+M U.
-->
<script lang="ts">
  import type { Snippet } from "svelte";
  let { children }: { children?: Snippet } = $props();

  import { windowTabsManager } from "$lib/state/window-tabs.svelte";
  import { formatSize } from "$lib/domain/file";
  import { getSelectedEntries } from "$lib/state/selection";
  import { settingsStore } from "$lib/state/settings.svelte";

  const explorer = $derived(windowTabsManager.getActiveExplorer());
  const entries = $derived(explorer?.ownDisplayEntries ?? []);
  const selectedCount = $derived(explorer?.selectedPaths.size ?? 0);
  const totalCount = $derived(entries.length);

  const fileCount = $derived(entries.filter((e) => e.kind === "file").length);
  const folderCount = $derived(entries.filter((e) => e.kind === "directory").length);

  const totalSize = $derived(
    entries.filter((e) => e.kind === "file").reduce((sum, e) => sum + e.size, 0)
  );

  const selectedEntries = $derived.by(() => {
    if (!explorer || selectedCount === 0) return [];
    return getSelectedEntries(explorer.displayEntries, explorer.selectedPaths);
  });

  const selectedFiles = $derived(selectedEntries.filter((e) => e.kind === "file").length);
  const selectedFolders = $derived(selectedEntries.filter((e) => e.kind === "directory").length);
  const selectedSize = $derived(
    selectedEntries.filter((e) => e.kind === "file").reduce((sum, e) => sum + e.size, 0)
  );

  const currentPath = $derived(explorer?.currentPath ?? "");
  // The active pane's Tiles show no names (#2226): say so, and offer them back.
  const tileNamesHidden = $derived(explorer?.viewMode === "tiles" && !explorer.showsPluginView && !settingsStore.state.tileNames);
</script>

<div class="status-bar" data-region="status-bar">
  <div class="status-left">
    <span class="status-item">
      {totalCount} item{totalCount !== 1 ? "s" : ""}
      {#if folderCount > 0 && fileCount > 0}
        <span class="status-detail">({folderCount} folder{folderCount !== 1 ? "s" : ""}, {fileCount} file{fileCount !== 1 ? "s" : ""})</span>
      {/if}
      {#if totalSize > 0}
        <span class="status-detail">&mdash; {formatSize(totalSize)}</span>
      {/if}
    </span>
    {#if selectedCount > 0}
      <span class="status-separator">|</span>
      <span class="status-item selected-info">
        {selectedCount} selected
        {#if selectedFiles > 0 && selectedFolders > 0}
          <span class="status-detail">({selectedFolders} folder{selectedFolders !== 1 ? "s" : ""}, {selectedFiles} file{selectedFiles !== 1 ? "s" : ""})</span>
        {/if}
        {#if selectedSize > 0}
          <span class="status-detail">({formatSize(selectedSize)})</span>
        {/if}
      </span>
    {/if}
  </div>
  <div class="status-right">
    {#if tileNamesHidden}
      <button type="button" class="names-hidden" title="File names are hidden in Tiles view. Click to show them."
        onclick={() => settingsStore.update({ tileNames: true })}>
        <svg width="14" height="14" viewBox="0 0 16 16" fill="none" aria-hidden="true">
          <path d="M2 8C3.4 5.4 5.5 4 8 4C10.5 4 12.6 5.4 14 8C12.6 10.6 10.5 12 8 12C5.5 12 3.4 10.6 2 8Z" stroke="currentColor" stroke-width="1.25" stroke-linejoin="round"/>
          <circle cx="8" cy="8" r="2" stroke="currentColor" stroke-width="1.25"/>
          <path d="M3 13L13 3" stroke="currentColor" stroke-width="1.25" stroke-linecap="round"/>
        </svg>
        <span>Names hidden</span>
      </button>
    {/if}
    {@render children?.()}
    <span class="status-path" title={currentPath}>{currentPath}</span>
  </div>
</div>

<style>
  .status-bar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    height: 28px;
    padding: 0 16px;
    background: var(--layout-chrome-surface, var(--statusbar-surface));
    border-top: none;
    box-shadow: 0 -1px 0 var(--layout-hairline, var(--divider));
    font-size: var(--font-size-caption);
    color: var(--text-secondary);
    flex-shrink: 0;
    user-select: none;
    z-index: 1;
  }

  .status-left {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }

  .status-right {
    display: flex;
    align-items: center;
    min-width: 0;
    flex-shrink: 1;
  }

  .status-item {
    white-space: nowrap;
  }

  .status-detail {
    color: var(--text-tertiary);
  }

  .status-separator {
    color: var(--text-tertiary);
    opacity: 0.5;
  }

  .selected-info {
    color: var(--accent-text, var(--accent));
  }

  .names-hidden {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    height: 20px;
    margin-right: 12px;
    padding: 0 8px;
    border: 1px solid var(--surface-stroke);
    border-radius: var(--radius-pill);
    background: var(--subtle-fill-secondary);
    color: var(--text-secondary);
    font: inherit;
    white-space: nowrap;
    flex-shrink: 0;
    cursor: pointer;
  }

  .names-hidden:hover {
    background: var(--subtle-fill-tertiary);
    color: var(--text-primary);
  }

  .names-hidden:focus-visible {
    outline: 2px solid var(--focus-stroke-outer);
    outline-offset: 1px;
  }

  .status-path {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--text-tertiary);
    font-family: inherit;
    direction: rtl;
    text-align: right;
  }

</style>
