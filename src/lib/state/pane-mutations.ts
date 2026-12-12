/**
 * Per-pane file mutations: create / rename / delete / symlink / archive.
 * Extracted from explorer.svelte.ts.
 *
 * Filesystem success publishes durable effects independently of the initiating
 * pane. View updates borrow that pane's navigation/lifetime, and dialog closes
 * borrow the exact editor opening that admitted the operation.
 */

import { operationRoots } from "$lib/domain/file-operation-selection";
import { isWindows } from "$lib/domain/platform";
import { TRASH_PATH } from "$lib/domain/virtual-path";
import { symlinkName } from "$lib/domain/symlink";
import { createDirectory, createEmptyFile, renameEntry as apiRenameEntry, deleteEntries, createSymlink as apiCreateSymlink } from "$lib/api/files";
import { extractArchive as apiExtractArchive, compressToZip as apiCompressToZip, cancelCompress as apiCancelCompress, cancelExtract as apiCancelExtract, type ZipProgressEvent } from "$lib/api/archive";
import { type ApiResult } from "$lib/api/common";
import { operationsManager } from "./operations.svelte";
import type { FileEntry, FileMutationReceipt } from "$lib/domain/file";
import { affectedBatchPaths, fileBatchError } from "$lib/domain/file-batch-outcome";
import type { ExplorerCoreState } from "./types";
import { broadcastFileChange } from "./file-events";
import { clipboardStore } from "./clipboard.svelte";
import type { DeleteRequestState } from "./delete-request.svelte";
import type { RenameRequest, RenameRequestState } from "./rename-request.svelte";
import { frecencyStore } from "./frecency.svelte";
import { forgetOpenHistory, moveOpenHistory } from "./open-history-access.svelte";
import { toastStore } from "./toast.svelte";
import { renameThumbnailCache } from "$lib/state/thumbnail-cache";
import { basename, joinPath, isInsideDir, parentDir, nativeParentDir } from "$lib/domain/path";

export interface PaneMutationContext {
  coreState: ExplorerCoreState;
  /** Replace the selection via the store's in-place SvelteSet mutation —
   *  never reassign `coreState.selectedPaths` (kills granular reactivity). */
  setSelection: (next: Iterable<string>) => void;
  capture: () => { path: string; current: () => boolean; selectionCurrent: () => boolean };
  alive: () => boolean;
  navigateTo: (path: string) => Promise<unknown>;
  refreshSilent: () => void;
  operationEntries?: () => readonly FileEntry[];
  captureDirectory?: (parent: string) => { publish(transform: (entries: readonly FileEntry[]) => readonly FileEntry[]): void };
  /** Re-list one directory now (the pane's own folder or a peek) when a
   * reply carries no receipt entry to publish. Defaults to `refreshSilent`. */
  refreshDirectory?: (parent: string) => void;
  /** Paths that no longer exist; one call per batch (O(n), not O(n²)). */
  removed?: (paths: readonly string[]) => void;
  /** This pane's delete confirmation (#1956); absent in headless callers. */
  deleteRequest?: DeleteRequestState;
  /** This pane's inline rename (#1960); absent in headless callers. */
  renameRequest?: RenameRequestState;
}

