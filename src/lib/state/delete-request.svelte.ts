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
