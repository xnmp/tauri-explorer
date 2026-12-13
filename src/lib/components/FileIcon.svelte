<!--
  FileIcon component - renders file/folder icons by category and size.
  Shared dispatch for Material, Classic, Minimal and Catppuccin icon packs.
  Issue: tauri-18op, tauri-explorer-gmpb
-->
<script lang="ts">
  import type { FileEntry } from "$lib/domain/file";
  import { getFileIconCategory, getFileExtensionLabel, isVideoMediaFile, getExtension } from "$lib/domain/file-types";
  import { iconEntry } from "$lib/domain/symlink";
  import type { IconPack } from '$lib/domain/icon-themes';
  import { iconThemeStore } from '$lib/state/icon-theme.svelte';
  import { fileIconRegistry } from '$lib/plugins/file-icon-registry.svelte';
  import { CLASSIC_LANGUAGE_ICONS, CLASSIC_BRANDS, CLASSIC_BADGES, type ClassicLanguageIcon } from './icons/classic-artwork';
  // Classic and Minimal artwork live in icons/classic/ and icons/minimal/, shared with the native shell.
  import classicSprite from './icons/classic-sprite.svg?url';
  // Under Vite's inline limit: a data: URL cannot back an external <use>.
  import minimalSprite from './icons/minimal-sprite.svg?url&no-inline';
  import FolderIcon from './FolderIcon.svelte';
  import MaterialFileIcon from './MaterialFileIcon.svelte';
  import CatppuccinFileIcon from './CatppuccinFileIcon.svelte';
  import { largeFileArt, type LargeFileArtKind } from './icons/large-file-art.svelte';

  interface Props {
    entry: FileEntry;
    size: "small" | "large";
    theme?: IconPack;
  }

  let { entry: ownEntry, size, theme }: Props = $props();
  // A file link wears its target's icon (#2127); its badge marks it as a link.
  const entry = $derived(iconEntry(ownEntry));

  // A plugin's artwork for this extension wins over every icon pack (#1523).
  const pluginIcon = $derived(fileIconRegistry.forEntry(entry));
  const iconCategory = $derived(getFileIconCategory(entry));
  const effectiveTheme = $derived(theme ?? iconThemeStore.effectiveTheme);
  const useMaterial = $derived(effectiveTheme === "material");
  const useMinimal = $derived(effectiveTheme === "minimal");
  const minimalColor = 'var(--icon-file-tint, var(--text-secondary, currentColor))';
  const extLabel = $derived(getFileExtensionLabel(entry));
  /** Font size for extension label - shorter labels get bigger text */
  const extFontSize = $derived(
    extLabel.length <= 2 ? 12 : extLabel.length <= 3 ? 10 : extLabel.length <= 4 ? 8.5 : 7
  );

  const langIcon = $derived<ClassicLanguageIcon | null>(
    entry.kind === "file" && Object.hasOwn(CLASSIC_LANGUAGE_ICONS, getExtension(entry.name))
      ? CLASSIC_LANGUAGE_ICONS[getExtension(entry.name)] : null
  );
  const badge = $derived(langIcon && Object.hasOwn(CLASSIC_BADGES, langIcon.id) ? CLASSIC_BADGES[langIcon.id] : null);
  const LargeArt = $derived(size === "large" ? largeFileArt() : undefined);
  const kind = $derived<LargeFileArtKind>(
    iconCategory === "image" || iconCategory === "archive" ? iconCategory
      : langIcon ? "lang"
      : iconCategory === "code" || iconCategory === "media" || iconCategory === "executable" ? iconCategory
      : "document"
  );

</script>

