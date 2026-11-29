import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ApiResult } from "$lib/api/common";
import type { FileEntry, FileMutationReceipt } from "$lib/domain/file";
import type { FileBatchOutcome } from "$lib/domain/file-batch-outcome";
import type {
  HistoryAction,
  HistoryPort,
  HistoryReply,
  HistorySummary,
  UndoAction,
} from "$lib/domain/file-history";
import type {
  DirectoryListingResult,
} from "$lib/state/directory-listing";

type Load = (
  path: string,
) => Promise<DirectoryListingResult>;

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((done) => {
    resolve = done;
  });
  return { promise, resolve };
}

const mocks = vi.hoisted(() => ({
  load: { current: (async () => ({ ok: false, error: "unset" })) as Load },
  cleanup: vi.fn(async () => {}),
  renameEntry: vi.fn(),
  deleteEntries: vi.fn(),
}));

const history = vi.hoisted(() => {
  let revision = 0;
  let nextEntryId = 0;
  let undoId: number | null = null;
  let stackSize = 0;
  let receive: ((summary: HistorySummary) => void) | undefined;
  let queuedExecution: Pick<HistoryReply, "action" | "error" | "warnings"> | undefined;

  const summary = (): HistorySummary => ({
    revision,
    undoId,
    redoId: null,
    stackSize,
    busy: false,
  });
  const advance = (next: Omit<HistorySummary, "revision">): HistorySummary => {
    revision += 1;
    undoId = next.undoId;
    stackSize = next.stackSize;
    return { revision, ...next };
  };
  const port = {
    subscribe: vi.fn((listener: (next: HistorySummary) => void) => {
      receive = listener;
      listener(summary());
      return () => {
        if (receive === listener) receive = undefined;
      };
    }),
    push: vi.fn(async (_action: UndoAction, _shared: boolean): Promise<HistoryReply> => {
      nextEntryId += 1;
      return {
        summary: advance({
          undoId: nextEntryId,
          redoId: null,
          stackSize: stackSize + 1,
          busy: false,
        }),
      };
    }),
    clear: vi.fn(async (): Promise<HistoryReply> => ({
      summary: advance({ undoId: null, redoId: null, stackSize: 0, busy: false }),
    })),
    execute: vi.fn(async (): Promise<HistoryReply> => {
      if (!queuedExecution) throw new Error("Test must provide the native history outcome");
      const outcome = queuedExecution;
      queuedExecution = undefined;
      return {
        summary: advance({ undoId: null, redoId: nextEntryId, stackSize: 0, busy: false }),
        ...outcome,
      };
    }),
  } satisfies HistoryPort;

  return {
    port,
    queueExecution(action: HistoryAction, error?: string, warnings?: readonly string[]) {
      queuedExecution = {
        action,
        ...(error ? { error } : {}),
        ...(warnings ? { warnings } : {}),
      };
    },
    currentUndoId: () => undoId,
    resetCalls() {
      port.push.mockClear();
      port.clear.mockClear();
      port.execute.mockClear();
      queuedExecution = undefined;
    },
  };
});

vi.mock("$lib/state/directory-listing", () => ({
  createDirectoryListing: () => ({
    load: (path: string) =>
      mocks.load.current(path),
    cleanup: mocks.cleanup,
  }),
}));

vi.mock("$lib/api/files", async (importOriginal) => ({
  ...(await importOriginal<typeof import("$lib/api/files")>()),
  renameEntry: mocks.renameEntry,
  deleteEntries: mocks.deleteEntries,
}));

vi.mock("$lib/api/file-history", () => ({ fileHistoryPort: history.port }));

import {
  createExplorerState,
  type ExplorerInstance,
} from "$lib/state/explorer.svelte";
import { dialogStore } from "$lib/state/dialogs.svelte";
import { clipboardStore } from "$lib/state/clipboard.svelte";
import {
  subscribeToLocalFileChanges,
} from "$lib/state/file-events";
import { undoStore } from "$lib/state/undo.svelte";
import { toastStore } from "$lib/state/toast.svelte";
import { settingsStore } from "$lib/state/settings.svelte";

