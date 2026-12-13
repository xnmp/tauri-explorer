<!--
  Large (Tiles) built-in file artwork, 64px on a 48-unit viewBox (#1532).
  Loaded lazily through large-file-art.svelte.ts; FileIcon picks the variant.
  The glyph is drawn twice: an offset copy flattened to translucent black
  beneath it stands in for `filter: drop-shadow(0 2px 2px ...)`, which
  WebKitGTK re-rasterizes for every visible tile on every scroll frame. Do not
  replace the copy with a CSS or SVG <filter>: both re-render per paint.
-->
<script lang="ts">
  import type { LargeFileArtProps } from './large-file-art.svelte';

  let { kind, label, fontSize, color, sprite }: LargeFileArtProps = $props();
</script>

<span class="icon-cat icon-{kind}" style:color={kind === "lang" ? color : undefined}>
  <svg width="64" height="64" viewBox="0 0 48 48" fill="none">
    <!-- 1.5 units = 2 CSS px at 64px. -->
    <g class="baked-icon-shadow" transform="translate(0 1.5)">{@render art()}</g>
    {@render art()}
  </svg>
</span>

{#snippet art()}
  <!-- Glyphs: icons/classic/*.svg. FileIcon passes the sprite URL: a lazy chunk importing icon-sprites splits a startup chunk out (#1491). -->
  <use href="{sprite}#{label && (kind === "code" || kind === "document") ? `${kind}-label` : kind}" width="48" height="48"/>
  {#if label && kind === "lang"}
    <text x="24" y="30" text-anchor="middle" font-size="{fontSize + 4}" font-weight="700" font-family="system-ui, sans-serif" fill="currentColor" fill-opacity="0.8">{label}</text>
  {:else if label && kind === "code"}
    <text x="24" y="33" text-anchor="middle" font-size="{fontSize}" font-weight="700" font-family="system-ui, -apple-system, sans-serif" fill="currentColor" fill-opacity="0.85">{label}</text>
  {:else if label && kind === "document"}
    <text x="24" y="35" text-anchor="middle" font-size="{fontSize}" font-weight="700" font-family="system-ui, -apple-system, sans-serif" fill="currentColor" fill-opacity="0.7">{label}</text>
  {/if}
{/snippet}

<style>
  .icon-cat { display: inline-flex; align-items: center; justify-content: center; }
  /* The document's paper (`var(--icon-paper, white)`) is white; its shadow is not. */
  .baked-icon-shadow { color: #000; opacity: 0.2; --icon-paper: currentColor; }
  .icon-image      { color: var(--icon-file-tint, var(--icon-image)); }
  .icon-archive    { color: var(--icon-file-tint, var(--icon-archive)); }
  .icon-code       { color: var(--icon-file-tint, var(--icon-code)); }
  .icon-media      { color: var(--icon-file-tint, var(--icon-media)); }
  .icon-executable { color: var(--icon-file-tint, var(--icon-executable)); }
  .icon-document   { color: var(--icon-file-tint, var(--icon-document)); }
</style>
