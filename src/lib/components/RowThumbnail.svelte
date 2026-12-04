<script lang="ts">
  import type { FileEntry } from "$lib/domain/file";
  import { getFileIconColor } from "$lib/domain/file-types";
  import { ROW_THUMBNAIL_GEN_SIZE, ROW_THUMBNAIL_QUALITY, ROW_THUMBNAIL_SIZE, rowThumbnailKind } from "$lib/domain/row-thumbnails";
  import { settingsStore } from "$lib/state/settings.svelte";
  import FileIcon from "./FileIcon.svelte";
  import ThumbnailImage from "./ThumbnailImage.svelte";
  import { thumbnailVersion } from "$lib/state/thumbnail-cache";

  let { entry, variant, dragIcon = false }: {
    entry: FileEntry;
    variant: "details" | "list";
    dragIcon?: boolean;
  } = $props();

  const thumbnails = $derived(settingsStore.state.rowThumbnails);
  const kind = $derived(thumbnails ? rowThumbnailKind(entry) : null);
  const color = $derived(entry.kind === "directory" ? undefined : getFileIconColor(entry));
</script>

<span class="row-icon {variant === "details" ? "icon" : "list-icon"}" class:tinted={color !== undefined} class:thumbnail={thumbnails}
  data-drag-icon={dragIcon ? "" : undefined} aria-hidden={variant === "details" || !dragIcon ? true : undefined}
  style:--file-icon-color={color}>
  {#if thumbnails}
    <span class="row-thumbnail" data-row-thumbnail={kind ?? "icon"} style:--row-thumbnail-size="{ROW_THUMBNAIL_SIZE}px" style:--row-icon-scale={ROW_THUMBNAIL_SIZE / 64}>
      {#if kind}
        <ThumbnailImage {kind} path={entry.path} version={thumbnailVersion(entry)} size={ROW_THUMBNAIL_SIZE} genSize={ROW_THUMBNAIL_GEN_SIZE}
          quality={ROW_THUMBNAIL_QUALITY} fallbackColor={color}>
          {#snippet fallback()}<FileIcon {entry} size="large" />{/snippet}
        </ThumbnailImage>
      {:else}
        <span class="row-thumbnail-icon"><FileIcon {entry} size="large" /></span>
      {/if}
    </span>
  {:else}
    <FileIcon {entry} size="small" />
  {/if}
</span>

<style>
  .row-icon {
    display: flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
    width: 16px;
    height: 16px;
  }
  .row-icon.icon { width: 22px; height: 22px; }
  .row-icon.thumbnail { width: auto; height: auto; }
  .row-icon.list-icon.tinted { color: var(--file-icon-color); }
  .row-icon.icon.tinted { color: var(--icon-file-tint, var(--file-icon-color, var(--text-secondary))); }

  .row-thumbnail {
    display: flex;
    align-items: center;
    justify-content: center;
    width: var(--row-thumbnail-size);
    height: var(--row-thumbnail-size);
    flex-shrink: 0;
  }

  /* The large icon is 64px; scale it into the thumbnail box like ThumbnailImage's
     pack-icon fallback, without changing layout size. */
  .row-thumbnail-icon {
    width: 100%;
    height: 100%;
    display: flex;
    align-items: center;
    justify-content: center;
  }

  .row-thumbnail-icon :global(> *) {
    flex-shrink: 0;
    transform: scale(var(--row-icon-scale));
  }
</style>