function entry(
  name: string,
  directory: string,
  options: { kind?: FileEntry["kind"]; modified?: string } = {},
): FileEntry {
  return {
    name,
    path: `${directory}/${name}`,
    kind: options.kind ?? "file",
    size: 1,
    modified: options.modified ?? "2026-01-01T00:00:00Z",
  };
}

function explorerAt(path: string, entries: FileEntry[]): ExplorerInstance {
  const explorer = createExplorerState({
    currentPath: path,
    entries,
    sortBy: "name",
    sortAscending: true,
    viewMode: "details",
  });
  explorers.push(explorer);
  return explorer;
}

function listing(entriesByPath: Record<string, FileEntry[]>): Load {
  return async (path) => {
    const entries = entriesByPath[path];
    return entries
      ? { ok: true, path, entries }
      : { ok: false, error: `No listing for ${path}` };
  };
}

let explorers: ExplorerInstance[] = [];

beforeEach(async () => {
  localStorage.clear();
  explorers = [];
  dialogStore.closeAll();
  await undoStore.clear();
  history.resetCalls();
  mocks.load.current = async () => ({ ok: false, error: "unset" });
  mocks.cleanup.mockClear();
  mocks.renameEntry.mockReset();
  mocks.deleteEntries.mockReset();
});

afterEach(async () => {
  dialogStore.closeAll();
  toastStore.clear();
  await undoStore.clear();
  await Promise.all(explorers.map((explorer) => explorer.destroy()));
  vi.restoreAllMocks();
});

describe("native history completion presentation", () => {
  it("presents replacement Undo without publishing it as renderer authority", async () => {
    const explorer = explorerAt("/A", [entry("report.txt", "/A")]);
    mocks.load.current = listing({ "/A": [entry("report.txt", "/A")] });
    await undoStore.push({ type: "copy", copiedPath: "/A/report.txt", parentDir: "/A" });
    history.queueExecution({ type: "replacement", path: "/A/report.txt" });
    toastStore.clear();

    expect(await explorer.undo()).toBeNull();

    expect(toastStore.toasts).toEqual([
      expect.objectContaining({ message: "Undo: Replaced report.txt", type: "info" }),
    ]);
    expect(history.port.execute).toHaveBeenCalledOnce();
    expect(history.port.push).toHaveBeenCalledTimes(1);
    expect(history.port.push.mock.calls[0][0]).toEqual({
      type: "copy",
      copiedPath: "/A/report.txt",
      parentDir: "/A",
    });
  });

  it("reports a warning-only replacement completion as success and preserves Redo", async () => {
    const explorer = explorerAt("/A", [entry("report.txt", "/A")]);
    mocks.load.current = listing({ "/A": [entry("report.txt", "/A")] });
    await undoStore.push({ type: "copy", copiedPath: "/A/report.txt", parentDir: "/A" });
    history.queueExecution(
      { type: "replacement", path: "/A/report.txt" },
      undefined,
      ["Previous destination retained", "Cleanup is still available in File Recovery"],
    );
    toastStore.clear();

    expect(await explorer.undo()).toBeNull();

    expect(undoStore.canRedo).toBe(true);
    expect(toastStore.toasts).toEqual([
      expect.objectContaining({
        message: "Undo: Replaced report.txt\nPrevious destination retained\nCleanup is still available in File Recovery",
        type: "info",
      }),
    ]);
  });

  it("retains both warnings and the error from a mixed replacement completion", async () => {
    const explorer = explorerAt("/A", [entry("report.txt", "/A")]);
    mocks.load.current = listing({ "/A": [entry("report.txt", "/A")] });
    await undoStore.push({ type: "copy", copiedPath: "/A/report.txt", parentDir: "/A" });
    history.queueExecution(
      { type: "replacement", path: "/A/report.txt" },
      "Could not finish restoring metadata",
      ["Previous destination remains in File Recovery", "Retry is safe"],
    );
    toastStore.clear();

    expect(await explorer.undo()).toBe("Could not finish restoring metadata");

    expect(undoStore.canRedo).toBe(true);
    expect(toastStore.toasts).toEqual(expect.arrayContaining([
      expect.objectContaining({
        message: "Previous destination remains in File Recovery\nRetry is safe",
        type: "info",
      }),
      expect.objectContaining({
        message: "Could not finish restoring metadata",
        type: "error",
      }),
    ]));
  });
});

