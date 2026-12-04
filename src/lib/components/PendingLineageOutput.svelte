<script lang="ts">
  import type { PeekGroup, PendingPeekRow } from "$lib/domain/folder-peek";
  import { ROW_THUMBNAIL_SIZE } from "$lib/domain/row-thumbnails";
  import { PENDING_LINEAGE_PREVIEW_OWNER } from "$lib/state/explorer-lineage.svelte";
  import type { ExplorerInstance } from "$lib/state/explorer.svelte";
  import { getPaneIdContext } from "$lib/state/pane-context";
  import { settingsStore } from "$lib/state/settings.svelte";
  import { windowTabsManager } from "$lib/state/window-tabs.svelte";
  import PeekGuides from "./PeekGuides.svelte";

  let { explorer, row, variant = "list", groups = [], rowIndex = -1 }: {
    explorer: ExplorerInstance;
    row: PendingPeekRow;
    variant?: "details" | "list" | "tile";
    groups?: readonly PeekGroup[];
    rowIndex?: number;
  } = $props();
  const Output = $derived(explorer.lineagePendingOutput);
  const paneId = getPaneIdContext();
  const carets = $derived(explorer.peekCaretsShown);
  const size = $derived(settingsStore.state.rowThumbnails ? ROW_THUMBNAIL_SIZE : variant === "details" ? 22 : 16);
  const selected = $derived(explorer.previewTarget?.owner === PENDING_LINEAGE_PREVIEW_OWNER && explorer.previewTarget.target.id === row.output.id);

  function preview() {
    if (paneId) windowTabsManager.setActivePane(paneId);
    explorer.previewPendingLineageOutput(row.output);
  }

  const saved = $derived(explorer.captureLineageSave(row.output));
</script>

{#if Output}
  <div role="gridcell" class="pending-output {variant}" class:carets data-lineage-pending={row.output.id}
    aria-selected={selected} style:--depth={row.depth} style:--pending-thumbnail-size="{size}px">
    {#if variant === "details"}
      <PeekGuides {groups} row={rowIndex} {carets} />
    {/if}
    <Output output={row.output} layout={variant === "tile" ? "tile" : "row"} onpreview={preview} onSaveStart={() => explorer.reserveLineageSave(row.output)} onsaved={saved}
      onDiscardStart={() => explorer.beginLineageDiscard(row.output.id)} />
  </div>
{/if}

<style>
  .pending-output {
    position: relative;
    display: flex;
    box-sizing: border-box;
    width: 100%;
    min-width: 0;
    border-radius: var(--radius-sm);
  }
  .pending-output:hover { background: var(--subtle-fill-secondary); }
  .pending-output[aria-selected="true"] { background: color-mix(in srgb, var(--accent) 8%, transparent); }
  .details {
    height: var(--details-row-height, 32px);
    --pending-name-gap: 10px;
    --pending-caret-gutter: 0px;
    padding-inline: calc(16px + var(--selection-indicator-width, 3px) + var(--pending-caret-gutter) + var(--depth) * 22px) 16px;
  }
  .details.carets { --pending-caret-gutter: 22px; }
  .list {
    height: calc(var(--list-slot-height, 30px) - 4px);
    margin-block: 2px;
    --pending-caret-gutter: 0px;
    padding-inline: calc(8px + var(--selection-indicator-width, 3px) + var(--pending-caret-gutter) + var(--depth) * 16px) 8px;
    font-size: 13px;
  }
  .list.carets { --pending-caret-gutter: 16px; }
  .tile { height: 100%; }
</style>
