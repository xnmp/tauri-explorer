<!--
  PickerPane - single-pane Explorer surface for the system file picker.
  Reuses NavigationBar (breadcrumbs + BreadcrumbAutocomplete + FilterBar),
  MillerColumns (locked to 1 ancestor column), and FileList.
-->
<script lang="ts">
  import { tick, untrack, onDestroy } from "svelte";
  import type { FileEntry } from "$lib/domain/file";
  import { resolveFileListMove } from "$lib/domain/file-list-navigation";
  import { inlinePanelFloors, MILLER_WIDTH } from "$lib/domain/inline-panels";
  import type { ListNavigationSnapshot } from "$lib/domain/list-column-flow";
  import type { TileNavigationSnapshot } from "$lib/domain/tile-panel-navigation";
  import { useTypeAhead } from "$lib/composables/use-type-ahead.svelte";
  import { createDeferredFocusRequest, focusStillOwned } from "$lib/state/deferred-focus";
  import { dialogStore } from "$lib/state/dialogs.svelte";
  import type { ExplorerInstance } from "$lib/state/explorer.svelte";
  import { setPaneIdContext } from "$lib/state/pane-context";
  import { rowFocusRing } from "$lib/state/row-focus-ring";
  import { settingsStore } from "$lib/state/settings.svelte";
  import type { PaneId } from "$lib/state/types";
  import { windowTabsManager } from "$lib/state/window-tabs.svelte";
  import FileList from "./FileList.svelte";
  import MillerColumns from "./MillerColumns.svelte";
  import NavigationBar from "./NavigationBar.svelte";

  interface Props {
    paneId: PaneId;
    explorer: ExplorerInstance;
    singleSelect: boolean;
    disabled: boolean;
    onActivateFile: (entry: FileEntry) => void;
    onUserSelect: (entry: FileEntry) => void;
    onConfirm: () => void;
    onUserIntent: () => void;
    focusEntry?: (entry: FileEntry) => void;
  }

  let {
    paneId,
    explorer,
    singleSelect,
    disabled,
    onActivateFile,
    onUserSelect,
    onConfirm,
    onUserIntent,
    focusEntry = $bindable(),
  }: Props = $props();

  const paneExplorer = untrack(() => explorer);
  const mountedPaneId = untrack(() => paneId);
  setPaneIdContext(mountedPaneId);

  const reserveInlineWidth = () => windowTabsManager.paneViewport.reserveInlineWidth(mountedPaneId);
  const inlineFloors = $derived(inlinePanelFloors({
    miller: paneExplorer.millerLayers > 0,
    scm: false,
  }));

  let paneRef = $state<HTMLElement | null>(null);
  let getListNavigation = $state<(() => ListNavigationSnapshot | null) | undefined>();
  let getTilesNavigation = $state<(() => TileNavigationSnapshot | null) | undefined>();
  let fileListScrollToEntry = $state<((entry: FileEntry, focusVisible?: boolean) => void) | undefined>();

  focusEntry = (entry: FileEntry) => {
    paneExplorer.selectEntry(entry, { ctrlKey: false, shiftKey: false });
    onUserSelect(entry);
    fileListScrollToEntry?.(entry, true);
  };

  let navigationFocusRequest: ReturnType<typeof createDeferredFocusRequest> | null = null;
  function prepareNavigationFocus() {
    navigationFocusRequest?.cancel();
    navigationFocusRequest = null;
    if (disabled) return null;
    const active = document.activeElement;
    const request = createDeferredFocusRequest(window, () =>
      !!paneRef?.isConnected && !disabled
      && !document.activeElement?.matches("input, textarea, select, [contenteditable='true']")
      && focusStillOwned(active, document.activeElement, document.body),
    );
    navigationFocusRequest = request;
    return {
      cancel: request.cancel,
      complete(restore: boolean) {
        void tick().then(() => {
          if (navigationFocusRequest === request) navigationFocusRequest = null;
          if (!request.consume()) return;
          const selected = paneExplorer.focusedEntry;
          if (selected) fileListScrollToEntry?.(selected, restore ? rowFocusRing.shown : undefined);
          else paneRef?.focus({ preventScroll: true });
        });
      },
    };
  }

  function revealSelectedAfterSelection() {
    const selected = paneExplorer.focusedEntry;
    if (!selected) return;
    void tick().then(() => {
      if (paneRef?.isConnected && !disabled && paneExplorer.focusedEntry?.path === selected.path) {
        fileListScrollToEntry?.(selected);
      }
    });
  }

  $effect(() => {
    paneExplorer.onNavigationFocus = prepareNavigationFocus;
    paneExplorer.onReveal = revealSelectedAfterSelection;
    return () => {
      navigationFocusRequest?.cancel();
      navigationFocusRequest = null;
      paneExplorer.onNavigationFocus = null;
      paneExplorer.onReveal = null;
    };
  });

  // Fallback type-ahead when focus sits on the pane shell or document.body.
  const typeAhead = useTypeAhead(() => paneExplorer.topLevelEntries, (entry) => {
    onUserIntent();
    paneExplorer.selectEntry(entry, {});
    onUserSelect(entry);
    fileListScrollToEntry?.(entry);
  });
  $effect(() => { void paneExplorer.currentPath; typeAhead.reset(); });
  onDestroy(() => typeAhead.reset());

  function gridColumns(viewMode: string): number {
    const gridEl = paneRef?.querySelector<HTMLElement>(`.${viewMode}-view`);
    const cols = gridEl ? parseInt(gridEl.dataset.columns ?? "") : NaN;
    return Number.isFinite(cols) && cols > 0 ? cols : 1;
  }

  function handleWindowKeydown(event: KeyboardEvent): void {
    if (disabled || event.defaultPrevented || event.isComposing || dialogStore.isPaneBlocked(paneId)) return;
    const target = event.target as HTMLElement | null;
    if (!target || target.isContentEditable || target.closest('input, textarea, select, [contenteditable="true"], .picker-actions')) return;
    if (!target.matches('.file-list .entry-item, .file-list .virtual-viewport:is([role="grid"], [role="treegrid"], [role="tree"], [role="listbox"]), .explorer-pane, body')) return;

    if (!target.closest(".file-list") && typeAhead.handleKeydown(event)) {
      event.preventDefault();
      return;
    }

    if (event.key === "Enter" && !event.ctrlKey && !event.metaKey && !event.altKey) {
      const cursor = paneExplorer.focusedEntry;
      if (cursor?.kind === "directory") {
        event.preventDefault();
        onUserIntent();
        void paneExplorer.navigateTo(cursor.path);
      } else {
        event.preventDefault();
        onConfirm();
      }
      return;
    }

    if (event.key === "Backspace" && !event.ctrlKey && !event.metaKey && !event.altKey) {
      event.preventDefault();
      onUserIntent();
      void paneExplorer.goUp();
      return;
    }

    const entries = paneExplorer.displayEntries;
    const cursor = paneExplorer.focusedEntry;
    const move = resolveFileListMove(event, {
      viewMode: paneExplorer.viewMode,
      columns: gridColumns(paneExplorer.viewMode),
      count: entries.length,
      cursorIndex: cursor ? paneExplorer.cursorIndex : -1,
      listLayout: settingsStore.folderPeek ? "columns" : "rows",
      list: getListNavigation?.(),
      tiles: getTilesNavigation?.(),
      directory: cursor?.kind === "directory",
      yazi: settingsStore.yaziNavigation,
    });
    if (!move) return;
    event.preventDefault();
    onUserIntent();
    if (move.kind === "handled") return;
    if (move.kind === "parent") { void paneExplorer.goUp(); return; }
    if (move.kind === "open") {
      void paneExplorer.navigateTo(entries[move.index].path);
      return;
    }
    const entry = entries[move.index];
    if (move.selection === "preserve") {
      paneExplorer.focusEntry(entry, move.index);
      fileListScrollToEntry?.(entry);
    } else {
      paneExplorer.selectEntry(entry, { ctrlKey: false, shiftKey: !singleSelect && move.selection === "extend" }, move.index);
      onUserSelect(entry);
      fileListScrollToEntry?.(entry);
    }
  }
