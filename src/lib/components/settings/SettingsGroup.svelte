<!--
  SettingsGroup — a titled card of Settings rows. It hides, title included,
  while the search filter excludes every row in `rows`.
-->
<script lang="ts">
  import type { Snippet } from "svelte";
  import type { SettingsSearchTerms } from "$lib/domain/settings-rows";

  interface Props {
    title?: string;
    rows: SettingsSearchTerms[];
    matches: (...terms: string[]) => boolean;
    children: Snippet;
  }

  const { title, rows, matches, children }: Props = $props();
  const hidden = $derived(!rows.some((terms) => matches(...terms)));
</script>

<div class="settings-card-group" class:hidden>
  {#if title}<h4>{title}</h4>{/if}
  <div class="settings-card">{@render children()}</div>
</div>

<style>
  .hidden {
    display: none !important;
  }

  .settings-card-group + :global(.settings-card-group) {
    margin-top: 18px;
  }

  h4 {
    margin: 0 0 8px;
    font-size: 13px;
    font-weight: 600;
    color: var(--text-secondary);
  }

  .settings-card {
    --setting-row-inset: 16px;
    border: 1px solid var(--divider);
    border-radius: var(--radius-md, 8px);
    background: var(--control-fill-tertiary, transparent);
  }
</style>
