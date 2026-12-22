<!--
  SettingRow — one Settings row: label and description on the left, the
  control (children) on the right. `hidden` drops the row while the
  settings filter excludes it; `info` adds content under the description.
-->
<script lang="ts">
  import type { Snippet } from "svelte";

  interface Props {
    label: string;
    description: string;
    hidden: boolean;
    /** Extra class on the row element. */
    class?: string;
    info?: Snippet;
    children?: Snippet;
  }

  const { label, description, hidden, class: extraClass, info, children }: Props = $props();
</script>

<!-- A string template, not class={[...]}: the array form pulls Svelte's clsx
     helper into the shared startup runtime chunk (#1372). -->
<div class="setting-row{extraClass ? ` ${extraClass}` : ''}" class:hidden>
  <div class="setting-info">
    <span class="setting-label">{label}</span>
    <span class="setting-description">{description}</span>
    {@render info?.()}
  </div>
  {@render children?.()}
</div>

<style>
  .hidden {
    display: none !important;
  }

  .setting-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 20px;
    padding: 11px var(--setting-row-inset, 0);
  }

  /* Between visible rows only, so a filtered card has no stray divider. */
  :global(.setting-row:not(.hidden)) ~ .setting-row {
    border-top: 1px solid var(--divider);
  }

  .setting-info {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }

  .setting-label {
    font-size: 13px;
    font-weight: 500;
    color: var(--text-primary);
  }

  .setting-description {
    font-size: 12px;
    line-height: 1.45;
    color: var(--text-tertiary);
  }
</style>