</script>

<svelte:window onkeydown={handleWindowKeydown} />

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<!-- svelte-ignore a11y_no_noninteractive_tabindex -->
<section
  bind:this={paneRef}
  class="explorer-pane picker-pane"
  data-region="pane"
  aria-label="file picker pane"
  tabindex="0"
  data-pane-id={paneId}
  oncontextmenu={(e) => e.preventDefault()}
>
  <NavigationBar explorer={paneExplorer} {paneId} alwaysShowAddressBar />
  <div
    class="pane-content"
    style:--inline-min="{inlineFloors.minimum}px"
    style:--miller-share={inlineFloors.millerShare}
    style:--miller-min="{MILLER_WIDTH.min}px"
  >
    {#if paneExplorer.millerLayers > 0}
      <MillerColumns explorer={paneExplorer} {paneId} {reserveInlineWidth} />
    {/if}
    <FileList
      explorer={paneExplorer}
      presentation={paneExplorer.fileViewPresentation}
      bind:scrollToEntry={fileListScrollToEntry}
      bind:getListNavigation
      bind:getTilesNavigation
      {onActivateFile}
      onUserSelect={(entry) => { onUserIntent(); onUserSelect(entry); }}
      {singleSelect}
      disableContextMenu
    />
  </div>
</section>

<style>
  .picker-pane {
    position: relative;
    display: flex;
    flex-direction: column;
    flex: 1;
    min-width: 0;
    min-height: 0;
    overflow: hidden;
    background: var(--layout-surface, var(--pane-surface));
    outline: none;
  }

  .pane-content {
    display: flex;
    flex: 1;
    min-height: 0;
    overflow: hidden;
    --main-reserve: min(96px, 50%);
  }

  .pane-content > :global(.file-list) {
    min-width: max(var(--main-reserve), min(240px, 50%, 100% - var(--inline-min, 0px)));
  }

  .pane-content > :global(.miller-columns) {
    min-width: min(var(--miller-min), (100% - var(--main-reserve)) * var(--miller-share, 1));
  }
</style>
