<script lang="ts">
  import type { LineagePendingOutput } from "$lib/domain/entry-lineage";
  import { completePending } from "./lineage-provider";
  let { output }: { output: LineagePendingOutput } = $props();
</script>

<span>{output.title} · Unsaved</span>
<button onclick={() => completePending(output, true)}>Save image permanently</button>
<button onclick={() => completePending(output, false)}>Delete unsaved image</button>
