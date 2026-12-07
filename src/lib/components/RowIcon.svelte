<!--
  RowIcon - The icon of a Details or List row: the 48px RowThumbnail box while
  the `rowThumbnails` setting is on (#1465), the 16px FileIcon otherwise. One
  component so real rows and the inline new-folder editor cannot disagree
  (#2054: the editor kept the 16px icon inside a thumbnail-height row).
  Callers keep their own wrapper (`.icon` / `.list-icon`) and its sizing.
-->
<script lang="ts">
  import type { FileEntry } from "$lib/domain/file";
  import { settingsStore } from "$lib/state/settings.svelte";
  import FileIcon from "./FileIcon.svelte";
  import RowThumbnail from "./RowThumbnail.svelte";

  /** `thumbnails` overrides the live setting for a renderer that pins it at mount (ListColumnsView). */
  let { entry, thumbnails }: { entry: FileEntry; thumbnails?: boolean } = $props();
  const showThumbnail = $derived(thumbnails ?? settingsStore.state.rowThumbnails);
</script>

{#if showThumbnail}<RowThumbnail {entry} />{:else}<FileIcon {entry} size="small" />{/if}