describe("deferred rename dialog ownership", () => {
  it("does not close a newer rename for another entry", async () => {
    const first = entry("first.txt", "/A");
    const second = entry("second.txt", "/A");
    const renamed = entry("renamed.txt", "/A");
    const request = deferred<ApiResult<FileMutationReceipt>>();
    mocks.renameEntry.mockReturnValueOnce(request.promise);
    const explorer = explorerAt("/A", [first, second]);

    explorer.startRename(first);
    const pending = explorer.rename("renamed.txt");
    explorer.startRename(second);

    request.resolve({ ok: true, data: { path: renamed.path, entry: renamed } });
    expect(await pending).toBeNull();

    expect(explorer.renameRequest?.entry.path).toBe(second.path);
    expect(history.port.push).not.toHaveBeenCalled();
  });

  it("does not close a newer rename session when the same path is reopened", async () => {
    const original = entry("same.txt", "/A", { modified: "2026-01-01T00:00:00Z" });
    const reopened = entry("same.txt", "/A", { modified: "2026-02-01T00:00:00Z" });
    const renamed = entry("renamed.txt", "/A");
    const request = deferred<ApiResult<FileMutationReceipt>>();
    mocks.renameEntry.mockReturnValueOnce(request.promise);
    const explorer = explorerAt("/A", [original]);

    explorer.startRename(original);
    const pending = explorer.rename("renamed.txt");
    explorer.startRename(reopened);

    request.resolve({ ok: true, data: { path: renamed.path, entry: renamed } });
    expect(await pending).toBeNull();

    expect(explorer.renameRequest?.entry.modified).toBe(reopened.modified);
    expect(history.port.push).not.toHaveBeenCalled();
  });

  it("reconciles a committed rename without metadata and retains its selection identity", async () => {
    const original = entry("old.txt", "/A");
    const renamed = entry("renamed.txt", "/A");
    const request = deferred<ApiResult<FileMutationReceipt>>();
    mocks.renameEntry.mockReturnValueOnce(request.promise);
    mocks.load.current = listing({ "/A": [renamed] });
    const explorer = explorerAt("/A", [original]);
    const rekeyPath = vi.spyOn(clipboardStore, "rekeyPath");
    explorer.selectEntry(original);

    explorer.startRename(original);
    const pending = explorer.rename(renamed.name);
    request.resolve({ ok: true, data: { path: renamed.path, entry: null } });
    expect(await pending).toBeNull();

    await vi.waitFor(() => {
      expect(explorer.displayEntries.map(({ path }) => path)).toEqual([renamed.path]);
    });
    expect([...explorer.selectedPaths]).toEqual([renamed.path]);
    expect(explorer.focusedEntry?.path).toBe(renamed.path);
    expect(history.port.push).not.toHaveBeenCalled();
    expect(rekeyPath).toHaveBeenCalledWith(original.path, renamed.path, null);
    expect(explorer.renameRequest).toBeNull();
  });
});

