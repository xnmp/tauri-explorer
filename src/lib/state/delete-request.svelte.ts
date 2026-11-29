/**
 * A pane's pending delete confirmation (#1956).
 *
 * Owned by one pane's explorer, never by the window: every mounted pane —
 * including retained hidden tabs (#1173) — renders its own DeleteDialog, so a
 * window-wide flag opened a copy in every pane and the one that won input
 * ownership could sit in an invisible tab, soft-locking all shortcuts.
 *
 * Each opening is a fresh object, so a deferred completion closes only the
 * request that admitted it, never a newer one.
 */
import type { FileEntry } from "../domain/file";
import { operationRoots } from "../domain/file-operation-selection";
import { isWindows } from "../domain/platform";

export interface DeleteRequest {
  readonly entries: readonly FileEntry[];
  readonly permanent: boolean;
}

export interface DeleteRequestState {
  readonly current: DeleteRequest | null;
  open(entries: readonly FileEntry[], permanent?: boolean): DeleteRequest;
  /** Close `request` (default: the open one) only if it is still open. */
  close(request?: DeleteRequest | null): void;
}

export function createDeleteRequestState(): DeleteRequestState {
  let current = $state.raw<DeleteRequest | null>(null);
  return {
    get current() { return current; },
    open(entries, permanent = false) {
      current = { entries: [...entries], permanent };
      return current;
    },
    close(request = current) {
      if (request !== null && request === current) current = null;
    },
  };
}

export interface PaneDeleteDependencies {
  /** The pane's listed entries, for collapsing a selection to its roots. */
  displayEntries(): readonly FileEntry[];
  confirmDelete(entries: readonly FileEntry[], permanent: boolean): Promise<string | null>;
  /** The "confirm before delete" setting. */
  confirmBeforeDelete(): boolean;
  reportError(message: string): void;
}

/** A pane's Delete / Shift+Delete entry points: ask on its own request, or delete directly. */
export function createPaneDelete(request: DeleteRequestState, deps: PaneDeleteDependencies) {
  function roots(entries: FileEntry | readonly FileEntry[]): readonly FileEntry[] {
    const reduced = operationRoots(Array.isArray(entries) ? entries : [entries as FileEntry], isWindows, deps.displayEntries());
    if (!reduced.ok) { deps.reportError(reduced.error); return []; }
    return reduced.entries;
  }
  return {
    async start(entries: FileEntry | readonly FileEntry[]): Promise<void> {
      const admitted = roots(entries);
      if (admitted.length === 0) return;
      // Trash items can only be removed permanently, so they always ask (#1216).
      if (admitted.some((entry) => entry.trash)) { request.open(admitted, true); return; }
      if (deps.confirmBeforeDelete()) { request.open(admitted); return; }
      const error = await deps.confirmDelete(admitted, false);
      if (error) deps.reportError(`Delete failed: ${error}`);
    },
    /** Permanent delete always asks. */
    startPermanent(entries: FileEntry | readonly FileEntry[]): void {
      const admitted = roots(entries);
      if (admitted.length > 0) request.open(admitted, true);
    },
  };
}
