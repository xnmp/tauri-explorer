<!--
  TileVisual - What one tile shows: its icon block (image/video thumbnail,
  folder preview or file icon, plus the video marker) and its name. Shared by
  TilesView and FileTiles; the surrounding cell and TileSurface supply the
  interaction and chrome. The name defaults to the explorer-free label; the
  Tiles view passes its rename-capable EntryName instead.
-->
<script lang="ts">
  import type { Snippet } from "svelte";
  import { modifiedStamp, type FileEntry } from "$lib/domain/file";
  import type { TileLayout } from "$lib/domain/tile-layout";
  import { getFileIconColor, isImageFile, isVideoFile, isVideoMediaFile } from "$lib/domain/file-types";
  import EntryNameLabel from "./EntryNameLabel.svelte";
  import FileIcon from "./FileIcon.svelte";
  import FolderThumbnail from "./FolderThumbnail.svelte";
  import ThumbnailImage from "./ThumbnailImage.svelte";
  import VideoIndicator from "./VideoIndicator.svelte";
  import { thumbnailVersion } from "$lib/state/thumbnail-cache";

  interface Props {
    entry: FileEntry;
    layout: TileLayout;
    /** The video's thumbnail failed before (e.g. no ffmpeg): show its icon. */
    videoUnavailable?: boolean;
    onvideounavailable?: () => void;
    name?: Snippet;
  }

  let { entry, layout, videoUnavailable = false, onvideounavailable, name }: Props = $props();
  const iconColor = $derived(getFileIconColor(entry));
</script>

<!-- With names hidden (#2226) the icon carries the name as its tooltip, and
     the cell keeps it as its accessible name through an off-screen label. -->
<div class="tile-icon" style:color={iconColor} data-drag-icon title={layout.showNames ? undefined : entry.name}>
  {#if isImageFile(entry)}
    <ThumbnailImage path={entry.path} version={thumbnailVersion(entry)} size={layout.displaySize} genSize={layout.genSize} quality={layout.quality} fallbackColor={iconColor}>
      {#snippet fallback()}<FileIcon {entry} size="large" />{/snippet}
    </ThumbnailImage>
  {:else if isVideoFile(entry) && !videoUnavailable}
    <ThumbnailImage kind="video" path={entry.path} version={thumbnailVersion(entry)} size={layout.displaySize} genSize={layout.genSize} quality={layout.quality} fallbackColor={iconColor} onunavailable={onvideounavailable}>
      {#snippet fallback()}<FileIcon {entry} size="large" />{/snippet}
    </ThumbnailImage>
  {:else if entry.kind === "directory" && layout.showFolderThumbnails}
    <FolderThumbnail {entry} path={entry.path} modified={modifiedStamp(entry)} size={layout.displaySize} genSize={layout.genSize} quality={layout.quality}>
      <FileIcon {entry} size="large" />
    </FolderThumbnail>
  {:else}
    <FileIcon {entry} size="large" />
  {/if}
  {#if isVideoMediaFile(entry)}
    <span class="video-thumbnail-marker"><VideoIndicator /></span>
  {/if}
</div>
{#if layout.showNames}
  <span data-drag-name>{#if name}{@render name()}{:else}<EntryNameLabel name={entry.name} variant="tiles" />{/if}</span>
{:else}
  <span class="tile-name-hidden">{entry.name}</span>
{/if}

<style>
  /* Out of flow, so the tile is its icon block alone. */
  .tile-name-hidden {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip-path: inset(50%);
    white-space: nowrap;
  }

  .video-thumbnail-marker {
    position: absolute;
    bottom: 2px;
    right: 2px;
    line-height: 0;
    pointer-events: none;
  }
</style>
