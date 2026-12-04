/**
 * Mock handlers for Rust-authoritative `PaneModel` session & range-read commands (#2007).
 * Keeps browser E2E and `mock-invoke-parity.test.ts` aligned with `src-tauri/src/files/pane_sessions.rs`.
 */
import { filterHidden, sortEntries, type FileEntry, type SortField } from "$lib/domain/file";
import type { PaneStatusTotals } from "$lib/domain/pane-delta";
import type { PaneSortDirection } from "./pane-session";
import { encodeDirectoryListing } from "./directory-wire-encode";
import type { CommandHandler } from "./mock-dispatch";
import { mockFiles } from "./mock-fixtures";

interface MockPaneSession {
  path: string;
  revision: number;
  sortField: SortField;
  sortDir: PaneSortDirection;
  showHidden: boolean;
  filter: string;
  entries: FileEntry[];
}

const mockPaneSessions = new Map<string, MockPaneSession>();

function computeVisible(
  all: readonly FileEntry[],
  sortField: SortField,
  sortDir: PaneSortDirection,
  showHidden: boolean,
  filter: string,
): { visible: FileEntry[]; totals: PaneStatusTotals } {
  const afterHidden = filterHidden(all, showHidden);
  const needle = filter.trim().toLowerCase();
  const filtered = needle
    ? afterHidden.filter((e) => e.name.toLowerCase().includes(needle))
    : [...afterHidden];
  const visible = sortEntries(filtered, sortField, sortDir === "asc");
  let dirCount = 0;
  let fileCount = 0;
  let totalBytes = 0;
  for (const e of visible) {
    if (e.kind === "directory") dirCount++;
    else {
      fileCount++;
      totalBytes += e.size;
    }
  }
  return {
    visible,
    totals: {
      totalEntries: all.length,
      visibleEntries: visible.length,
      dirCount,
      fileCount,
      totalBytes,
    },
  };
}

export const paneSessionCommands: Readonly<Record<string, CommandHandler>> = {
  pane_open_session: (args) => {
    const paneId = String(args.paneId ?? "");
    const path = String(args.path ?? "/");
    const sortField = (args.sortField as SortField | undefined) ?? "name";
    const sortDir = (args.sortDir as PaneSortDirection | undefined) ?? "asc";
    const showHidden = Boolean(args.showHidden ?? false);
    const filter = String(args.filter ?? "");
    const all = mockFiles[path] ?? [];
    const { visible, totals } = computeVisible(all, sortField, sortDir, showHidden, filter);
    const session: MockPaneSession = {
      path,
      revision: 1,
      sortField,
      sortDir,
      showHidden,
      filter,
      entries: visible,
    };
    mockPaneSessions.set(paneId, session);
    return encodeDirectoryListing(
      { path, entries: visible },
      {
        watch_lease: { id: `mock-lease-${paneId}`, path },
        pane_revision: session.revision,
        totals,
      },
    );
  },

  pane_close_session: (args) => {
    mockPaneSessions.delete(String(args.paneId ?? ""));
    return undefined;
  },

  pane_update_view: (args) => {
    const paneId = String(args.paneId ?? "");
    const session = mockPaneSessions.get(paneId);
    if (!session) throw new Error(`Pane session not found: ${paneId}`);
    session.sortField = (args.sortField as SortField | undefined) ?? session.sortField;
    session.sortDir = (args.sortDir as PaneSortDirection | undefined) ?? session.sortDir;
    session.showHidden = Boolean(args.showHidden ?? session.showHidden);
    session.filter = String(args.filter ?? session.filter);
    session.revision += 1;
    const all = mockFiles[session.path] ?? [];
    const { visible, totals } = computeVisible(
      all,
      session.sortField,
      session.sortDir,
      session.showHidden,
      session.filter,
    );
    session.entries = visible;
    return encodeDirectoryListing(
      { path: session.path, entries: visible },
      { pane_revision: session.revision, totals },
    );
  },

  pane_read_range: (args) => {
    const paneId = String(args.paneId ?? "");
    const session = mockPaneSessions.get(paneId);
    if (!session) throw new Error(`Pane session not found: ${paneId}`);
    const offset = Math.max(0, Number(args.offset ?? 0));
    const limit = Math.max(0, Number(args.limit ?? 0));
    const slice = session.entries.slice(offset, offset + limit);
    const { totals } = computeVisible(
      mockFiles[session.path] ?? [],
      session.sortField,
      session.sortDir,
      session.showHidden,
      session.filter,
    );
    return encodeDirectoryListing(
      { path: session.path, entries: slice },
      {
        pane_revision: session.revision,
        offset,
        total_visible: session.entries.length,
        totals,
      },
    );
  },

  pane_query_paths: (args) => {
    const paneId = String(args.paneId ?? "");
    const session = mockPaneSessions.get(paneId);
    if (!session) throw new Error(`Pane session not found: ${paneId}`);
    const offset = Math.max(0, Number(args.offset ?? 0));
    const limit = Math.max(0, Number(args.limit ?? 0));
    return session.entries.slice(offset, offset + limit).map((e) => e.path);
  },
};
