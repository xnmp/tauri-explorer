<!--
  FileList component - View mode dispatcher with shared interaction logic.
  Issue: tauri-explorer-iw0, tauri-explorer-x25, tauri-explorer-as45, tauri-explorer-1k9k, tauri-explorer-im3m, tauri-explorer-9djf.5
-->
<script lang="ts">
  import { loadView, loadedView, viewLoadFailed, viewRendererFor } from "./view-loaders.svelte";
  import { tick, onDestroy, untrack } from "svelte";
  import { settingsStore } from "$lib/state/settings.svelte";
  import { layoutStore } from "$lib/state/layout.svelte";
  import { setFileListFocusReturn } from "$lib/state/file-list-focus-context";
  import { createDeferredFocusRequest, type DeferredFocusRequest } from "$lib/state/deferred-focus";
  import { rowFocusRing } from "$lib/state/row-focus-ring";
  import type { ExplorerInstance } from "$lib/state/explorer.svelte";
  import { dropIntoDirectory } from "$lib/composables/use-dom-directory-drop";
  import { isPeekClaimed } from "$lib/composables/use-native-drop-target.svelte";
  import { useBackgroundDropFeedback } from "$lib/composables/use-drop-target.svelte";
  import { windowTabsManager } from "$lib/state/window-tabs.svelte";
  import { recentFilesStore } from "$lib/state/recent-files.svelte";
  import { frecencyStore } from "$lib/state/frecency.svelte";
  import { openFile, openImageWithSiblings } from "$lib/api/open";
  import { resolveActivation } from "$lib/api/activate";
  import { dragState } from "$lib/state/drag.svelte";
  import { useMarqueeSelection } from "$lib/composables/use-marquee-selection.svelte";
  import { useTypeAhead } from "$lib/composables/use-type-ahead.svelte";
  import { isImageFile } from "$lib/domain/file-types";
  import { parentDir, basename } from "$lib/domain/path";
  import { rectDimToCSS } from "$lib/domain/zoom";
  import { pastDragThreshold } from "$lib/domain/pointer-drag";
  import { marqueeLayerTransforms } from "$lib/domain/marquee-rect";
  import { useFileViewWidth } from "$lib/composables/use-file-view-width.svelte";
  import InlineNewFolder from "./InlineNewFolder.svelte";
  import PluginFileView from "./PluginFileView.svelte";
  import { fileViewRegistry } from "$lib/plugins/file-view-registry.svelte";
  import type { FileViewPresentation } from "$lib/state/file-view-presentation.svelte";
  import { getPaneIdContext } from "$lib/state/pane-context";
  import { showCaretlessDoubleClickNotice } from "$lib/state/folder-peek.svelte";
  import { entryIndicesForRows } from "$lib/domain/folder-peek-flat";
  import { toastStore } from "$lib/state/toast.svelte";
  import { getCommandShortcut } from "$lib/state/commands.svelte";
  import { clickSelectionEffect } from "$lib/domain/workspace-selection";
  import type { FileEntry } from "$lib/domain/file";
  import { isTrashPath, trashText } from "$lib/domain/trash-label";
  import { explainTrashedOpen } from "$lib/state/trash-provider";

  import type { ListNavigationSnapshot } from "$lib/domain/list-column-flow";
  import type { TileNavigationSnapshot } from "$lib/domain/tile-panel-navigation";
  import { rowOccurrenceIndex } from "$lib/domain/file-list-navigation";

  interface Props {
    explorer: ExplorerInstance;
    presentation: FileViewPresentation;
    getListNavigation?: () => ListNavigationSnapshot | null;
    /** Tiles spatial navigation while Folder Peek panels are open (#1241). */
    getTilesNavigation?: () => TileNavigationSnapshot | null;
    /** Scroll a selected entry into view; bound by ExplorerPane's keyboard navigation. */
    scrollToEntry?: (entry: FileEntry, focusVisible?: boolean) => void;
  }

  let { explorer, presentation, scrollToEntry = $bindable(), getListNavigation = $bindable(), getTilesNavigation = $bindable() }: Props = $props();

  const paneId = getPaneIdContext();
  // Start the renderer chunk as soon as the view is known, in parallel with the
  // directory listing; the view branches below render it once it is published.
  $effect.pre(() => {
    void loadView(viewRendererFor(explorer.viewMode, settingsStore.folderPeek));
  });
  // A plugin view replaces the listing only where it applies; elsewhere the
  // pane shows its built-in view while retaining the preference.
  const resolution = $derived(presentation.resolution);
  const holdingView = $derived(resolution.kind === "hold" || (resolution.kind === "builtin" && explorer.lineageHolding));
  const pluginView = $derived(paneId && resolution.kind === "plugin" ? fileViewRegistry.get(resolution.id) : null);

  // Drop target state for dropping files into current directory
  const listDropFeedback = useBackgroundDropFeedback();

  // Defer the loading spinner: a directory that lists in under 150ms shouldn't
  // flash a spinner. While loading but before the spinner shows, the list area
  // stays blank (the loading branch hides stale entries) rather than flickering.
  let showLoadingSpinner = $state(false);
  $effect(() => {
    if (!explorer.loading) {
      showLoadingSpinner = false;
      return;
    }
    const timer = setTimeout(() => (showLoadingSpinner = true), 150);
    return () => clearTimeout(timer);
  });

  // Content container ref
  let fileListRef = $state<HTMLElement | null>(null);
  let contentRef = $state<HTMLElement | null>(null);

  // Scroll-to-entry-index method, bound from whichever view is active
  // (Details/List/Tiles all virtualize and own their scroll container).
  let viewContainsIndex = $state<((index: number) => boolean) | undefined>();
  const cursorIndex = $derived(explorer.cursorIndex);
  let viewMembershipRevision = $state(0);
  const fallbackTabStop = $derived.by(() => {
    void viewMembershipRevision;
    const index = cursorIndex, contains = viewContainsIndex;
    // Child-owned derived state dies when a view is replaced. Subscribe to its
    // settled notifications, rather than retaining its reactive dependencies.
    return index >= 0 && !untrack(() => contains?.(index) ?? false);
  });
  let pendingFocus: DeferredFocusRequest | undefined;
  onDestroy(() => pendingFocus?.cancel());

  let viewNavigation = $state<(() => ListNavigationSnapshot) | undefined>();
  getListNavigation = () => {
    if (explorer.loading || explorer.error || explorer.driveGone || pluginView || holdingView || explorer.viewMode !== "list" || !settingsStore.folderPeek) return null;
    const snapshot = viewNavigation?.();
    return snapshot?.entries === explorer.displayEntries && snapshot.directory === explorer.currentPath ? snapshot : null;
  };

  let viewTilesNavigation = $state<(() => TileNavigationSnapshot | null) | undefined>();
  getTilesNavigation = () => {
    if (explorer.loading || explorer.error || explorer.driveGone || pluginView || holdingView || explorer.viewMode !== "tiles" || !settingsStore.folderPeek) return null;
    const snapshot = viewTilesNavigation?.();
    return snapshot?.entries === explorer.displayEntries && snapshot.directory === explorer.currentPath ? snapshot : null;
  };

  let viewScrollToIndex = $state<((index: number) => void) | undefined>();

  // An explicit navigation/focus reveal owns visibility until the user scrolls.
  // ResizeObserver delivery order differs between engines, so DOM membership
  // after a resize cannot establish whether the cursor was visible before it.
  let cursorReveal = $state<{ path: string; directory: string; mode: string } | null>(null);

  function retainCursorReveal(entry: FileEntry): void {
    if (cursorReveal?.path !== entry.path || cursorReveal.directory !== explorer.currentPath
      || cursorReveal.mode !== explorer.viewMode) {
      cursorReveal = { path: entry.path, directory: explorer.currentPath, mode: explorer.viewMode };
    }
  }

  function releaseCursorReveal(): void { cursorReveal = null; pendingFocus?.cancel(); }

  // Cached container rect for the duration of a marquee drag (avoids forced layout per mousemove)
  let cachedDragRect: DOMRect | null = null;
  // The band layers are sized to the container (CSS px, the band's own
  // coordinate space); their transforms scale that base down to the band.
  // Read the client box, not the bounding rect: `width/height: 100%` resolve
  // against the padding box, which excludes a scrollbar on `.content`.
  let marqueeBase = $state.raw({ width: 0, height: 0 });
  function setMarqueeBase(): void {
    if (!contentRef) return;
    marqueeBase = { width: contentRef.clientWidth, height: contentRef.clientHeight };
  }
  // Cached marquee indices to skip redundant selectByIndices calls when the covered items haven't changed
  let lastMarqueeIndices: number[] | null = null;

  let layoutProbe = $state<HTMLElement | null>(null);
  const viewWidth = useFileViewWidth({
    content: () => contentRef, probe: () => layoutProbe,
    onresize: (content) => { if (cachedDragRect) { cachedDragRect = content.getBoundingClientRect(); setMarqueeBase(); } },
  });
  const contentWidth = $derived(viewWidth.width);
  // Only views whose entries flow with the width reflow under a held reveal;
  // Details rows keep their full held width and hit area until it settles.
  const flowInset = $derived(!pluginView && (explorer.viewMode === "tiles" || explorer.viewMode === "list") ? viewWidth.inset : 0);

  $effect(() => {
    if (cursorReveal && (cursorReveal.directory !== explorer.currentPath
      || cursorReveal.mode !== explorer.viewMode)) cursorReveal = null;
  });

  // The virtual view reports settled geometry, including grid-column changes.
  // Its clientHeight observer may run after the outer container's observer.
  function handleViewportScroll(): void {
    viewMembershipRevision++;
    updateMarqueeSelection();
  }

  function handleViewLayoutChange(): void {
    viewMembershipRevision++;
    const reveal = cursorReveal;
    const entry = explorer.focusedEntry;
    if (!reveal || !entry || entry.path !== reveal.path
      || windowTabsManager.getActiveExplorer() !== explorer
      || explorer.currentPath !== reveal.directory || explorer.viewMode !== reveal.mode) return;
    const focus = document.activeElement;
    if (focus !== document.body && (!fileListRef?.contains(focus)
      || !focus?.matches('.entry-item, .virtual-viewport:is([role="grid"], [role="treegrid"], [role="tree"], [role="listbox"])'))) return;
    scrollToSelected(entry, rowFocusRing.shown); // restore-type focus keeps the last row's ring state (#1729)
  }

  // Marquee selection composable
  const marquee = useMarqueeSelection();

  // Selection consumers that load content (preview) wait for the drag to end.
  $effect(() => {
    if (!marquee.isDragging) return;
    explorer.beginSelectionGesture();
    return () => explorer.endSelectionGesture();
  });

  // Type-ahead selection composable
  const typeAhead = useTypeAhead(
    () => explorer.topLevelEntries,
    (entry) => {
      explorer.selectEntry(entry, {});
      scrollToSelected(entry);
    },
  );

  /** Share one focus request across navigation, type-ahead and inline editing. */
  function beginFocusRequest(isCurrent: () => boolean = () => true): DeferredFocusRequest {
    pendingFocus?.cancel();
    const path = explorer.currentPath;
    const mode = explorer.viewMode;
    const previousFocus = document.activeElement;
    const wasInside = !!previousFocus && !!fileListRef?.contains(previousFocus);
    const request = createDeferredFocusRequest(window, () =>
      !!fileListRef?.isConnected && windowTabsManager.getActiveExplorer() === explorer
      && explorer.currentPath === path && explorer.viewMode === mode
      && isCurrent()
      && (document.activeElement === previousFocus
        || (wasInside && !previousFocus?.isConnected && document.activeElement === document.body)),
    );
    pendingFocus = request;
    return request;
  }

  setFileListFocusReturn(() => {
    const editor = document.activeElement;
    if (!editor?.matches("input, textarea") || !fileListRef?.contains(editor)) return () => {};
    const request = beginFocusRequest();
    return (accepted) => {
      if (!accepted) {
        request.cancel();
        if (pendingFocus === request) pendingFocus = undefined;
        return;
      }
      void tick().then(() => {
        const current = request.consume();
        if (pendingFocus === request) pendingFocus = undefined;
        if (current && explorer.focusedEntry) scrollToSelected(explorer.focusedEntry);
      });
    };
  });

  /** `focusVisible` only for restore-type focus; keyboard navigation keeps the browser heuristic (#1729). */
  function scrollToSelected(entry: FileEntry, focusVisible?: boolean): void {
    // A repeated path (lineage peek) reveals the cursor's own occurrence.
    const index = entry === explorer.focusedEntry ? explorer.cursorIndex : explorer.displayEntries.indexOf(entry);
    if (index < 0) return;

    retainCursorReveal(entry);
    const request = beginFocusRequest(() => explorer.focusedEntry?.path === entry.path);
    viewScrollToIndex?.(index);
    void tick().then(() => {
      const element = contentRef?.querySelector<HTMLElement>(`.entry-item[data-index="${index}"]`);
      if (request.consume() && element?.dataset.path === entry.path) {
        element.focus(focusVisible === undefined ? { preventScroll: true } : { preventScroll: true, focusVisible });
      }
      if (pendingFocus === request) pendingFocus = undefined;
    });
  }

  // ExplorerPane owns window-level keyboard navigation, while this component
  // owns each view's virtual scroller. Expose the existing type-ahead seam so
  // keyboard jumps can reveal an entry that is not currently mounted.
  scrollToEntry = scrollToSelected;

  // ===================
  // Shared item callbacks (passed to view components)
  // ===================

  function handleFocusIn(event: FocusEvent): void {
    const target = event.target as HTMLElement;
    if (target.matches(".entry-item")) {
      rowFocusRing.record(target);
      const index = Number(target.dataset.index);
      const entry = explorer.displayEntries[index];
      if (entry?.path === target.dataset.path) explorer.focusEntry(entry, index);
    } else if (target.matches('.virtual-viewport:is([role="grid"], [role="treegrid"], [role="tree"], [role="listbox"])') && explorer.focusedEntry) {
      scrollToSelected(explorer.focusedEntry);
    } else {
      // Column controls and inline editors own their focus independently.
      cursorReveal = null;
    }
  }

  // A release past the shared drag threshold must not become a plain click.
  let pressPoint: { x: number; y: number } | null = null;
  function rememberPress(event: PointerEvent) {
    pressPoint = { x: event.clientX, y: event.clientY };
    releaseCursorReveal();
  }
  const endedDrag = (event: MouseEvent) => marquee.dragJustEnded
    || (pressPoint !== null && pastDragThreshold(pressPoint, { x: event.clientX, y: event.clientY }));

  function handleClick(entry: FileEntry, event: MouseEvent): void {
    const effect = clickSelectionEffect(event, paneId ?? "", windowTabsManager.activePaneId);
    retainCursorReveal(entry);
    explorer.selectEntry(entry, effect.selectionModifiers, rowOccurrenceIndex((event.currentTarget as Element).closest<HTMLElement>(".entry-item")?.dataset, entry.path));
    // Caret-less Folder Peek: the click also toggles (decided in the domain).
    void explorer.toggleOnRowClick(entry, event, endedDrag(event));
    // Windows/macOS pointer-drag acquisition prevents mousedown's default
    // action, so those engines do not focus the clicked gridcell themselves.
    // Keep DOM focus aligned with the cursor regardless of drag backend.
    // Script focus inherits :focus-visible from a keyboard-focused row, which
    // drew the full keyboard ring around clicked rows there (#1351).
    if (effect.focusPane) (event.currentTarget as HTMLElement | null)?.focus({ preventScroll: true, focusVisible: false });
  }

  async function handleDoubleClick(entry: FileEntry): Promise<void> {
    // Trashed items are not openable in place; Restore brings them back (#863).
    if (entry.trash) {
      explainTrashedOpen(entry);
      return;
    }
    // Caret-less peek owns this folder's clicks; Open is the way in (#1298).
    if (explorer.rowClickOwnsPeek(entry)) {
      showCaretlessDoubleClickNotice(getCommandShortcut("file.openSelected"));
      return;
    }
    // Follow Windows .lnk shortcuts to their target (no-op for other entries).
    const target = await resolveActivation(entry);
    if (target.kind === "directory") {
      explorer.navigateTo(target.path);
    } else {
      const asImage = isImageFile({ ...entry, kind: "file", name: target.name, path: target.path });
      const result = asImage
        ? await openImageWithSiblings(target.path)
        : await openFile(target.path);
      if (result.ok) {
        recentFilesStore.add(target.path, target.name, "file");
        // Opening a file marks its folder as actively worked-in for Recent ranking.
        frecencyStore.recordFileAction(target.path);
      } else {
        console.error("Failed to open file:", result.error);
      }
    }
  }

  // ===================
  // Background interaction handlers
  // ===================

  const inTrash = $derived(isTrashPath(explorer.currentPath));

  function handleBackgroundClick(event: MouseEvent): void {
    if (pluginView || holdingView) return;
    // Short-circuits like the condition it was: only a background click consumes a drag-end click.
    const background = marquee.isBackgroundClick(event.target as HTMLElement) && !marquee.isDragging;
    if (background && !marquee.consumeDragEndClick()) explorer.clearSelection();
  }

  function handleBackgroundContextMenu(event: MouseEvent): void {
    // File/folder items handle their own right-click (and stopPropagation),
    // so anything reaching here that isn't an entry is "background" — including
    // the empty-folder placeholder and the error state, which aren't in the
    // marquee background-class allowlist. Guard on entry-item so the directory
    // context menu still opens on empty folders.
    if ((event.target as HTMLElement).closest(".entry-item, [data-lineage-pending]")) return;
    event.preventDefault();
    explorer.clearSelection();
    explorer.openContextMenu(event.clientX, event.clientY);
  }

  function handleKeydown(event: KeyboardEvent): void {
    if (pluginView || holdingView || windowTabsManager.getActiveExplorer() !== explorer) return;
    if (!(event.target as Element | null)?.closest?.("[data-lineage-pending]")) typeAhead.handleKeydown(event);
  }

  // ===================
  // Marquee selection
  // ===================

  /** Header height for marquee clamping: measured from DOM for details view, 0 for list/tiles */
  function marqueeHeaderHeight(): number {
    if (explorer.viewMode !== "details") return 0;
    const header = contentRef?.querySelector(".column-headers");
    if (!header) return 32;
    return rectDimToCSS(header.getBoundingClientRect().height);
  }

  function handleMarqueeStart(event: MouseEvent): void {
    if (pluginView || holdingView) return;
    const rect = contentRef?.getBoundingClientRect();
    if (!rect) return;
    cachedDragRect = rect;
    setMarqueeBase();
    marquee.start(event, rect, marqueeHeaderHeight());
  }

  function handleMarqueeMove(event: MouseEvent): void {
    if (!cachedDragRect) return;
    marquee.move(event, cachedDragRect, marqueeHeaderHeight(), updateMarqueeSelection);
  }

  function handleMarqueeEnd(): void {
    if (marquee.isDragging) {
      updateMarqueeSelection();
    }
    marquee.end();
    cachedDragRect = null;
    lastMarqueeIndices = null;
  }

  function indicesEqual(a: number[], b: number[] | null): boolean {
    if (!b || a.length !== b.length) return false;
    for (let i = 0; i < a.length; i++) {
      if (a[i] !== b[i]) return false;
    }
    return true;
  }

  function updateMarqueeSelection(): void {
    if (!marquee.marqueeRect || !contentRef) return;

    let indices: number[];
    if (explorer.viewMode === "tiles") {
      // The VirtualList viewport is the actual scroller; item indices come from
      // data-index (only visible tiles are in the DOM under virtualization).
      indices = marquee.getSelectedIndicesFromDOM(contentRef, ".tile-item", contentRef.querySelector<HTMLElement>(".virtual-viewport"));
    } else if (explorer.viewMode === "list") {
      indices = marquee.getSelectedIndicesFromDOM(contentRef, ".list-item", contentRef.querySelector<HTMLElement>(".virtual-viewport"));
    } else {
      const scrollTop = contentRef.querySelector('.virtual-viewport')?.scrollTop ?? 0;
      indices = entryIndicesForRows(explorer.detailRows, marquee.getSelectedIndices(scrollTop, explorer.detailRows.rows.length, marqueeHeaderHeight()));
    }
    if (indicesEqual(indices, lastMarqueeIndices)) return;
    lastMarqueeIndices = indices;
    explorer.selectByIndices(indices, marquee.ctrlKeyHeld);
  }

  // ===================
  // Background drop handlers (dropping into current directory)
  // ===================

  function handleListDragOver(event: DragEvent): void {
    if (pluginView || holdingView) return;
    const crossWindow = dragState.readCrossWindow();
    if (!dragState.acceptsFileDrag(event.dataTransfer)) return;

    const target = event.target as HTMLElement;
    // Entries, List card surfaces and a drag's spring-loaded peek own their
    // drops (#1242); a pending lineage output takes none, and clears the highlight.
    if (target.closest("[data-lineage-pending]")) return listDropFeedback.set(false);
    if (target.closest(".entry-item, .peek-drop-target") || isPeekClaimed(event)) return;

    // Suppress highlight when all sources are already in this directory
    const dragData = dragState.current ?? crossWindow;
    if (dragData) {
      const paths = dragData.paths ?? [dragData.path];
      if (paths.every((p) => parentDir(p) === explorer.currentPath)) return;
    }

    event.preventDefault();
    if (event.dataTransfer) event.dataTransfer.dropEffect = "move";
    listDropFeedback.set(true);
  }

  function handleListDragLeave(event: DragEvent): void {
    const relatedTarget = event.relatedTarget as HTMLElement | null;
    if (relatedTarget && contentRef?.contains(relatedTarget)) return;
    listDropFeedback.set(false);
  }

  async function handleListDrop(event: DragEvent): Promise<void> {
    listDropFeedback.set(false);
    // A plugin view owns its surface; the host never turns a drop on it into a move.
    if (pluginView || holdingView) return;

    const target = event.target as HTMLElement;
    if (target.closest(".entry-item, .peek-drop-target, [data-lineage-pending]")) return;

    if (!event.dataTransfer) return;

    await dropIntoDirectory(event, explorer.currentPath, "listing-background", { onRefresh: () => windowTabsManager.refreshAllPanes() });
  }
