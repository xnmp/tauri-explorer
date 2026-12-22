<!--
  SettingsSidebar — the Settings dialog's search field and section list.
  Plugins and Keyboard Shortcuts have dialogs of their own, so their entries
  open those. In a narrow dialog the list becomes a wrapping strip.
-->
<script lang="ts">
  import { dialogStore } from "$lib/state/dialogs.svelte";
  import type { SETTINGS_SECTIONS, SettingsSectionId } from "$lib/domain/settings-rows";

  interface Props {
    query: string;
    searchInput: HTMLInputElement | null;
    /** The sections to list: all, or those with a search match. */
    sections: readonly (typeof SETTINGS_SECTIONS)[number][];
    /** The section on show; null while searching. */
    active: SettingsSectionId | null;
    onselect: (id: SettingsSectionId) => void;
    pluginsMatch: boolean;
    shortcutsMatch: boolean;
  }

  let {
    query = $bindable(), searchInput = $bindable(), sections, active, onselect, pluginsMatch, shortcutsMatch,
  }: Props = $props();

  // Icon colours follow the bookmarks sidebar, which tints each folder icon.
  const ICONS: Record<SettingsSectionId | "plugins" | "shortcuts", { color: string; path: string }> = {
    ai: { color: "#c678b8", path: "M8 2l1.3 3.7L13 7 9.3 8.3 8 12 6.7 8.3 3 7l3.7-1.3zM12.5 11v3M11 12.5h3" },
    appearance: { color: "#e08345", path: "M2.5 13.5c2.2 0 3.7-.6 3.7-2.6a1.85 1.85 0 0 0-3.7 0c0 1.5-.8 2.1-.8 2.1zM6 9.5l6.8-7.3 1 .9L7 10.2" },
    navBar: { color: "#3b9fc4", path: "M2 3.5h12v9H2zM10.5 8h-5M7.5 6l-2 2 2 2" },
    behavior: { color: "#5fa855", path: "M2 5h6M11 5h3M2 11h3M8 11h6M9.5 3.5v3M6.5 9.5v3" },
    terminal: { color: "#2aa58c", path: "M2 3h12v10H2zM4.5 6l2 2-2 2M8.5 10H11" },
    experimental: { color: "#c9a227", path: "M6 2h4M6.7 2v4.3L3.2 13.5h9.6L9.3 6.3V2M5 10.5h6" },
    issueReports: { color: "#dc6464", path: "M3.5 14V2.5h8L10.2 5.5l1.3 3h-8" },
    plugins: { color: "#8f7fd6", path: "M6 2v3.5M10 2v3.5M4 5.5h8v2a4 4 0 0 1-8 0zM8 11.5V14" },
    shortcuts: { color: "#7d8ba0", path: "M2 4.5h12v7H2zM4.5 7h.01M7 7h.01M9.5 7h.01M11.7 7h.01M5.5 9.3h5" },
  };
</script>

{#snippet icon(id: keyof typeof ICONS)}
  <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true" style:color={ICONS[id].color}>
    <path d={ICONS[id].path} stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round"/>
  </svg>
{/snippet}

<div class="settings-sidebar">
  <div class="search">
    <svg width="14" height="14" viewBox="0 0 16 16" fill="none" aria-hidden="true">
      <path d="M7 2.5a4.5 4.5 0 1 0 0 9 4.5 4.5 0 0 0 0-9zM10.5 10.5l3 3" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/>
    </svg>
    <input
      autocorrect="off" autocapitalize="none"
      type="text"
      class="settings-search"
      placeholder="Search settings"
      aria-label="Search settings"
      bind:value={query}
      bind:this={searchInput}
      autocomplete="off"
      spellcheck="false"
    />
  </div>

  <nav aria-label="Settings sections">
    {#each sections as section (section.id)}
      <button class="section-link" class:active={active === section.id}
        aria-current={active === section.id ? "true" : undefined} onclick={() => onselect(section.id)}>
        {@render icon(section.id)}{section.label}
      </button>
    {/each}
    {#if pluginsMatch}
      <button class="section-link" aria-label="Open Plugins" onclick={() => dialogStore.openPlugins()}>
        {@render icon("plugins")}Plugins<span class="opens" aria-hidden="true">…</span>
      </button>
    {/if}
    {#if shortcutsMatch}
      <button class="section-link" aria-label="Open Keyboard Shortcuts" onclick={() => dialogStore.openKeybindings()}>
        {@render icon("shortcuts")}Keyboard Shortcuts<span class="opens" aria-hidden="true">…</span>
      </button>
    {/if}
  </nav>
</div>

<style>
  .settings-sidebar {
    flex: 0 0 212px;
    box-sizing: border-box;
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 14px 10px;
    overflow-y: auto;
    background: var(--subtle-fill-tertiary);
    border-right: 1px solid var(--divider);
  }

  .search {
    position: relative;
    flex: none;
    color: var(--text-secondary);
  }

  .search svg {
    position: absolute;
    left: 10px;
    top: 50%;
    transform: translateY(-50%);
    pointer-events: none;
  }

  .settings-search {
    box-sizing: border-box;
    width: 100%;
    height: 32px;
    padding: 0 10px 0 31px;
    border: 1px solid var(--control-stroke);
    border-radius: var(--radius-sm);
    background: var(--control-fill);
    font-family: inherit;
    font-size: 13px;
    color: var(--text-primary);
    outline: none;
  }

  .settings-search:focus {
    border-color: var(--accent);
  }

  .settings-search::placeholder {
    color: var(--text-tertiary);
  }

  nav {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .section-link {
    display: flex;
    align-items: center;
    gap: 10px;
    height: 34px;
    padding: 0 10px;
    border: none;
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-primary);
    font: inherit;
    font-size: 13px;
    text-align: left;
    white-space: nowrap;
    cursor: pointer;
  }

  .section-link svg {
    flex: none;
  }

  .section-link:hover {
    background: var(--subtle-fill-secondary);
  }

  .section-link.active {
    background: var(--control-fill-secondary);
    font-weight: 600;
  }

  .section-link:focus-visible {
    outline: 2px solid var(--focus-stroke-outer);
    outline-offset: -2px;
  }

  .opens {
    margin-left: -8px;
    color: var(--text-tertiary);
  }

  @container (max-width: 640px) {
    .settings-sidebar {
      flex: none;
      padding: 10px 12px;
      border-right: none;
      border-bottom: 1px solid var(--divider);
    }

    nav {
      flex-direction: row;
      flex-wrap: wrap;
    }

    .section-link {
      height: 28px;
      padding: 0 8px;
      gap: 6px;
    }

    .section-link svg {
      display: none;
    }

    .opens {
      margin-left: -5px;
    }
  }
</style>