describe("deferred delete ownership", () => {
  it("keeps a newer directory and delete dialog while publishing the native batch outcome for the origin parent", async () => {
    const victim = entry("old.txt", "/A");
    const current = entry("current.txt", "/B");
    const secondVictim = entry("new-delete.txt", "/B");
    const request = deferred<ApiResult<FileBatchOutcome>>();
    mocks.deleteEntries.mockReturnValueOnce(request.promise);
    mocks.load.current = listing({ "/B": [current, secondVictim] });
    const explorer = explorerAt("/A", [victim]);
    const changes: string[][] = [];
    const unsubscribe = subscribeToLocalFileChanges((paths) => changes.push(paths));

    try {
      explorer.startDelete(victim);
      const pending = explorer.confirmDelete();

      expect(await explorer.navigateTo("/B")).toBe(true);
      explorer.startDelete(secondVictim);

      request.resolve({ ok: true, data: { succeeded: [victim.path], failed: [] } });
      expect(await pending).toBeNull();

      expect(explorer.currentPath).toBe("/B");
      expect(explorer.displayEntries.map(({ path }) => path)).toEqual([
        current.path,
        secondVictim.path,
      ]);
      expect([...explorer.selectedPaths]).toEqual([current.path]);
      expect(explorer.deleteRequest?.entries.map(({ path }) => path)).toEqual([secondVictim.path]);
      expect(changes).toEqual([["/A", "trash://"]]);
      expect(mocks.deleteEntries).toHaveBeenCalledExactlyOnceWith([victim.path], false);
      expect(history.port.push).not.toHaveBeenCalled();
      expect(explorer.currentPath).toBe("/B");
    } finally {
      unsubscribe();
    }
  });

  it("retains accepted effects after pane disposal without closing another pane's dialog", async () => {
    const victim = entry("old.txt", "/A");
    const other = entry("other.txt", "/B");
    const request = deferred<ApiResult<FileBatchOutcome>>();
    mocks.deleteEntries.mockReturnValueOnce(request.promise);
    mocks.load.current = listing({ "/B": [other] });
    const origin = explorerAt("/A", [victim]);
    const surviving = explorerAt("/B", [other]);
    const changes: string[][] = [];
    const unsubscribe = subscribeToLocalFileChanges((paths) => changes.push(paths));

    try {
      origin.startDelete(victim);
      const pending = origin.confirmDelete();
      await origin.destroy();

      surviving.startDelete(other);
      request.resolve({ ok: true, data: { succeeded: [victim.path], failed: [] } });
      expect(await pending).toBeNull();

      expect(surviving.deleteRequest?.entries.map(({ path }) => path)).toEqual([other.path]);
      expect(changes).toEqual([["/A", "trash://"]]);
      expect(mocks.deleteEntries).toHaveBeenCalledExactlyOnceWith([victim.path], false);
      expect(history.port.push).not.toHaveBeenCalled();
    } finally {
      unsubscribe();
    }
  });

  it("does not let an explicit deletion borrow and close an already-active dialog", async () => {
    const dialogTarget = entry("dialog.txt", "/B");
    const externalTarget = entry("external.txt", "/Miller");
    const request = deferred<ApiResult<FileBatchOutcome>>();
    mocks.deleteEntries.mockReturnValueOnce(request.promise);
    const explorer = explorerAt("/B", [dialogTarget]);

    explorer.startDelete(dialogTarget);
    const pending = explorer.confirmDelete([externalTarget], false);

    request.resolve({ ok: true, data: { succeeded: [externalTarget.path], failed: [] } });
    expect(await pending).toBeNull();

    expect(explorer.deleteRequest?.entries.map(({ path }) => path)).toEqual([dialogTarget.path]);
    expect(mocks.deleteEntries).toHaveBeenCalledExactlyOnceWith([externalTarget.path], false);
    expect(history.port.push).not.toHaveBeenCalled();
  });

  it("publishes an explicit external Miller-column deletion to that entry's parent without a renderer history push", async () => {
    const current = entry("current.txt", "/Active");
    const external = entry("external.txt", "/Miller");
    mocks.deleteEntries.mockResolvedValueOnce({
      ok: true,
      data: { succeeded: [external.path], failed: [] },
    });
    mocks.load.current = listing({ "/Active": [current] });
    const explorer = explorerAt("/Active", [current]);
    const changes: string[][] = [];
    const unsubscribe = subscribeToLocalFileChanges((paths) => changes.push(paths));

    try {
      expect(await explorer.confirmDelete([external], false)).toBeNull();
      expect(explorer.displayEntries.map(({ path }) => path)).toEqual([current.path]);
      // Trashing also changes the in-app Trash location (#863).
      expect(changes).toEqual([["/Miller", "trash://"]]);
      expect(mocks.deleteEntries).toHaveBeenCalledExactlyOnceWith([external.path], false);
      expect(history.port.push).not.toHaveBeenCalled();
    } finally {
      unsubscribe();
    }
  });

  it("calls one native batch and publishes succeeded and uncertain parents only", async () => {
    const first = entry("first.txt", "/A");
    const second = entry("second.txt", "/B");
    const uncertain = entry("uncertain.txt", "/C");
    const current = entry("current.txt", "/Active");
    mocks.deleteEntries.mockResolvedValueOnce({
      ok: true,
      data: {
        succeeded: [first.path],
        failed: [{ path: second.path, error: "Permission denied" }],
        uncertain: [{ path: uncertain.path, error: "worker exited" }],
      },
    });
    mocks.load.current = listing({ "/Active": [current] });
    const explorer = explorerAt("/Active", [current]);
    const changes: string[][] = [];
    const unsubscribe = subscribeToLocalFileChanges((paths) => changes.push(paths));

    try {
      const error = await explorer.confirmDelete([first, second, uncertain], false);
      expect(error).toContain(`${second.path}: Permission denied`);
      expect(error).toContain(`${uncertain.path}: outcome is uncertain`);
      expect(mocks.deleteEntries).toHaveBeenCalledExactlyOnceWith(
        [first.path, second.path, uncertain.path],
        false,
      );
      expect(changes).toEqual([["/A", "/C", "trash://"]]);
      expect(history.port.push).not.toHaveBeenCalled();
    } finally {
      unsubscribe();
    }
  });

  it("publishes each successful permanent deletion even when another parent fails", async () => {
    const removed = entry("removed.txt", "/A");
    const retained = entry("retained.txt", "/B");
    mocks.deleteEntries.mockResolvedValueOnce({
      ok: true,
      data: {
        succeeded: [removed.path],
        failed: [{ path: retained.path, error: "permission denied" }],
      },
    });
    const explorer = explorerAt("/A", [removed]);
    const changes: string[][] = [];
    const unsubscribe = subscribeToLocalFileChanges((paths) => changes.push(paths));

    try {
      expect(await explorer.confirmDelete([removed, retained], true)).toContain("permission denied");
      expect(mocks.deleteEntries).toHaveBeenCalledExactlyOnceWith(
        [removed.path, retained.path],
        true,
      );
      expect(explorer.displayEntries).toEqual([]);
      expect(changes).toEqual([["/A"]]);
      expect(undoStore.canUndo).toBe(false);
      expect(history.port.push).not.toHaveBeenCalled();
    } finally {
      unsubscribe();
    }
  });

  it("still escapes a nested descendant of a directory deleted while the request is pending", async () => {
    const target = entry("gone", "/A", { kind: "directory" });
    const nested = `${target.path}/one/two`;
    const child = entry("child.txt", nested);
    const survivor = entry("survivor.txt", "/A");
    const request = deferred<ApiResult<FileBatchOutcome>>();
    mocks.deleteEntries.mockReturnValueOnce(request.promise);
    mocks.load.current = listing({
      [nested]: [child],
      "/A": [survivor],
    });
    const explorer = explorerAt("/A", [target, survivor]);

    explorer.startDelete(target);
    const pending = explorer.confirmDelete();
    expect(await explorer.navigateTo(nested)).toBe(true);

    request.resolve({ ok: true, data: { succeeded: [target.path], failed: [] } });
    expect(await pending).toBeNull();

    expect(explorer.currentPath).toBe("/A");
    expect(explorer.displayEntries.map(({ path }) => path)).toEqual([survivor.path]);
  });
});

