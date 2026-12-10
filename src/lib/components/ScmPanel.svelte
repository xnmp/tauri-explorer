<!--
  ScmPanel - Independent source control panel.
  Issue: feat/git-scm-own-panel (#96)

  Renders the SCM sidebar view as a standalone panel between
  the sidebar and the pane container. Toggled via Ctrl+Shift+G.
-->
<script lang="ts">
  import { untrack } from "svelte";
  import { useInlinePanelWidth } from "$lib/composables/use-inline-panel-width.svelte";
  import { SCM_PANEL_WIDTH } from "$lib/domain/inline-panels";
  import type { ReserveInlineWidth } from "$lib/state/pane-viewport.svelte";
  import ResizeHandle from "./ResizeHandle.svelte";
  import ScmSidebarView from "./ScmSidebarView.svelte";
  import { usePersistedPanelWidth } from "$lib/composables/use-panel-resize.svelte";

  const panelId = $props.id();

  interface Props {
    reserveInlineWidth?: ReserveInlineWidth;
    /** When true, render with floating-island chrome (radius/stroke/glow) for
     *  use as a standalone island surface. Default false: the panel is an
     *  integrated section of the explorer pane and renders docked & flat, like
     *  the miller-columns bar — no elevation/overlay chrome even under vibrancy
     *  (#434). Presentation is a layout decision, not a blanket theme rule. */
    island?: boolean;
  }

  let { island = false, reserveInlineWidth }: Props = $props();

  const resize = usePersistedPanelWidth("explorer-scm-panel-width", SCM_PANEL_WIDTH);
  useInlinePanelWidth(untrack(() => reserveInlineWidth), () => resize.value);
</script>

<div
  id={panelId} class="scm-panel"
  data-region="scm"
  data-island={island || undefined}
  class:island
  class:resizing={resize.isResizing}
  style="width: {resize.value}px"
>
  <ScmSidebarView />
  <ResizeHandle {resize} label="Resize source control panel" controls={panelId} edge="right" inset />
</div>

<style>
  .scm-panel {
    position: relative;
    display: flex;
    flex-direction: column;
    /* Its width is a preference: in a narrow pane it shrinks, down to the
       minimum ExplorerPane gives it (domain/inline-panels.ts, #2005). */
    flex-shrink: 1;
    overflow: hidden;
    border-right: 1px solid var(--divider);
    /* Under a window material it is the pane's surface (#1789). */
    background: var(--scm-panel-surface, var(--background-card));
  }

  .scm-panel.resizing {
    user-select: none;
  }

  .scm-panel :global(.sidebar-view) {
    flex: 1;
    min-height: 0;
  }

</style>
