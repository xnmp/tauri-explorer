/**
 * Pull-based windowed range cache for large `DetailsView` directories (#2007, Phase 2).
 *
 * Fetches fixed-size pages via `readPaneRange` (raw `TEL1` bytes), retains a
 * bounded LRU of pages (~2,048 rows max in JS heap regardless of directory size),
 * deduplicates concurrent fetches for the same page, and fences cross-directory /
 * stale-revision in-flight replies with a monotonic generation counter.
 */
import type { FileEntry } from "$lib/domain/file";
import type { ApiResult } from "$lib/api/common";
import type { PaneRangeResult } from "$lib/api/pane-session";

export interface PaneRangeSourceOptions {
  readonly paneId: string;
  readonly pageSize?: number;
  readonly maxCachedPages?: number;
  readonly readRange: (
    paneId: string,
    offset: number,
    limit: number,
  ) => Promise<ApiResult<PaneRangeResult>>;
  readonly queryPaths: (
    paneId: string,
    offset: number,
    limit: number,
  ) => Promise<ApiResult<readonly string[]>>;
}

export interface PaneRangeSource {
  readonly totalVisible: number;
  readonly revision: number;
  setMetadata(revision: number, totalVisible: number): void;
  getRow(index: number): FileEntry | null;
  ensureRange(startIndex: number, endIndex: number): Promise<void>;
  materializePaths(offset: number, limit: number): Promise<readonly string[]>;
  clear(): void;
}

export function createPaneRangeSource(options: PaneRangeSourceOptions): PaneRangeSource {
  const pageSize = Math.max(16, options.pageSize ?? 256);
  const maxCachedPages = Math.max(2, options.maxCachedPages ?? 8);

  let generation = 0;
  let revision = 0;
  let totalVisible = 0;
  const pages = new Map<number, readonly FileEntry[]>();
  const inflight = new Map<number, Promise<void>>();

  function touchPage(pageIndex: number, rows: readonly FileEntry[]): void {
    pages.delete(pageIndex);
    pages.set(pageIndex, rows);
    while (pages.size > maxCachedPages) {
      const oldest = pages.keys().next().value;
      if (oldest === undefined) break;
      pages.delete(oldest);
    }
  }

  function clear(): void {
    generation += 1;
    pages.clear();
    inflight.clear();
  }

  function setMetadata(nextRevision: number, nextTotal: number): void {
    if (nextRevision !== revision) {
      revision = nextRevision;
      clear();
    }
    totalVisible = Math.max(0, nextTotal);
  }

  function getRow(index: number): FileEntry | null {
    if (index < 0 || index >= totalVisible) return null;
    const pageIndex = Math.floor(index / pageSize);
    const page = pages.get(pageIndex);
    if (!page) return null;
    // Refresh LRU position.
    pages.delete(pageIndex);
    pages.set(pageIndex, page);
    return page[index - pageIndex * pageSize] ?? null;
  }

  function fetchPage(pageIndex: number): Promise<void> {
    if (pages.has(pageIndex)) return Promise.resolve();
    const existing = inflight.get(pageIndex);
    if (existing) return existing;

    const capturedGeneration = generation;
    const offset = pageIndex * pageSize;
    const promise = options
      .readRange(options.paneId, offset, pageSize)
      .then((res) => {
        if (!res.ok) return;
        // Drop any reply whose generation was invalidated by `clear()` or `setMetadata()`,
        // or whose revision predates the currently committed revision.
        if (capturedGeneration !== generation || res.data.revision < revision) return;
        if (res.data.revision > revision) {
          revision = res.data.revision;
          pages.clear();
        }
        totalVisible = res.data.totalVisible;
        touchPage(pageIndex, res.data.entries);
      })
      .finally(() => {
        if (inflight.get(pageIndex) === promise) inflight.delete(pageIndex);
      });
    inflight.set(pageIndex, promise);
    return promise;
  }

  async function ensureRange(startIndex: number, endIndex: number): Promise<void> {
    if (totalVisible === 0 || endIndex < startIndex) return;
    const clampedStart = Math.max(0, startIndex);
    const clampedEnd = Math.min(totalVisible - 1, endIndex);
    const firstPage = Math.floor(clampedStart / pageSize);
    const lastPage = Math.floor(clampedEnd / pageSize);
    const tasks: Promise<void>[] = [];
    for (let p = firstPage; p <= lastPage; p++) {
      if (!pages.has(p)) tasks.push(fetchPage(p));
    }
    if (tasks.length > 0) await Promise.all(tasks);
  }

  async function materializePaths(offset: number, limit: number): Promise<readonly string[]> {
    const res = await options.queryPaths(options.paneId, offset, limit);
    return res.ok ? res.data : [];
  }

  return {
    get totalVisible() {
      return totalVisible;
    },
    get revision() {
      return revision;
    },
    setMetadata,
    getRow,
    ensureRange,
    materializePaths,
    clear,
  };
}