describe("bulk trash receipts", () => {
  it("removes and deselects only succeeded paths while retaining partial failures", async () => {
    const removed = entry("removed.txt", "/A");
    const failed = entry("denied.txt", "/A");
    mocks.deleteEntries.mockResolvedValueOnce({ ok: true, data: {
      succeeded: [removed.path], failed: [{ path: failed.path, error: "Permission denied" }],
    } });
    const explorer = explorerAt("/A", [removed, failed]);
    explorer.selectEntry(removed);
    explorer.selectEntry(failed, { ctrlKey: true });
    const changes: string[][] = [];
    const unsubscribe = subscribeToLocalFileChanges((paths) => changes.push(paths));
    try {
      await explorer.startDelete([removed, failed]);
      const error = await explorer.confirmDelete();
      expect(error).toContain("Permission denied");
      expect(explorer.displayEntries).toEqual([failed]);
      expect([...explorer.selectedPaths]).toEqual([failed.path]);
      expect(explorer.deleteRequest?.entries.map(({ path }) => path)).toEqual([
        removed.path,
        failed.path,
      ]);
      expect(changes).toEqual([["/A", "trash://"]]);
      expect(mocks.deleteEntries).toHaveBeenCalledExactlyOnceWith(
        [removed.path, failed.path],
        false,
      );
      expect(history.port.push).not.toHaveBeenCalled();
    } finally {
      unsubscribe();
    }
  });
});