</script>

<!-- Global mouse events for marquee -->
<svelte:window
  onmousemove={(e) => { handleMarqueeMove(e); }}
  onmouseup={() => { handleMarqueeEnd(); }}
  onblur={() => { if (marquee.isDragging) marquee.end({ commit: false }); }}
  onpointercancel={() => { if (marquee.isDragging) marquee.end({ commit: false }); }}
  ondragstart={() => { if (marquee.isDragging) marquee.end({ commit: false }); }}
/>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="file-list" data-region="file-list" data-view={explorer.viewMode} bind:this={fileListRef} onfocusin={handleFocusIn} onkeydown={handleKeydown} onclick={handleBackgroundClick} oncontextmenu={handleBackgroundContextMenu} tabindex="-1">
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div
    class="content"
    class:drop-target={listDropFeedback.active}
    class:marquee-active={marquee.isDragging}
    data-current-path={explorer.currentPath}
    style:--virtual-content-inset-end="{flowInset}px"
    bind:this={contentRef}
    onwheelcapture={releaseCursorReveal}
    ontouchstartcapture={releaseCursorReveal}
    onpointerdowncapture={rememberPress}
    onmousedown={handleMarqueeStart}
    ondragover={handleListDragOver}
    ondragleave={handleListDragLeave}
    ondrop={handleListDrop}
  >
    <div class="layout-probe" bind:this={layoutProbe} aria-hidden="true"></div>
    {#if explorer.driveGone}
      <div class="status drive-gone-state">
        <svg width="48" height="48" viewBox="0 0 48 48" fill="none">
          <rect x="6" y="14" width="36" height="20" rx="3" stroke="currentColor" stroke-width="2" opacity="0.4"/>
          <circle cx="34" cy="24" r="2" fill="currentColor"/>
          <path d="M10 8L38 40" stroke="currentColor" stroke-width="2.5" stroke-linecap="round"/>
        </svg>
        <span class="error-title">Removable drive removed</span>
        <span class="error-message">This drive was removed or ejected. Reconnect it, or navigate elsewhere.</span>
        <button class="go-up-button" onclick={() => explorer.goBack()}>
          <svg width="14" height="14" viewBox="0 0 16 16" fill="none">
            <path d="M10 3L5 8L10 13" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>
          </svg>
          Go back
        </button>
      </div>
    {:else if holdingView && !explorer.error}
      <!-- Neutral background only while eligibility is unresolved. -->
    {:else if pluginView && paneId && !explorer.error}
      {#key pluginView.id}
        <PluginFileView {explorer} {paneId} view={pluginView} onopen={handleDoubleClick} />
      {/key}
    {:else if explorer.loading}
      {#if showLoadingSpinner}
        <div class="status">
          <div class="spinner"></div>
          <span>Loading...</span>
        </div>
      {/if}
    {:else if explorer.error}
      <div class="status error-state">
        <svg width="48" height="48" viewBox="0 0 48 48" fill="none">
          <circle cx="24" cy="24" r="20" stroke="currentColor" stroke-width="2" opacity="0.3"/>
          <path d="M24 16V26M24 32V30" stroke="currentColor" stroke-width="2.5" stroke-linecap="round"/>
        </svg>
        <span class="error-title">Unable to access folder</span>
        <span class="error-message">{explorer.error}</span>
      </div>

    {:else if explorer.displayEntries.length === 0 && !explorer.isCreatingFolder && explorer.detailRows.rows.length === 0}
      <div class="status empty-state">
        <svg width="48" height="48" viewBox="0 0 48 48" fill="none">
          <path d="M8 16C8 13.7909 9.79086 12 12 12H19.1716C19.702 12 20.2107 12.2107 20.5858 12.5858L23 15H36C38.2091 15 40 16.7909 40 19V34C40 36.2091 38.2091 38 36 38H12C9.79086 38 8 36.2091 8 34V16Z" stroke="currentColor" stroke-width="2" opacity="0.3"/>
          <path d="M20 27H28" stroke="currentColor" stroke-width="2" stroke-linecap="round" opacity="0.5"/>
        </svg>
        <span>{inTrash ? trashText("The Trash is empty") : "This folder is empty"}</span>
        <button class="go-up-button" onclick={() => explorer.goBack()}>
          <svg width="14" height="14" viewBox="0 0 16 16" fill="none">
            <path d="M10 3L5 8L10 13" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>
          </svg>
          Go back
        </button>
      </div>
    {:else if explorer.displayEntries.length === 0 && explorer.isCreatingFolder && explorer.detailRows.rows.length === 1 && !(explorer.viewMode === "list" && settingsStore.folderPeek)}
      <div class="empty-create-folder">
        <InlineNewFolder {explorer} variant="details" />
      </div>
    {:else if explorer.viewMode === "details"}
      <!-- Every renderer loads on demand (view-loaders) to keep the startup graph bounded. -->
      {@const DetailsView = loadedView("details")}
      {#if DetailsView}
        <DetailsView
          {explorer}
          onitemclick={handleClick}
          onitemdblclick={handleDoubleClick}
          onviewportscroll={handleViewportScroll}
          onlayoutchange={() => { updateMarqueeSelection(); handleViewLayoutChange(); }}
          {fallbackTabStop}
          bind:containsIndex={viewContainsIndex}
          bind:scrollToIndex={viewScrollToIndex}
        />
      {:else if viewLoadFailed("details")}
        <div class="status error-state">Unable to load Details view</div>
      {/if}
    {:else if explorer.viewMode === "list" && settingsStore.folderPeek}
      {@const ListColumnsView = loadedView("list-columns")}
      {#if ListColumnsView}
        <!-- Row thumbnails and compact density change the slot height: remount (#1465, #1878). -->{#key layoutStore.listRowHeight}<ListColumnsView
          {explorer}
          bind:getNavigation={viewNavigation}
          onitemclick={handleClick}
          onitemdblclick={handleDoubleClick}
          onviewportscroll={handleViewportScroll}
          onlayoutchange={() => { updateMarqueeSelection(); handleViewLayoutChange(); }}
          {fallbackTabStop}
          bind:containsIndex={viewContainsIndex}
          bind:scrollToIndex={viewScrollToIndex}
        />{/key}
      {:else if viewLoadFailed("list-columns")}
        <div class="status error-state">Unable to load List view</div>
      {/if}
    {:else if explorer.viewMode === "list"}
      <!-- Classic row-major List (Folder Peek off). -->
      {@const ListView = loadedView("list")}
      {#if ListView}
        <ListView
          {explorer}
          {contentWidth}
          onitemclick={handleClick}
          onitemdblclick={handleDoubleClick}
          onviewportscroll={handleViewportScroll}
          onlayoutchange={() => { updateMarqueeSelection(); handleViewLayoutChange(); }}
          {fallbackTabStop}
          bind:containsIndex={viewContainsIndex}
          bind:scrollToIndex={viewScrollToIndex}
        />
      {:else if viewLoadFailed("list")}
        <div class="status error-state">Unable to load List view</div>
      {/if}
    {:else if settingsStore.folderPeek}
      <!-- Tiles with Folder Peek: panels in bands (#1241). -->
      {@const TilePanelsView = loadedView("tiles-panels")}
      {#if TilePanelsView}
        <TilePanelsView
          {explorer}
          {contentWidth}
          bind:getNavigation={viewTilesNavigation}
          onitemclick={handleClick}
          onitemdblclick={handleDoubleClick}
          onviewportscroll={handleViewportScroll}
          onlayoutchange={() => { updateMarqueeSelection(); handleViewLayoutChange(); }}
          {fallbackTabStop}
          bind:containsIndex={viewContainsIndex}
          bind:scrollToIndex={viewScrollToIndex}
        />
      {:else if viewLoadFailed("tiles-panels")}
        <div class="status error-state">Unable to load Tiles view</div>
      {/if}
    {:else}
      {@const TilesView = loadedView("tiles")}
      {#if TilesView}
        <TilesView
          {explorer}
          {contentWidth}
          onitemclick={handleClick}
          onitemdblclick={handleDoubleClick}
          onviewportscroll={handleViewportScroll}
          onlayoutchange={() => { updateMarqueeSelection(); handleViewLayoutChange(); }}
          {fallbackTabStop}
          bind:containsIndex={viewContainsIndex}
          bind:scrollToIndex={viewScrollToIndex}
        />
      {:else if viewLoadFailed("tiles")}
        <div class="status error-state">Unable to load Tiles view</div>
      {/if}
    {/if}

    <!-- Marquee selection rectangle. Five fixed-size layers moved and scaled
         by transform only: resizing one element's width/height each frame
         repainted its layer over every image tile beneath it (#1051). -->
    {#if marquee.isDragging && marquee.marqueeRect}
      {@const band = marqueeLayerTransforms(marquee.marqueeRect, marqueeBase)}
      <div class="marquee-rect" style:transform={band.fill}></div>
      <div class="marquee-edge horizontal" style:transform={band.top}></div>
      <div class="marquee-edge horizontal" style:transform={band.bottom}></div>
      <div class="marquee-edge vertical" style:transform={band.left}></div>
      <div class="marquee-edge vertical" style:transform={band.right}></div>
    {/if}
  </div>
</div>

<style>
  .file-list {
    display: flex;
    flex-direction: column;
    flex: 1;
    overflow: hidden;
    position: relative;
  }

  /* Explicit selected intersections outrank renderer selection chrome even
     when an optional view's stylesheet arrives after this one. */
  .file-list :global(.entry-item:focus-visible),
  .file-list :global(.entry-item.selected:focus-visible) {
    outline: 2px solid var(--focus-stroke-outer);
    outline-offset: -2px;
    /* Selected rows have a 3px accent edge. The inset outline covers only
       2px, so make the remaining strip contiguous with the focus indicator. */
    border-left-color: var(--focus-stroke-outer);
  }

  .file-list :global(.tile-item:focus-visible),
  .file-list :global(.tile-item.selected:focus-visible) {
    /* Tiles put the selected indicator on their 3px bottom edge. */
    border-bottom-color: var(--focus-stroke-outer);
  }

  .file-list:focus {
    outline: none;
  }

  .content {
    display: flex;
    flex-direction: column;
    flex: 1;
    overflow: auto;
    position: relative;
    background: transparent;
    transition: background var(--transition-fast), box-shadow var(--transition-fast);
  }

  /* Measures the view's layout width; excludes a held reveal's width (#1718). */
  .layout-probe { position: absolute; top: 0; left: 0; right: var(--pane-content-hold-x, 0px); height: 0; visibility: hidden; pointer-events: none; }

  .content.drop-target {
    background: rgba(0, 120, 212, 0.08);
    box-shadow: inset 0 0 0 2px var(--accent);
  }

  /* During a marquee drag the pointer only drives the band: entries are not
     hit-tested on every move and take no hover highlight under it (#1169). */
  .content.marquee-active :global(.entry-item) {
    pointer-events: none;
  }

  /* Marquee selection rectangle: compositor-only layers. Their intrinsic
     size is the container's and never changes during a drag; `transform`
     carries the band geometry (#1051). The fill's bounding box is still the
     band, so test probes keep reading it. */
  .marquee-rect,
  .marquee-edge {
    position: absolute;
    left: 0;
    top: 0;
    transform-origin: 0 0;
    pointer-events: none;
    z-index: 10;
    will-change: transform;
  }

  .marquee-rect {
    width: 100%;
    height: 100%;
    background: color-mix(in srgb, var(--accent) 15%, transparent);
  }

  .marquee-edge {
    background: var(--accent);
  }

  .marquee-edge.horizontal {
    width: 100%;
    height: 1px;
  }

  .marquee-edge.vertical {
    width: 1px;
    height: 100%;
  }

  /* Status states */
  .status {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: var(--spacing-md);
    padding: var(--spacing-xl) * 2;
    text-align: center;
    color: var(--text-secondary);
    font-size: var(--font-size-body);
    flex: 1;
  }

  .empty-state,
  .error-state,
  .drive-gone-state {
    animation: fadeIn 300ms cubic-bezier(0, 0, 0, 1);
  }

  .drive-gone-state {
    color: var(--system-caution-text, var(--system-caution, var(--system-critical)));
  }

  @keyframes fadeIn {
    from { opacity: 0; transform: scale(0.95); }
    to { opacity: 1; transform: scale(1); }
  }

  .error-state {
    color: var(--system-critical-text, var(--system-critical));
  }

  .error-title {
    font-weight: 500;
    color: var(--text-primary);
  }

  .error-message {
    font-size: var(--font-size-caption);
    color: var(--text-secondary);
    max-width: 300px;
  }

  /* Loading spinner */
  .spinner {
    width: 24px;
    height: 24px;
    border: 2px solid var(--divider);
    border-top-color: var(--accent);
    border-radius: 50%;
    animation: spin 800ms linear infinite;
  }

  @keyframes spin {
    to { transform: rotate(360deg); }
  }

  .empty-create-folder {
    flex: 1;
    overflow: auto;
  }

  .go-up-button {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    margin-top: 8px;
    padding: 6px 14px;
    border: 1px solid var(--control-stroke);
    border-radius: var(--radius-md);
    background: var(--control-fill);
    color: var(--text-primary);
    font-family: inherit;
    font-size: 13px;
    cursor: pointer;
    transition: background var(--transition-fast);
  }

  .go-up-button:hover {
    background: var(--subtle-fill-secondary);
  }
</style>
