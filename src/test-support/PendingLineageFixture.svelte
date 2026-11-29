<script lang="ts">
  import type { LineagePendingOutput } from "$lib/domain/entry-lineage";
  import { completePending } from "./lineage-provider";
  let { output, onpreview, onSaveStart, onsaved, onDiscardStart }: { output: LineagePendingOutput; onpreview?: () => void; onSaveStart?: () => () => void; onsaved?: (path: string) => Promise<void>; onDiscardStart?: () => (error?: string) => void } = $props();
  async function save() {
    const release = onSaveStart?.();
    try { await completePending(output, true, onsaved); }
    finally { release?.(); }
  }
  async function discard() {
    const finish = onDiscardStart?.();
    try {
      await completePending(output, false);
      finish?.();
    } catch (error) {
      finish?.(error instanceof Error ? error.message : String(error));
    } finally {
      document.documentElement.setAttribute("data-delete-replied", "");
    }
  }
</script>

<button type="button" aria-label={`Preview ${output.title}`} onclick={onpreview}>
  <span data-pending-thumbnail aria-hidden="true"></span>
  <span data-pending-name data-lineage-prompt-path={output.thumbnailPath}>{output.title}</span> · Unsaved
</button>
<button onclick={save}>Save image permanently</button>
<button onclick={discard}>Delete unsaved image</button>


<style>
  button:has([data-pending-thumbnail]) { display: flex; align-items: center; padding: 0; border: 0; background: transparent; }
  [data-pending-thumbnail] { width: var(--pending-thumbnail-size); height: var(--pending-thumbnail-size); background: var(--subtle-fill-secondary); flex: none; }
</style>
