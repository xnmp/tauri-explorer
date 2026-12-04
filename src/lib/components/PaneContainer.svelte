<!--
  PaneContainer component - hosts the active tab's content: an explorer
  tab renders its pane layout tree (#228); a git graph tab renders the
  graph view. The tab strip itself lives in the title bar (#229).
  Issue: tauri-explorer-auj, tauri-explorer-ldfx (window-level tabs), #228
-->
<script lang="ts">
  import { untrack } from "svelte";
  import { windowTabsManager } from "$lib/state/window-tabs.svelte";
  import { layoutStore } from "$lib/state/layout.svelte";
  import { usePaneDividers } from "$lib/composables/use-pane-dividers.svelte";
  import PaneLayoutView from "./PaneLayoutView.svelte";

  // The git graph is no longer a tab kind — panes render it themselves
  // when their gitGraph flag is set (#272).
  const multiPane = $derived(windowTabsManager.dualPaneEnabled);
  // Preserve fractional CSS pixels under root zoom (#975): integer client
  // dimensions round, and the measured geometry must match the CSS canvas.
  let contentRect = $state<DOMRectReadOnly>();
  const width = $derived(contentRect?.width ?? 0);
  const height = $derived(contentRect?.height ?? 0);
  const instance = $derived(windowTabsManager.activeTabInstance);
  const geometry = $derived(windowTabsManager.paneViewport.geometry);
  const minima = $derived(windowTabsManager.paneViewport.minima);
  const gap = $derived(layoutStore.paneDividerSize);
  const dividers = usePaneDividers({ geometry: () => geometry, begin: windowTabsManager.beginSplitResize });
  $effect(() => {
    const measuredWidth = width, measuredHeight = height;
    untrack(dividers.cancel);
    // Geometry feeds directional focus, dwindle and divider input; the canvas
    // itself is sized by CSS, so this deferral never shows a stale frame (#1061).
    // Commit outside ResizeObserver delivery so WebKit can finish the current layout.
    const frame = requestAnimationFrame(() => {
      windowTabsManager.paneViewport.measure(measuredWidth, measuredHeight);
    });
    return () => cancelAnimationFrame(frame);
  });
  $effect(() => {
    instance;
    const activePaneId = windowTabsManager.activePaneId;
    untrack(dividers.cancel);
    // Retained DOM must not keep an obsolete input owner. In particular, a
    // launcher opened after splitting must not capture the original row and
    // reactivate its pane on close (#1703). Pane focus remains manager state;
    // clearing stale DOM focus does not force focus into the new pane.
    const focused = document.activeElement;
    const owner = focused?.closest<HTMLElement>(".explorer-pane");
    if (focused instanceof HTMLElement && (focused.closest(".pane-tree.retained")
      || (owner && owner.dataset.paneId !== activePaneId))) focused.blur();
  });
  $effect(() => { geometry; dividers.reconcile(); });
</script>

<svelte:window onblur={dividers.cancel} />

<div class="pane-container" data-region="panes" data-split={multiPane || undefined} class:multi-pane={multiPane}
  bind:contentRect
  style:--pane-divider-size={`${gap}px`}>
  <!-- Recently active tabs stay mounted but hidden, so switching back only
       toggles visibility instead of rebuilding the tree (#1173). Keyed by mount
       identity: a restored tab may reuse its saved ID, and its old DOM/gestures
       still retire. -->
  {#each windowTabsManager.retainedTabs as tab (windowTabsManager.tabInstance(tab))}
    {@const shown = windowTabsManager.tabInstance(tab) === instance}
    <!-- CSS fills the viewport in the same layout pass that changes it, so
         panes never paint at a stale size (#1061). Panes shrink to fit it:
         the workspace never scrolls (#2005). -->
    <div class="pane-tree" class:retained={!shown} inert={!shown}>
      <PaneLayoutView node={tab.layout} geometry={shown ? geometry : undefined}
        minima={shown ? minima : undefined} {dividers} {shown} />
    </div>
  {/each}
</div>

<style>
  .pane-container {
    position: relative;
    display: flex;
    flex-direction: column;
    flex: 1;
    /* Not a scroll container: panes always fit (#2005). Clip, not hidden, so
       focus cannot scroll it either; a layout whose split panes cast shadows
       past the container lets it overflow (layouts/floating-islands.css). */
    overflow: clip;
    min-width: 0;
    min-height: 0;
    gap: 0;
    /* Layout-theme variables (#1306); unset, they keep the Default chrome. */
    border-radius: var(--layout-radius, 0px);
    border: var(--layout-border, none);
    box-shadow: var(--layout-shadow, none);
  }

  /* Fill the container (stretched across, grown along). A zero basis keeps
     tall listings from sizing the canvas by their content. */
  .pane-tree {
    display: flex;
    flex: 1 0 0;
    min-width: 0;
    min-height: 0;
  }

  /* A retained tab keeps its layout, scroll offsets and row DOM under the
     visible one; content-visibility lets the engine skip its rendering. */
  .pane-tree.retained {
    position: absolute;
    inset: 0;
    visibility: hidden;
    content-visibility: hidden;
    pointer-events: none;
  }

</style>
