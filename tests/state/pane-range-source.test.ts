import { describe, expect, it, vi } from "vitest";
import type { FileEntry } from "$lib/domain/file";
import { createPaneRangeSource } from "$lib/state/pane-range-source";

function makeEntry(i: number): FileEntry {
  const name = `file_${String(i).padStart(5, "0")}.txt`;
  return {
    name,
    path: `/big/${name}`,
    kind: "file",
    size: i * 10,
    modified: "2026-01-01T00:00:00",
    is_symlink: false,
    is_git_repo: false,
  };
}

describe("createPaneRangeSource (#2007 Phase 2)", () => {
  it("pulls pages on demand, deduplicates concurrent requests, and caps cached pages", async () => {
    let revision = 1;
    const total = 1000;
    const readRange = vi.fn(async (_paneId: string, offset: number, limit: number) => {
      const end = Math.min(total, offset + limit);
      const entries = Array.from({ length: Math.max(0, end - offset) }, (_, k) => makeEntry(offset + k));
      return {
        ok: true as const,
        data: {
          path: "/big",
          entries,
          revision,
          offset,
          totalVisible: total,
          totals: {
            totalEntries: total,
            visibleEntries: total,
            dirCount: 0,
            fileCount: total,
            totalBytes: 0,
          },
        },
      };
    });
    const queryPaths = vi.fn(async (_paneId: string, offset: number, limit: number) => ({
      ok: true as const,
      data: Array.from({ length: Math.min(limit, total - offset) }, (_, k) => `/big/file_${String(offset + k).padStart(5, "0")}.txt`),
    }));

    const source = createPaneRangeSource({
      paneId: "pane-1",
      pageSize: 64,
      maxCachedPages: 2,
      readRange,
      queryPaths,
    });
    source.setMetadata(1, total);

    // Concurrent calls for the same range only fire one range IPC per page.
    await Promise.all([source.ensureRange(0, 60), source.ensureRange(10, 50)]);
    expect(readRange).toHaveBeenCalledTimes(1);
    expect(source.getRow(0)?.name).toBe("file_00000.txt");
    expect(source.getRow(63)?.name).toBe("file_00063.txt");
    expect(source.getRow(64)).toBeNull();

    // Loading pages 1 and 2 evicts page 0 under maxCachedPages=2.
    await source.ensureRange(64, 150);
    expect(readRange).toHaveBeenCalledTimes(3);
    expect(source.getRow(0)).toBeNull();
    expect(source.getRow(150)?.name).toBe("file_00150.txt");

    // Invalidation resets cached pages cleanly.
    revision = 2;
    source.setMetadata(2, total);
    expect(source.getRow(150)).toBeNull();

    // Explicit query primitive materializes wire paths without loading full entries into JS heap.
    const paths = await source.materializePaths(0, 3);
    expect(paths).toEqual(["/big/file_00000.txt", "/big/file_00001.txt", "/big/file_00002.txt"]);
  });

  it("fences out in-flight pages from a previous directory whose revision was higher", async () => {
    let resolveSlow!: (value: { ok: true; data: { path: string; entries: FileEntry[]; revision: number; offset: number; totalVisible: number; totals: { totalEntries: number; visibleEntries: number; dirCount: number; fileCount: number; totalBytes: number } } }) => void;
    const readRange = vi.fn(
      () =>
        new Promise<{ ok: true; data: { path: string; entries: FileEntry[]; revision: number; offset: number; totalVisible: number; totals: { totalEntries: number; visibleEntries: number; dirCount: number; fileCount: number; totalBytes: number } } }>((resolve) => {
          resolveSlow = resolve;
        }),
    );
    const source = createPaneRangeSource({
      paneId: "pane-1",
      pageSize: 64,
      readRange,
      queryPaths: async () => ({ ok: true, data: [] }),
    });
    // Start in /dirA at revision 5.
    source.setMetadata(5, 500);
    const inFlight = source.ensureRange(0, 10);

    // Navigate to /dirB where Rust PaneModel::new resets revision to 1!
    source.setMetadata(1, 20);

    // Late response from /dirA (rev 5 > 1) resolves: MUST be ignored by generation fence.
    resolveSlow({
      ok: true,
      data: {
        path: "/dirA",
        entries: [makeEntry(0)],
        revision: 5,
        offset: 0,
        totalVisible: 500,
        totals: { totalEntries: 500, visibleEntries: 500, dirCount: 0, fileCount: 500, totalBytes: 0 },
      },
    });
    await inFlight;

    expect(source.revision).toBe(1);
    expect(source.totalVisible).toBe(20);
    expect(source.getRow(0)).toBeNull();
  });
});