describe("volumes without a usable trash (#1550)", () => {
  it("explains the refusal and offers a confirmed permanent deletion of only those items", async () => {
    const local = entry("notes.txt", "/home/u");
    const drive = entry("report.pdf", "/run/user/1000/gvfs/google-drive:host=x");
    const denied = entry("denied.txt", "/home/u");
    mocks.deleteEntries.mockResolvedValueOnce({ ok: true, data: {
      succeeded: [local.path],
      failed: [
        { path: drive.path, error: "Trash unavailable: no usable trash; nothing was deleted" },
        { path: denied.path, error: "Permission denied" },
      ],
      trashUnavailable: [drive.path],
    } });
    const explorer = explorerAt("/home/u", [local, denied]);

    const error = await explorer.confirmDelete([local, drive, denied], false);

    expect(error).toContain(`${drive.path}: Trash unavailable`);
    expect(error).toContain(`${denied.path}: Permission denied`);
    expect(mocks.deleteEntries).toHaveBeenCalledExactlyOnceWith(
      [local.path, drive.path, denied.path],
      false,
    );
    expect(explorer.deleteRequest?.permanent).toBe(true);
    expect(explorer.deleteRequest?.entries.map(({ path }) => path)).toEqual([drive.path]);

    mocks.deleteEntries.mockResolvedValueOnce({ ok: true, data: { succeeded: [drive.path], failed: [] } });
    expect(await explorer.confirmDelete()).toBeNull();
    expect(mocks.deleteEntries).toHaveBeenLastCalledWith([drive.path], true);
    expect(explorer.deleteRequest).toBeNull();
  });

  it("asks before deleting permanently even when trash confirmation is disabled", async () => {
    const drive = entry("report.pdf", "/mnt/gdrive");
    mocks.deleteEntries.mockResolvedValueOnce({ ok: true, data: {
      succeeded: [],
      failed: [{ path: drive.path, error: "Trash unavailable: no usable trash; nothing was deleted" }],
      trashUnavailable: [drive.path],
    } });
    const explorer = explorerAt("/mnt/gdrive", [drive]);
    const confirm = settingsStore.confirmDelete;
    if (confirm) settingsStore.toggleConfirmDelete();
    const errors = vi.spyOn(toastStore, "error");
    try {
      await explorer.startDelete(drive);
      expect(mocks.deleteEntries).toHaveBeenCalledExactlyOnceWith([drive.path], false);
      expect(errors).toHaveBeenCalledWith(expect.stringContaining("Trash unavailable"));
      expect(explorer.deleteRequest).toEqual({ entries: [drive], permanent: true });
      expect(explorer.displayEntries).toEqual([drive]);
    } finally {
      errors.mockRestore();
      if (confirm) settingsStore.toggleConfirmDelete();
    }
  });

  it("keeps ordinary trash failures as errors without offering permanent deletion", async () => {
    const denied = entry("denied.txt", "/A");
    mocks.deleteEntries.mockResolvedValueOnce({ ok: true, data: {
      succeeded: [], failed: [{ path: denied.path, error: "Permission denied" }],
    } });
    const explorer = explorerAt("/A", [denied]);

    expect(await explorer.confirmDelete([denied], false)).toContain("Permission denied");
    expect(explorer.deleteRequest).toBeNull();
  });
});

