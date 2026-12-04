import { describe, expect, it, vi } from "vitest";
import type { FileEntry } from "$lib/domain/file";
import { createPaneDeltaSync } from "$lib/state/pane-delta-sync";
import type { ExplorerCoreState } from "$lib/state/types";

const makeFile = (name: string, size = 10): FileEntry => ({
  name,
  path: `/proj/${name}`,
  kind: "file",
  size,
  modified: "2026-01-01T00:00:00",
  is_symlink: false,
  is_git_repo: false,
});

function makeCoreState(entries: readonly FileEntry[]): ExplorerCoreState {
  return {
    currentPath: "/proj",
    entries,
    selectedPaths: new Set(entries.length > 0 ? [entries[0].path] : []),
    cursorPath: entries[0]?.path ?? null,
    selectionAnchorPath: entries[0]?.path ?? null,
  } as unknown as ExplorerCoreState;
}

describe("createPaneDeltaSync (#2007)", () => {
  it("applies sub-8 KiB deltas in-place preserving unchanged entry references and pruning removed selection", () => {
    const keep = makeFile("keep.rs", 100);
    const gone = makeFile("gone.rs", 200);
    const coreState = makeCoreState([gone, keep]);
    let selected = new Set(coreState.selectedPaths);
    const published = vi.fn();
    const requestReconcile = vi.fn();

    const sync = createPaneDeltaSync({
      coreState,
      allowDelta: () => true,
      setSelection: (next) => {
        selected = new Set(next);
        coreState.selectedPaths = selected;
      },
      published,
      requestReconcile,
    });
    sync.reset("/proj", 1);

    const added = makeFile("fresh.rs", 55);
    const applied = sync.handleEvent({
      kind: "delta",
      path: "/proj",
      revision: 2,
      added: [added],
      removed: [gone.path],
      updated: [],
      totals: { totalEntries: 2, visibleEntries: 2, dirCount: 0, fileCount: 2, totalBytes: 155 },
    });

    expect(applied).toBe(true);
    expect(sync.revision).toBe(2);
    expect(coreState.entries).toHaveLength(2);
    expect(coreState.entries[0]).toBe(keep); // unchanged reference preserved
    expect(coreState.entries[1]).toBe(added);
    expect(selected.has(gone.path)).toBe(false);
    expect(published).toHaveBeenCalledOnce();
    expect(requestReconcile).not.toHaveBeenCalled();
  });

  it("routes invalidate events to requestReconcile and ignores stale revisions", () => {
    const coreState = makeCoreState([makeFile("a.txt")]);
    const requestReconcile = vi.fn();
    const sync = createPaneDeltaSync({
      coreState,
      allowDelta: () => true,
      setSelection: () => {},
      requestReconcile,
    });
    sync.reset("/proj", 5);

    // Stale revision ignored.
    expect(
      sync.handleEvent({
        kind: "invalidate",
        path: "/proj",
        revision: 4,
        totals: { totalEntries: 1, visibleEntries: 1, dirCount: 0, fileCount: 1, totalBytes: 10 },
      }),
    ).toBe(false);
    expect(requestReconcile).not.toHaveBeenCalled();

    // Newer invalidate triggers raw-byte pull reconciliation.
    expect(
      sync.handleEvent({
        kind: "invalidate",
        path: "/proj",
        revision: 6,
        totals: { totalEntries: 500, visibleEntries: 500, dirCount: 0, fileCount: 500, totalBytes: 5000 },
      }),
    ).toBe(true);
    expect(requestReconcile).toHaveBeenCalledWith("/proj");
  });
});
