/**
 * A pane's open inline rename (#1960).
 *
 * Owned by one pane's explorer, never by the window: a window-wide rename
 * matched by path mounted an editor in every pane showing the folder,
 * including retained hidden tabs (#1173), and those copies cancelled each
 * other's session through blur and outside-pointer handlers.
 *
 * The request carries the draft, error and submission state, so they survive
 * the editor row unmounting and remounting. At most one mounted editor claims
 * the request; any other row listing the same path shows its plain name.
 *
 * Each opening is a fresh object, so a deferred completion closes only the
 * request that admitted it, never a newer one.
 */
import type { FileEntry } from "../domain/file";
import { displayName } from "../domain/wire-name";

export class RenameRequest {
  /** The box's text: display form of the name (#1592). */
  draft = $state("");
  error = $state<string | null>(null);
  submitting = $state(false);
  /** The mounted editor that owns this request, if any. */
  #editor = $state.raw<object | null>(null);
  /** Whether an editor already focused and selected the name; a remount
   *  restores focus without resetting the draft or selection. */
  primed = false;

  constructor(readonly entry: FileEntry) {
    this.draft = displayName(entry.name);
  }

  /** Whether `editor` may show the box: it owns the request, or nobody does yet. */
  admits(editor: object): boolean {
    return this.#editor === null || this.#editor === editor;
  }

  /** Claim the request for `editor` when unowned. Returns whether it owns it. */
  claim(editor: object): boolean {
    if (this.#editor === null) this.#editor = editor;
    return this.#editor === editor;
  }

  release(editor: object): void {
    if (this.#editor === editor) this.#editor = null;
  }
}

/**
 * Which listed occurrence of `path` is renamed: the cursor's when it lists
 * that path (a lineage merge can list a path twice, and F2 acts on the
 * cursor), else the first. -1 when the path is not listed.
 */
export function renameOccurrence(entries: readonly FileEntry[], path: string, cursorIndex: number): number {
  if (entries[cursorIndex]?.path === path) return cursorIndex;
  return entries.findIndex((entry) => entry.path === path);
}

export interface RenameListing {
  entries(): readonly FileEntry[];
  cursorIndex(): number;
}

export interface RenameRequestState {
  readonly current: RenameRequest | null;
  /** The listing index whose row owns the open request, or -1 (not listed:
   *  a Miller ancestor column, or no request). Views pin that row. */
  readonly index: number;
  open(entry: FileEntry): RenameRequest;
  /** Close `request` (default: the open one) only if it is still open. */
  close(request?: RenameRequest | null): void;
  /** Close the open request when its entry was listed in `before` and is not
   *  in `after`: it was deleted, filtered out or collapsed away. */
  closeIfUnlisted(before: readonly FileEntry[], after: readonly FileEntry[]): void;
}

export function createRenameRequestState(listing?: RenameListing): RenameRequestState {
  let current = $state.raw<RenameRequest | null>(null);
  const index = $derived(current && listing ? renameOccurrence(listing.entries(), current.entry.path, listing.cursorIndex()) : -1);
  return {
    get current() { return current; },
    get index() { return index; },
    open(entry) {
      current = new RenameRequest(entry);
      return current;
    },
    close(request = current) {
      if (request !== null && request === current) current = null;
    },
    closeIfUnlisted(before, after) {
      const path = current?.entry.path;
      if (path === undefined || before === after) return;
      if (before.some((entry) => entry.path === path) && !after.some((entry) => entry.path === path)) current = null;
    },
  };
}
