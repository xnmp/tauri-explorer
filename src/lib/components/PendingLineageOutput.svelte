<script lang="ts">
  import type { PendingPeekRow } from "$lib/domain/folder-peek";
  import type { ExplorerInstance } from "$lib/state/explorer.svelte";

  let { explorer, row, layout = "row" }: {
    explorer: ExplorerInstance;
    row: PendingPeekRow;
    layout?: "row" | "tile";
  } = $props();
  const Output = $derived(explorer.lineagePendingOutput);
</script>

{#if Output}
  <div role="gridcell" class="pending-output" class:tile={layout === "tile"} data-lineage-pending={row.output.id} style:--depth={row.depth}>
    <Output output={row.output} {layout} />
  </div>
{/if}

<style>
  .pending-output {
    display: flex;
    box-sizing: border-box;
    height: 100%;
    min-width: 0;
    padding-inline: calc(12px + var(--depth) * 16px) 8px;
  }
  .pending-output.tile {
    padding: 0;
    width: 100%;
  }
</style>