describe("pane-owned delete confirmation (#1956)", () => {
  it("opens only in the pane that asked, so a retained hidden tab never shows it", async () => {
    const victim = entry("victim.txt", "/A");
    const active = explorerAt("/A", [victim]);
    const hiddenTab = explorerAt("/A", [victim]);

    await active.startDelete(victim);

    expect(active.deleteRequest).toEqual({ entries: [victim], permanent: false });
    expect(hiddenTab.deleteRequest).toBeNull();
  });

  it("does not gate window input until a dialog surface is actually mounted", async () => {
    const victim = entry("victim.txt", "/A");
    const explorer = explorerAt("/A", [victim]);

    await explorer.startDelete(victim);

    // An unrendered request must never soft-lock every shortcut: input is
    // gated by the mounted Modal registering with modal ownership.
    expect(dialogStore.hasModalOpen).toBe(false);
  });

  it("cancels only its own pane's request", async () => {
    const first = entry("first.txt", "/A");
    const second = entry("second.txt", "/B");
    const left = explorerAt("/A", [first]);
    const right = explorerAt("/B", [second]);
    await left.startDelete(first);
    await right.startDelete(second);

    right.cancelDelete();

    expect(right.deleteRequest).toBeNull();
    expect(left.deleteRequest?.entries).toEqual([first]);
  });
});

describe("pane-owned inline rename (#1960)", () => {
  it("opens only in the pane that asked, even when another pane lists the same folder", () => {
    const notes = entry("notes.md", "/A");
    const left = explorerAt("/A", [notes]);
    const right = explorerAt("/A", [notes]);

    left.startRename(notes);

    expect(left.renameRequest?.entry.path).toBe(notes.path);
    expect(right.renameRequest).toBeNull();
  });

  it("does not gate window input: the mounted editor is an ordinary text field", () => {
    const notes = entry("notes.md", "/A");
    const explorer = explorerAt("/A", [notes]);

    explorer.startRename(notes);

    expect(dialogStore.hasModalOpen).toBe(false);
    expect(dialogStore.isPaneBlocked("pane-1")).toBe(false);
  });

  it("starts with the display name as its draft and keeps the draft across editors", () => {
    const notes = entry("notes.md", "/A");
    const explorer = explorerAt("/A", [notes]);
    explorer.startRename(notes);
    const request = explorer.renameRequest!;
    expect(request.draft).toBe("notes.md");

    const firstRow = {}, duplicateRow = {}, remountedRow = {};
    expect(request.claim(firstRow)).toBe(true);
    // A second row listing the same path cannot show a competing box.
    expect(request.claim(duplicateRow)).toBe(false);
    expect(request.admits(duplicateRow)).toBe(false);
    request.draft = "typed-name.md";

    // The owning row unmounts (scrolled away, view switched) and remounts.
    request.release(firstRow);
    expect(request.claim(remountedRow)).toBe(true);
    expect(explorer.renameRequest).toBe(request);
    expect(explorer.renameRequest?.draft).toBe("typed-name.md");
  });

  it("is cancelled when its pane navigates", async () => {
    const notes = entry("notes.md", "/A");
    mocks.load.current = listing({ "/B": [entry("other.txt", "/B")] });
    const explorer = explorerAt("/A", [notes]);
    explorer.startRename(notes);

    expect(await explorer.navigateTo("/B")).toBe(true);

    expect(explorer.renameRequest).toBeNull();
  });

  it("is cancelled when its pane is destroyed", async () => {
    const notes = entry("notes.md", "/A");
    const explorer = explorerAt("/A", [notes]);
    explorer.startRename(notes);

    await explorer.destroy();

    expect(explorer.renameRequest).toBeNull();
  });

  it("a stale completion in one pane never closes another pane's rename of the same file", async () => {
    const notes = entry("notes.md", "/A");
    const renamed = entry("renamed.md", "/A");
    const reply = deferred<ApiResult<FileMutationReceipt>>();
    mocks.renameEntry.mockReturnValueOnce(reply.promise);
    const left = explorerAt("/A", [notes]);
    const right = explorerAt("/A", [notes]);

    left.startRename(notes);
    const pending = left.rename("renamed.md");
    right.startRename(notes);
    const rightRequest = right.renameRequest;
    reply.resolve({ ok: true, data: { path: renamed.path, entry: renamed } });
    expect(await pending).toBeNull();

    expect(left.renameRequest).toBeNull();
    expect(right.renameRequest).toBe(rightRequest);
  });
});
