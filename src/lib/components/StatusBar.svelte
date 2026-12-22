<!--
  StatusBar component - Bottom status information bar
  Issue: tauri-on1c

  Shows file count, selected items, and current path info.
  Toggleable with Alt+M U.
-->
<script lang="ts">
  import { tileNamesShown } from "$lib/state/tile-names";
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
  const tileNamesHidden = $derived(explorer?.viewMode === "tiles" && !explorer.showsPluginView && !tileNamesShown(explorer.ownEntries));
</script>

<div class="status-bar" data-region="status-bar">
  <div class="status-left">
    {#if tileNamesHidden}
      <div class="names-hidden">
        <button type="button" class="names-hint" aria-label="File names are hidden" aria-describedby="names-hidden-card">?</button>
        <div class="names-card" id="names-hidden-card">
          <span>File names are hidden</span>
          <button type="button" class="names-show" onclick={() => settingsStore.update({ tileNames: true })}>Show names</button>
        </div>
      </div>
    {/if}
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
    position: relative;
    display: flex;
    flex-shrink: 0;
  }

  .names-hint {
    display: grid;
    place-items: center;
    width: 16px;
    height: 16px;
    padding: 0;
    border: 1px solid var(--control-stroke);
    border-radius: 50%;
    background: transparent;
    color: var(--text-secondary);
    font: inherit;
    font-size: 11px;
    font-weight: 600;
    line-height: 1;
    cursor: help;
  }

  .names-hidden:is(:hover, :focus-within) .names-hint {
    background: var(--subtle-fill-tertiary);
    color: var(--text-primary);
  }

  /* Shown while the hint or the card itself is hovered or focused; the clear
     bottom border bridges the gap, so the pointer can cross to the button. */
  .names-card {
    position: absolute;
    left: -8px;
    bottom: 100%;
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 8px 8px 8px 12px;
    border-bottom: 8px solid transparent;
    color: var(--text-primary);
    white-space: nowrap;
    visibility: hidden;
    opacity: 0;
    transition: opacity var(--transition-fast), visibility var(--transition-fast);
  }

  .names-card::before {
    content: "";
    position: absolute;
    inset: 0;
    z-index: -1;
    border: 1px solid var(--surface-stroke);
    border-radius: var(--radius-md);
    background: var(--background-solid);
    box-shadow: 0 4px 16px rgba(0, 0, 0, 0.2);
  }

  .names-hidden:is(:hover, :focus-within) .names-card {
    visibility: visible;
    opacity: 1;
  }

  .names-show {
    height: 24px;
    padding: 0 10px;
    border: 1px solid var(--control-stroke);
    border-radius: var(--radius-sm);
    background: var(--subtle-fill-secondary);
    color: var(--text-primary);
    font: inherit;
    cursor: pointer;
  }

  .names-show:hover {
    background: var(--subtle-fill-tertiary);
  }

  .names-hidden button:focus-visible {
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