{#if pluginIcon}
  <img class="icon-cat plugin-file-icon" src={pluginIcon.src} alt="" draggable="false"
    width={size === "small" ? 16 : 64} height={size === "small" ? 16 : 64} />
{:else if useMaterial && entry.kind === 'file'}
  <MaterialFileIcon {entry} {size} />
{:else if effectiveTheme === 'catppuccin'}
  <CatppuccinFileIcon {entry} {size} />
{:else if isVideoMediaFile(entry)}
  <span class="icon-cat icon-video" role="img" aria-label="Video" style:color={useMinimal ? minimalColor : undefined}>
    <svg width={size === "small" ? 16 : 64} height={size === "small" ? 16 : 64} viewBox="0 0 24 24" fill="none" aria-hidden="true">
      <g class="baked-icon-shadow" transform="translate(0 0.75)"><use href="{classicSprite}#video" width="24" height="24" /></g>
      <use href="{classicSprite}#video" width="24" height="24" />
    </svg>
  </span>
{:else if entry.kind === 'directory'}
  <FolderIcon {entry} {size} theme={effectiveTheme} />
{:else if !useMinimal && langIcon && CLASSIC_BRANDS.includes(langIcon.id)}
  <span class="icon-cat" style:color={langIcon.color}>
    <svg width={size === 'small' ? 16 : 64} height={size === 'small' ? 16 : 64} viewBox="0 0 128 128" aria-hidden="true">
      <g class="baked-icon-shadow" transform="translate(0 4)"><use href="{classicSprite}#{langIcon.id}" width="128" height="128"/></g>
      <use href="{classicSprite}#{langIcon.id}" width="128" height="128"/>
    </svg>
  </span>
{:else if !useMinimal && badge}
  <span class="icon-cat language-badge" data-icon-theme="classic">
    <svg width={size === 'small' ? 16 : 64} height={size === 'small' ? 16 : 64} viewBox="0 0 48 48" aria-hidden="true">
      <g class="baked-icon-shadow" transform="translate(0 1.5)"><use href="{classicSprite}#badge" width="48" height="48"/></g>
      <use href="{classicSprite}#badge" width="48" height="48" style:color={langIcon?.color}/>
      <text x="40" y="38" text-anchor="end" font-family="Arial, sans-serif" font-size="25" font-weight="700" letter-spacing="-1.3" fill={badge.ink}>{badge.text}</text>
    </svg>
  </span>
{:else if langIcon?.id === "html"}
  <!-- One web-document silhouette across sizes and icon themes. -->
  <span class="icon-cat icon-html" style:color={useMinimal ? minimalColor : langIcon.color}>
    <svg width={size === "small" ? 16 : 64} height={size === "small" ? 16 : 64}
      viewBox="0 0 24 24" fill="none" aria-hidden="true">
      <g class="baked-icon-shadow" transform="translate(0 0.75)"><use href="{classicSprite}#html" width="24" height="24"/></g>
      <use href="{classicSprite}#html" width="24" height="24"/>
    </svg>
  </span>
{:else if useMinimal && size === "small"}
  <!--
    Minimal icon theme: clean monochrome outlines (small)
  -->
    <svg data-icon-theme="minimal" style:color={minimalColor} width="16" height="16" viewBox="0 0 18 18" fill="none">
      <use href="{minimalSprite}#file-small" width="18" height="18"/>
    </svg>

{:else if useMinimal}
  <!--
    Minimal icon theme: clean monochrome outlines (large)
  -->
    <svg data-icon-theme="minimal" style:color={minimalColor} width="64" height="64" viewBox="0 0 48 48" fill="none">
      <use href="{minimalSprite}#file" width="48" height="48"/>
      {#if extLabel}
        <text x="24" y="35" text-anchor="middle" font-size="{extFontSize}" font-weight="600" font-family="system-ui, -apple-system, sans-serif" fill="currentColor" fill-opacity="0.6">{extLabel}</text>
      {/if}
    </svg>

{:else if size === "small"}
  <!--
    Small icons: 16x16 element, 18x18 viewBox (list & details views)
  -->
  <span class="icon-cat icon-{kind}" style:color={kind === "lang" ? langIcon?.color : undefined}>
  {#if kind === "lang"}
    <!-- Language fallback: colored rounded square with extension label -->
    <svg width="16" height="16" viewBox="0 0 16 16" fill="none">
      <use href="{classicSprite}#lang-small" width="16" height="16"/>
      <text x="8" y="12" text-anchor="middle" font-size="7" font-weight="700" font-family="system-ui, sans-serif" fill="currentColor">{extLabel}</text>
    </svg>
  {:else}
    {@const docLabel = kind === "document" && extLabel && extLabel.length <= 4}
    <svg width="16" height="16" viewBox="0 0 18 18" fill="none">
      <use href="{classicSprite}#{docLabel ? "document-label" : kind}-small" width="18" height="18"/>
      {#if docLabel}
        <text x="9.5" y="13.5" text-anchor="middle" font-size="{extLabel.length <= 2 ? 6.5 : 5.5}" font-weight="700" font-family="system-ui, sans-serif" fill="currentColor" fill-opacity="0.7">{extLabel}</text>
      {/if}
    </svg>
  {/if}
  </span>
{:else if LargeArt}
  <!-- Large (Tiles) artwork lives in a lazy chunk with its static shadow (#1532). -->
  <LargeArt {kind} label={extLabel} fontSize={extFontSize} color={langIcon?.color} sprite={classicSprite} />
{/if}

<style>
  /* Category icon color wrappers — themes override via --icon-file-tint (all) or per-category vars */
  .icon-cat {
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }
  /* No CSS filter on any icon (#1530, #1532): WebKitGTK re-rasterizes a
     filtered element for every visible tile on every scroll frame (Tiles p95
     ~105 ms vs ~24 ms unfiltered on 1,596 tiles). Large built-in artwork
     instead carries a static copy of its shape, offset 2 CSS px and drawn
     black at low opacity beneath the glyph (icons/LargeFileArt.svelte for
     the category artwork); 16px rows draw none. Never swap this for an SVG
     <filter>: it re-renders per paint just the same. */
  .baked-icon-shadow { color: #000; opacity: 0.2; }
  :global(svg[width="16"] > .baked-icon-shadow) { display: none; }
  .icon-cat.plugin-file-icon { object-fit: contain; pointer-events: none; }
  .icon-image      { color: var(--icon-file-tint, var(--icon-image)); }
  .icon-archive    { color: var(--icon-file-tint, var(--icon-archive)); }
  .icon-code       { color: var(--icon-file-tint, var(--icon-code)); }
  .icon-media, .icon-video { color: var(--icon-file-tint, var(--icon-media)); }
  .icon-executable { color: var(--icon-file-tint, var(--icon-executable)); }
  .icon-document   { color: var(--icon-file-tint, var(--icon-document)); }

</style>
