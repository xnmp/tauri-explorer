/**
 * Typed IPC wrappers for Rust-authoritative `PaneModel` sessions, sub-8 KiB
 * delta channels, and pull-based raw `TEL1` range reads (#2007).
 */
import type { DirectoryListing, FileEntry, SortField } from "$lib/domain/file";
import type { PaneChannelEvent, PaneStatusTotals } from "$lib/domain/pane-delta";
import { decodeDirectoryListing, type DirectoryListingBytes } from "./directory-wire";
import { invoke, isTauri, extractError, type ApiResult } from "./common";
import { getNativeResourceSession } from "./native-resource-session";

export type PaneSortDirection = "asc" | "desc";

export interface PaneWatchLease {
  readonly id: string;
  readonly path: string;
}

export interface PaneSessionOpenResult extends DirectoryListing {
  readonly watchLease?: PaneWatchLease;
  readonly revision: number;
  readonly totals: PaneStatusTotals;
}

export interface PaneRangeResult {
  readonly path: string;
  readonly entries: readonly FileEntry[];
  readonly revision: number;
  readonly offset: number;
  readonly totalVisible: number;
  readonly totals: PaneStatusTotals;
}

function parseTotals(raw: unknown, fallbackCount: number): PaneStatusTotals {
  if (raw && typeof raw === "object") {
    const r = raw as Record<string, unknown>;
    if (
      typeof r.totalEntries === "number" &&
      typeof r.visibleEntries === "number" &&
      typeof r.dirCount === "number" &&
      typeof r.fileCount === "number" &&
      typeof r.totalBytes === "number"
    ) {
      return {
        totalEntries: r.totalEntries,
        visibleEntries: r.visibleEntries,
        dirCount: r.dirCount,
        fileCount: r.fileCount,
        totalBytes: r.totalBytes,
      };
    }
  }
  return {
    totalEntries: fallbackCount,
    visibleEntries: fallbackCount,
    dirCount: 0,
    fileCount: fallbackCount,
    totalBytes: 0,
  };
}

/** Open or rebind a Rust-authoritative `PaneModel` session with sub-8 KiB delta pushes. */
export async function openPaneSession(
  paneId: string,
  path: string,
  options: {
    sortField?: SortField;
    sortDir?: PaneSortDirection;
    showHidden?: boolean;
    filter?: string;
    onEvent: (event: PaneChannelEvent) => void;
  },
): Promise<ApiResult<PaneSessionOpenResult>> {
  try {
    // Buffer any Channel events that arrive before the TEL1 invoke response settles
    // (Channel-beats-Response race) so callers can `reset(path, revision)` first.
    let settled = false;
    let openedRevision = 0;
    const buffered: PaneChannelEvent[] = [];
    const dispatchEvent = (event: PaneChannelEvent) => {
      if (!settled) {
        buffered.push(event);
        return;
      }
      options.onEvent(event);
    };

    let onEventArg: unknown = dispatchEvent;
    let sessionId = "browser-mock";
    if (isTauri()) {
      const [{ Channel }, session] = await Promise.all([
        import("@tauri-apps/api/core"),
        getNativeResourceSession(),
      ]);
      const channel = new Channel<PaneChannelEvent>();
      channel.onmessage = dispatchEvent;
      onEventArg = channel;
      sessionId = session;
    }
    const raw = await invoke<DirectoryListingBytes>("pane_open_session", {
      paneId,
      path,
      sessionId,
      sortField: options.sortField ?? "name",
      sortDir: options.sortDir ?? "asc",
      showHidden: options.showHidden ?? false,
      filter: options.filter ?? "",
      onEvent: onEventArg,
    });
    const decoded = decodeDirectoryListing(raw);
    const extra = decoded.extra;
    const revision = typeof extra.pane_revision === "number" ? extra.pane_revision : 1;
    openedRevision = revision;
    const totals = parseTotals(extra.totals, decoded.entries.length);
    const rawLease = extra.watch_lease;
    const watchLease =
      rawLease &&
      typeof rawLease === "object" &&
      typeof (rawLease as Record<string, unknown>).id === "string" &&
      typeof (rawLease as Record<string, unknown>).path === "string"
        ? (rawLease as PaneWatchLease)
        : undefined;
    settled = true;
    if (buffered.length > 0) {
      const pending = buffered.splice(0, buffered.length);
      // A macrotask, not a microtask: the caller's `await openPaneSession(...)`
      // continuation (where it resets to `revision`) must run first, or the
      // replayed deltas reach a model that has not been reset and are dropped.
      setTimeout(() => {
        for (const ev of pending) {
          if (ev.revision > openedRevision) options.onEvent(ev);
        }
      }, 0);
    }
    return {
      ok: true,
      data: {
        path: decoded.path,
        entries: decoded.entries,
        watchLease,
        revision,
        totals,
      },
    };
  } catch (err) {
    return { ok: false, error: extractError(err) };
  }
}

export async function closePaneSession(paneId: string): Promise<void> {
  try {
    await invoke<void>("pane_close_session", { paneId });
  } catch {
    // Closing a missing or already-retired session is benign.
  }
}

export async function updatePaneView(
  paneId: string,
  options: {
    sortField?: SortField;
    sortDir?: PaneSortDirection;
    showHidden?: boolean;
    filter?: string;
  },
): Promise<ApiResult<PaneSessionOpenResult>> {
  try {
    const raw = await invoke<DirectoryListingBytes>("pane_update_view", {
      paneId,
      sortField: options.sortField ?? "name",
      sortDir: options.sortDir ?? "asc",
      showHidden: options.showHidden ?? false,
      filter: options.filter ?? "",
    });
    const decoded = decodeDirectoryListing(raw);
    const revision = typeof decoded.extra.pane_revision === "number" ? decoded.extra.pane_revision : 1;
    const totals = parseTotals(decoded.extra.totals, decoded.entries.length);
    return {
      ok: true,
      data: { path: decoded.path, entries: decoded.entries, revision, totals },
    };
  } catch (err) {
    return { ok: false, error: extractError(err) };
  }
}

/** Pull a raw-byte `TEL1` range `[offset .. offset + limit]` from `PaneModel`. */
export async function readPaneRange(
  paneId: string,
  offset: number,
  limit: number,
): Promise<ApiResult<PaneRangeResult>> {
  try {
    const raw = await invoke<DirectoryListingBytes>("pane_read_range", {
      paneId,
      offset,
      limit,
    });
    const decoded = decodeDirectoryListing(raw);
    const extra = decoded.extra;
    return {
      ok: true,
      data: {
        path: decoded.path,
        entries: decoded.entries,
        revision: typeof extra.pane_revision === "number" ? extra.pane_revision : 1,
        offset: typeof extra.offset === "number" ? extra.offset : offset,
        totalVisible:
          typeof extra.total_visible === "number" ? extra.total_visible : decoded.entries.length,
        totals: parseTotals(extra.totals, decoded.entries.length),
      },
    };
  } catch (err) {
    return { ok: false, error: extractError(err) };
  }
}

/** Explicit wire-path query primitive for `Ctrl+A` / plugin materialization in windowed mode. */
export async function queryPanePaths(
  paneId: string,
  offset: number,
  limit: number,
): Promise<ApiResult<readonly string[]>> {
  try {
    const paths = await invoke<string[]>("pane_query_paths", { paneId, offset, limit });
    return { ok: true, data: paths };
  } catch (err) {
    return { ok: false, error: extractError(err) };
  }
}