export function createPaneMutations(ctx: PaneMutationContext) {
  const { coreState } = ctx;
  const captureDirectory = ctx.captureDirectory ?? ((_parent: string) => ({ publish: (transform: (entries: readonly FileEntry[]) => readonly FileEntry[]) => { coreState.entries = transform(coreState.entries); } }));

  /** Leave the current directory if it was (inside) one of `deletedPaths`. */
  async function navigateAwayIfNeeded(deletedPaths: Set<string>): Promise<void> {
    if (!ctx.alive()) return;
    let destination = coreState.currentPath;
    while ([...deletedPaths].some((path) => isInsideDir(destination, path))) {
      const parent = parentDir(destination);
      if (parent === destination || !parent) return;
      destination = parent;
    }
    if (destination !== coreState.currentPath) await ctx.navigateTo(destination);
  }

  async function createEntry(
    name: string,
    create: (path: string, name: string) => Promise<ApiResult<FileMutationReceipt>>,
  ): Promise<string | null> {
    const origin = ctx.capture();
    if (!origin.current()) return "Pane is closed";
    if (!origin.path) return "No current directory";
    const result = await create(origin.path, name);
    if (!result.ok) return result.error;
    if (result.warning) toastStore.error(result.warning);

    const { path, entry } = result.data;
    if (origin.current()) {
      if (entry) {
        // The watcher may have observed the new entry before the IPC reply.
        coreState.entries = [...coreState.entries.filter((candidate) => candidate.path !== path), entry];
      } else {
        ctx.refreshSilent();
      }
      if (origin.selectionCurrent()) {
        ctx.setSelection([path]);
        coreState.selectionAnchorPath = path;
        coreState.cursorPath = path;
      }
    }
    broadcastFileChange([parentDir(path)]);
    return null;
  }

  const createFolder = (name: string) => createEntry(name, createDirectory);
  const createFile = (name: string) => createEntry(name, createEmptyFile);

  /** Rename `request`'s entry (default: the pane's open rename) and close
   *  that exact request, never a newer one opened meanwhile. */
  async function rename(newName: string, request: RenameRequest | null = ctx.renameRequest?.current ?? null): Promise<string | null> {
    const origin = ctx.capture();
    if (!origin.current()) return "Pane is closed";
    if (!request) return "No entry selected for rename";
    const renamingEntry = request.entry;

    const oldPath = renamingEntry.path;
    const directory = captureDirectory(nativeParentDir(oldPath));
    const result = await apiRenameEntry(oldPath, newName);

    if (result.ok) {
      const { path, entry } = result.data;
      if (result.warning) toastStore.error(result.warning);
      renameThumbnailCache(oldPath, path);
      moveOpenHistory(oldPath, path);
      if (origin.current()) {
        if (entry) {
          directory.publish(entries => entries.map((candidate) => candidate.path === oldPath ? entry : candidate));
        }
        // Preserve identity through a rename without restoring selection or focus
        // that the user changed while the filesystem operation was pending.
        if (coreState.selectedPaths.has(oldPath)) {
          ctx.setSelection([...coreState.selectedPaths].map((selectedPath) => selectedPath === oldPath ? path : selectedPath));
        }
        if (coreState.selectionAnchorPath === oldPath) coreState.selectionAnchorPath = path;
        if (coreState.cursorPath === oldPath) coreState.cursorPath = path;
        if (!entry) (ctx.refreshDirectory ?? ctx.refreshSilent)(nativeParentDir(oldPath));
        if (renamingEntry.kind === "directory") ctx.removed?.([oldPath]);
      }
      clipboardStore.rekeyPath(oldPath, path, entry);
      ctx.renameRequest?.close(request);
      broadcastFileChange([...new Set([parentDir(oldPath), parentDir(path)])]);
      frecencyStore.pruneNonExistent();
      return null;
    }
    return result.error;
  }

  async function confirmDelete(
    entriesArg?: readonly FileEntry[],
    isPermanentArg?: boolean,
  ): Promise<string | null> {
    const origin = ctx.capture();
    if (!origin.current()) return "Pane is closed";
    // Direct actions (including Miller columns) do not own the pane's dialog.
    const request = entriesArg === undefined ? ctx.deleteRequest?.current ?? null : null;
    const reduced = operationRoots(entriesArg ?? request?.entries ?? [], isWindows, ctx.operationEntries?.());
    if (!reduced.ok) return reduced.error;
    const entries = reduced.entries;
    // One capture per parent directory, not per entry.
    const directories = new Map([...new Set(entries.map(entry => nativeParentDir(entry.path)))].map(parent => [parent, captureDirectory(parent)]));
    if (entries.length === 0) return "No entries selected for delete";
    const requestedPermanent = isPermanentArg ?? request?.permanent ?? false;

    const paths = [...new Set(entries.map((e) => e.path))];
    const fromTrash = entries.some((entry) => entry.trash);
    const batch = fromTrash
      ? await (await import("./trash-location")).deleteFromTrash(entries)
      : await deleteEntries(paths, requestedPermanent);
    if (!batch.ok) return batch.error;
    if (batch.warning) toastStore.error(batch.warning);
    const removed = batch.data.succeeded;
    const error = fileBatchError(batch.data);
    const affected = affectedBatchPaths(batch.data);
    // Moving to trash also changes the in-app Trash location, which has no watcher.
    const trashChanged = (fromTrash || !requestedPermanent) && affected.length > 0;
    if (affected.length) broadcastFileChange([...new Set(affected.map(parentDir)), ...(trashChanged ? [TRASH_PATH] : [])]);

    if (removed.length > 0) {
      const deletedPaths = new Set(removed);
      if (origin.current()) {
        for (const parent of new Set(removed.map(nativeParentDir))) directories.get(parent)!.publish(entries => entries.filter(e => !deletedPaths.has(e.path)));
        ctx.removed?.(removed);
        ctx.setSelection(
          [...coreState.selectedPaths].filter((p) => !deletedPaths.has(p))
        );
      }
      if (!error && request) ctx.deleteRequest?.close(request);
      if (!fromTrash) {
        forgetOpenHistory(removed);
        await navigateAwayIfNeeded(deletedPaths);
        frecencyStore.pruneNonExistent();
      }
    }
    // Items on a volume without a usable trash were left untouched: the error
    // says why, and they are offered for confirmed permanent deletion (#1550).
    const noTrash = batch.data.trashUnavailable;
    if (noTrash && origin.current()) ctx.deleteRequest?.open(entries.filter((entry) => noTrash.includes(entry.path)), true);
    return error;
  }

  async function createSymlinkForEntry(target: Pick<FileEntry, "path" | "kind">): Promise<void> {
    const origin = ctx.capture();
    if (!origin.current() || !origin.path) return;
    const path = target.path;
    const linkPath = joinPath(origin.path, symlinkName(basename(path), target.kind));
    const result = await apiCreateSymlink(path, linkPath);
    if (result.ok) {
      const { path: createdPath, entry } = result.data;
      if (result.warning) toastStore.error(result.warning);
      if (origin.current()) {
        if (entry) {
          coreState.entries = [...coreState.entries.filter((candidate) => candidate.path !== createdPath), entry];
        } else {
          ctx.refreshSilent();
        }
      }
      broadcastFileChange([parentDir(createdPath)]);
    } else {
      toastStore.show(`Symlink failed: ${result.error}`, "error");
    }
  }

  /**
   * Run a long archive operation (compress/extract) with the shared progress
   * dialog: listen for byte-progress events before invoking (so fast jobs
   * can't emit first), relay a dialog Cancel to the backend, and settle the
   * operation. Returns the actual output path on success.
   */
  async function runArchiveJob(opts: {
    type: "compress" | "extract";
    label: string;
    event: "zip-progress" | "unzip-progress";
    cancelledToast: string;
    failPrefix: string;
    invoke: (jobId: number) => Promise<ApiResult<string>>;
    cancel: (jobId: number) => Promise<void>;
  }): Promise<string | null> {
    // Client-generated job id keys progress events and backend cancellation.
    const jobId = Math.floor(Math.random() * Number.MAX_SAFE_INTEGER);
    const op = operationsManager.startOperation(opts.type, opts.label);

    // In browser/mock mode there is no event system — progress is skipped.
    let unlisten: (() => void) | null = null;
    try {
      const { listen } = await import("@tauri-apps/api/event");
      unlisten = await listen<ZipProgressEvent>(opts.event, (event) => {
        const p = event.payload;
        if (p.jobId !== jobId) return;
        // The dialog's Cancel removes the operation; relay to the backend.
        if (operationsManager.isOperationCancelled(op.id)) {
          void opts.cancel(jobId);
          return;
        }
        const pct = p.bytesTotal > 0 ? (p.bytesDone / p.bytesTotal) * 100 : 0;
        operationsManager.updateProgress(op.id, pct, p.bytesDone, p.bytesTotal);
      });
    } catch {
      // Not running in Tauri — the mock completes instantly.
    }

    let result: ApiResult<string>;
    try {
      result = await opts.invoke(jobId);
    } catch (error) {
      result = { ok: false, error: error instanceof Error ? error.message : String(error) };
    } finally {
      unlisten?.();
    }

    if (result.ok) {
      operationsManager.completeOperation(op.id);
      // A committed archive whose native ownership record could not be retired
      // is still committed; surface the diagnostic the way every other
      // mutation does rather than dropping it.
      if (result.warning) toastStore.error(result.warning);
      return result.data;
    }
    if (operationsManager.isOperationCancelled(op.id) || /cancelled/i.test(result.error)) {
      // User-initiated cancel: the backend removed the partial output.
      operationsManager.clearOperation(op.id);
      toastStore.show(opts.cancelledToast, "info");
    } else {
      operationsManager.failOperation(op.id, result.error);
      toastStore.show(`${opts.failPrefix}: ${result.error}`, "error");
    }
    return null;
  }

  async function extractArchive(path: string, here: boolean): Promise<void> {
    const origin = ctx.capture();
    if (!origin.current()) return;
    const output = await runArchiveJob({
      type: "extract",
      label: path,
      event: "unzip-progress",
      cancelledToast: "Extraction cancelled",
      failPrefix: "Extract failed",
      invoke: (jobId) => apiExtractArchive(path, here, jobId),
      cancel: apiCancelExtract,
    });
    if (output !== null) {
      if (origin.current()) ctx.refreshSilent();
      broadcastFileChange([...new Set([parentDir(path), output])]);
    }
  }

  async function compressToZip(paths: string[]): Promise<void> {
    const origin = ctx.capture();
    if (!origin.current()) return;
    const output = await runArchiveJob({
      type: "compress",
      label: paths[0] ?? "",
      event: "zip-progress",
      cancelledToast: "Compression cancelled",
      failPrefix: "Compress failed",
      invoke: (jobId) => apiCompressToZip(paths, jobId),
      cancel: apiCancelCompress,
    });
    if (output !== null) {
      if (origin.current()) ctx.refreshSilent();
      broadcastFileChange([parentDir(output)]);
    }
  }

  return {
    navigateAwayIfNeeded,
    createFolder,
    createFile,
    rename,
    confirmDelete,
    createSymlinkForEntry,
    extractArchive,
    compressToZip,
  };
}
