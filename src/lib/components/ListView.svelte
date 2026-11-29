<!--
  ListView - Compact multi-column list view.

  DOM-virtualized by ROW (#128): entries are chunked row-major into rows of
  `effectiveListColumns`, and each row is one fixed-height VirtualList item, so
  only the visible rows live in the DOM. This changed the fill order from the
  old column-flow (down-then-across) to row-major (across-then-down); the DOM
  stays in sequence order so the list remains name-sorted.
  Issue: tauri-explorer-9djf.5, #128
-->
<script lang="ts">
  import { onDestroy } from "svelte";
  import type { ExplorerInstance } from "$lib/state/explorer.svelte";
  import { settingsStore } from "$lib/state/settings.svelte";
  import { layoutStore } from "$lib/state/layout.svelte";
  import { useRowGridView } from "$lib/composables/use-row-grid-view.svelte";
  import { windowTabsManager } from "$lib/state/window-tabs.svelte";
  import { getFileIconColor } from "$lib/domain/file-types";

  import EntryName from "./EntryName.svelte";
  import FileIcon from "./FileIcon.svelte";
  import RowThumbnail from "./RowThumbnail.svelte";
  import GitStatusBadge from "./GitStatusBadge.svelte";
  import InlineNewFolder, { isNewFolderSentinel } from "./InlineNewFolder.svelte";
  import EntryCell from "./EntryCell.svelte";
  import VirtualList from "./VirtualList.svelte";

  import type { FileEntry } from "$lib/domain/file";

  interface Props {
    explorer: ExplorerInstance;
    contentWidth: number;
    onitemclick: (entry: FileEntry, event: MouseEvent) => void;
    onitemdblclick: (entry: FileEntry) => void;
    /** Scroll the given displayEntries index into view (bound by FileList). */
    scrollToIndex?: (index: number) => void;
    containsIndex?: (index: number) => boolean;
    fallbackTabStop: boolean;
    onviewportscroll?: () => void;
    onlayoutchange?: () => void;
  }

  let { explorer, contentWidth, onitemclick, onitemdblclick, scrollToIndex = $bindable(), containsIndex = $bindable(), fallbackTabStop, onviewportscroll, onlayoutchange }: Props = $props();

  // Fixed row height (layoutStore.listRowHeight): a single-line list item
  // (16px icon, or a 48px row thumbnail, / one text line + 4px vertical
  // padding + border) plus the 4px inter-row gap. List names are
  // `white-space: nowrap`, so every row is exactly this tall.
  const thumbnails = $derived(settingsStore.state.rowThumbnails);

  // Compute effective list column count (auto or fixed)
  const effectiveListColumns = $derived.by(() => {
    if (settingsStore.listViewColumns > 0) return settingsStore.listViewColumns;
    if (contentWidth <= 0) return 1;
    return Math.max(1, Math.min(6, Math.floor(contentWidth / settingsStore.listColumnMaxWidth)));
  });

  // Shared row-grid wiring (interactions, pointer drag, sentinel splice,
  // row chunking, scrollToIndex mapping) — see useRowGridView.
  const grid = useRowGridView({
    getExplorer: () => explorer,
    refreshPanes: () => windowTabsManager.refreshAllPanes(),
    getColumns: () => effectiveListColumns,
  });
  const { interactions, pointerDrag } = grid;
  const revealIndex = grid.scrollToIndex, contains = grid.containsIndex;
  scrollToIndex = revealIndex;
  containsIndex = contains;
  // Folder Peek can swap List renderers live; retire only our own bindings.
  onDestroy(() => {
    if (scrollToIndex === revealIndex) scrollToIndex = undefined;
    if (containsIndex === contains) containsIndex = undefined;
  });
</script>

<div class="list-view" data-columns={effectiveListColumns}>
  <VirtualList
    class="list-scroller file-rows"
    role="grid" aria-label="Files" aria-multiselectable={true}
    aria-rowcount={grid.rows.length} aria-colcount={effectiveListColumns}
    tabindex={fallbackTabStop ? 0 : -1}
    bind:containsIndex={grid.rowContainsIndex}
    items={grid.rows}
    pinnedIndices={grid.renamePins}
    itemHeight={layoutStore.listRowHeight}
    itemOverflow="visible"
    viewportPadding="6px 8px"
    getKey={(row) => row.startIndex}
    {onviewportscroll}
    {onlayoutchange}
    bind:scrollToIndex={grid.rowScrollToIndex}
  >
    {#snippet children(row, rowIndex)}
      <div role="row" aria-rowindex={rowIndex + 1} class="list-row" style="grid-template-columns: repeat({effectiveListColumns}, minmax(0, 1fr));">
        {#each row.items as entry, col (entry.path)}
          {#if isNewFolderSentinel(entry)}
            <div role="gridcell"><InlineNewFolder {explorer} variant="list" /></div>
          {:else}
          <EntryCell column={col + 1} class="list-item" index={row.startIndex + col - grid.sentinelOffset} {entry} {explorer} {interactions} {pointerDrag} {onitemclick} {onitemdblclick}>
            <span class="list-icon" class:thumbnail={thumbnails} data-drag-icon style:color={entry.kind !== "directory" ? getFileIconColor(entry) : undefined}>
              {#if thumbnails}<RowThumbnail {entry} />{:else}<FileIcon {entry} size="small" />{/if}
            </span>
            <span data-drag-name><EntryName {entry} index={row.startIndex + col - grid.sentinelOffset} {explorer} variant="list" /></span>
            <GitStatusBadge entryName={entry.name} />
          </EntryCell>
          {/if}
        {/each}
      </div>
    {/snippet}
  </VirtualList>
</div>

<style>
  .list-view {
    display: flex;
    flex-direction: column;
    flex: 1;
    min-height: 0;
  }

  /* Each virtualized row is an equal-width grid. minmax(0, 1fr), not 1fr: a
     1fr track's implicit min is min-content, so a long unbreakable name (or the
     wider rename box) would expand its column and shove the others sideways. A
     0 min keeps every column an equal share and lets the name truncate / the
     rename box overflow instead. */
  .list-view :global(.list-row) {
    display: grid;
    gap: 4px;
    align-items: start;
  }

  .list-view :global(.list-item) {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 4px 8px;
    width: 100%;
    background: transparent;
    border: 1px solid transparent;
    border-left-width: var(--selection-indicator-width);
    border-radius: var(--radius-sm);
    cursor: pointer;
    text-align: left;
    font-family: inherit;
    font-size: 13px;
    color: var(--text-primary);
  }

  /* View chrome must stay below FileList’s keyboard ring even when this
     renderer’s styles arrive after the shared surface; pointer-focus resets
     never match :focus-visible. */
  .list-view :global(.list-item:where(:focus:not(:focus-visible))) {
    outline: none;
  }

  .list-view :global(.list-item:where(:hover)) {
    background: var(--subtle-fill-secondary);
  }

  .list-view :global(.list-item:where(.selected)) {
    background: color-mix(in srgb, var(--accent) 8%, transparent);
    border-color: transparent;
    border-left-color: var(--accent);
  }

  /* Ghosted entries (hidden, empty folder, cut) dim their icon and quiet
     their label to --text-secondary. Dimming the whole row pulled the name
     below WCAG AA contrast in every theme (#785); Windows Explorer ghosts
     the icon for the same states. */
  .list-view :global(.list-item:is(.hidden-entry, .empty-folder, .cut)) {
    color: var(--text-secondary);
  }

  .list-view :global(.list-item:is(.hidden-entry, .empty-folder) [data-drag-icon]) {
    opacity: 0.55;
  }

  .list-view :global(.list-item:is(.hidden-entry, .empty-folder):is(:hover, .selected) [data-drag-icon]) {
    opacity: 0.8;
  }

  .list-view :global(.list-item.cut [data-drag-icon]) {
    opacity: 0.5;
  }

  .list-view :global(.list-item:where(.in-clipboard:not(.cut))) {
    outline: 1px dashed var(--accent);
    outline-offset: -1px;
  }

  .list-view :global(.list-item.drop-target) {
    background: color-mix(in srgb, var(--accent) 15%, transparent);
    box-shadow: inset 0 0 0 1px var(--accent);
  }

  .list-view :global(.list-item.drop-target.copy-drop) {
    background: color-mix(in srgb, var(--system-success) 15%, transparent);
    box-shadow: inset 0 0 0 1px var(--system-success);
  }

  .list-view :global(.list-icon) {
    display: flex;
    align-items: center;
    justify-content: center;
    width: 16px;
    height: 16px;
    flex-shrink: 0;
  }

  .list-view :global(.list-icon.thumbnail) {
    width: auto;
    height: auto;
  }

  /* Name and rename styles are handled by EntryName component */

  /* Let the name fill (and truncate within) its share of the row; min-width:0
     is what actually allows it to shrink below the text's intrinsic width. */
  .list-view :global(.list-item > [data-drag-name]) {
    flex: 1;
    min-width: 0;
  }

  /* While renaming, let the content-width rename box extend past the item over
     neighbouring columns instead of being clipped to its grid cell. The parent
     grid cell and virtual row must also allow the overflow. */
  .list-view :global(.list-item:has(.rename-input)) {
    overflow: visible;
    z-index: 2;
  }
</style>
