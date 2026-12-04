/**
 * Per-pane Rust `PaneModel` delta-sync controller (#2007).
 *
 * Receives sub-8 KiB `PaneChannelEvent` pushes from `src-tauri/src/files/pane_sessions.rs`:
 * - `delta` (strictly contiguous `rev === current + 1`): applies added/removed/updated
 *   entries in-place while preserving exact object reference identity for unchanged rows,
 *   and reconciles selection.
 * - `invalidate`, skipped delta revisions (`rev > current + 1`), or suppressed deltas
 *   (`!host.allowDelta(path)`): delegates to `requestReconcile` so no change is silently lost.
 */
import { reconcileDirectorySelection } from "$lib/domain/directory-reconciliation";
import {
  applyPaneDelta,
  isPaneDeltaGap,
  shouldAcceptPaneDelta,
  type PaneChannelEvent,
} from "$lib/domain/pane-delta";
import type { FileEntry } from "$lib/domain/file";
import type { ExplorerCoreState } from "./types";

export interface PaneDeltaSyncHost {
  readonly coreState: ExplorerCoreState;
  allowDelta(path: string): boolean;
  setSelection(next: Iterable<string>): void;
  ownsPath?(entryPath: string, directory: string): boolean;
  published?(path: string, entries: readonly FileEntry[]): void;
  requestReconcile(path: string): void;
}

export interface PaneDeltaSync {
  reset(path: string, revision: number): void;
  handleEvent(event: PaneChannelEvent): boolean;
  readonly revision: number;
}

export function createPaneDeltaSync(host: PaneDeltaSyncHost): PaneDeltaSync {
  let trackedPath = "";
  let currentRevision = 0;

  function reset(path: string, revision: number): void {
    trackedPath = path;
    currentRevision = revision;
  }

  function handleEvent(event: PaneChannelEvent): boolean {
    const activePath = host.coreState.currentPath;
    if (activePath !== trackedPath || event.path !== activePath) {
      return false;
    }

    if (isPaneDeltaGap(activePath, currentRevision, event)) {
      currentRevision = event.revision;
      host.requestReconcile(event.path);
      return true;
    }

    if (!shouldAcceptPaneDelta(activePath, currentRevision, event)) {
      return false;
    }

    if (!host.allowDelta(event.path)) {
      // Do not silently drop a valid transition while suppressed (e.g. mid-navigation);
      // advance revision and schedule full reconcile when permitted.
      currentRevision = event.revision;
      host.requestReconcile(event.path);
      return false;
    }

    currentRevision = event.revision;

    if (event.kind === "invalidate") {
      host.requestReconcile(event.path);
      return true;
    }

    const current = host.coreState.entries;
    const next = applyPaneDelta(current, event);
    if (next === current) return false;

    const owns = (path: string) => host.ownsPath?.(path, event.path) ?? true;
    const prevSel = {
      selectedPaths: new Set([...host.coreState.selectedPaths].filter(owns)),
      cursorPath:
        host.coreState.cursorPath && owns(host.coreState.cursorPath)
          ? host.coreState.cursorPath
          : null,
      anchorPath:
        host.coreState.selectionAnchorPath && owns(host.coreState.selectionAnchorPath)
          ? host.coreState.selectionAnchorPath
          : null,
    };
    const reconciled = reconcileDirectorySelection(next, prevSel, prevSel);
    const mergedSelection = new Set([...host.coreState.selectedPaths].filter((p) => !owns(p)));
    for (const p of reconciled.selectedPaths) mergedSelection.add(p);

    host.coreState.entries = next;
    host.setSelection(mergedSelection);
    if (!host.coreState.cursorPath || owns(host.coreState.cursorPath)) {
      host.coreState.cursorPath = reconciled.cursorPath;
    }
    if (!host.coreState.selectionAnchorPath || owns(host.coreState.selectionAnchorPath)) {
      host.coreState.selectionAnchorPath = reconciled.anchorPath;
    }
    host.published?.(event.path, next);
    if (reconciled.needsRefresh) host.requestReconcile(event.path);
    return true;
  }

  return {
    reset,
    handleEvent,
    get revision() {
      return currentRevision;
    },
  };
}
