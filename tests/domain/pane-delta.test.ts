import { describe, expect, it } from "vitest";
import type { FileEntry } from "$lib/domain/file";
import {
  applyPaneDelta,
  isPaneDeltaGap,
  shouldAcceptPaneDelta,
  type PaneChannelEvent,
} from "$lib/domain/pane-delta";

const entry = (name: string, size = 10, modified = "2026-01-01T00:00:00"): FileEntry => ({
  name,
  path: `/work/${name}`,
  kind: "file",
  size,
  modified,
  is_symlink: false,
  is_git_repo: false,
});

describe("pane-delta reconciliation (#2007)", () => {
  it("preserves exact reference identity for unchanged entries across add/update/remove", () => {
    const keep = entry("keep.txt", 100);
    const edit = entry("edit.txt", 200);
    const drop = entry("drop.txt", 300);
    const current: readonly FileEntry[] = [keep, edit, drop];

    const updatedEdit = entry("edit.txt", 999, "2026-01-02T00:00:00");
    const addedNew = entry("new.txt", 42);
    const next = applyPaneDelta(current, {
      added: [addedNew],
      removed: [drop.path],
      updated: [updatedEdit],
    });

    expect(next).toHaveLength(3);
    expect(next[0]).toBe(keep); // exact reference identity preserved for FileList/Svelte
    expect(next[1]).toBe(updatedEdit);
    expect(next[2]).toBe(addedNew);
  });

  it("replaces an optimistic local entry when delta.added carries authoritative metadata", () => {
    const optimistic = entry("created.txt", 0, "");
    const authoritative = entry("created.txt", 512, "2026-01-02T00:00:00");
    const next = applyPaneDelta([optimistic], {
      added: [authoritative],
      removed: [],
      updated: [],
    });
    expect(next).toHaveLength(1);
    expect(next[0]).toBe(authoritative);
  });

  it("returns the same array reference on an empty delta", () => {
    const current: readonly FileEntry[] = [entry("a.txt")];
    const next = applyPaneDelta(current, { added: [], removed: [], updated: [] });
    expect(next).toBe(current);
  });

  it("requires contiguous revisions for deltas, detects gaps, and allows jumping on invalidate", () => {
    const delta: Pick<PaneChannelEvent, "kind" | "path" | "revision"> = {
      kind: "delta",
      path: "/work",
      revision: 3,
    };
    expect(shouldAcceptPaneDelta("/work", 2, delta)).toBe(true);
    expect(shouldAcceptPaneDelta("/work", 1, delta)).toBe(false);
    expect(isPaneDeltaGap("/work", 1, delta)).toBe(true);
    expect(isPaneDeltaGap("/work", 2, delta)).toBe(false);
    expect(shouldAcceptPaneDelta("/work", 3, delta)).toBe(false);
    expect(shouldAcceptPaneDelta("/work", 4, delta)).toBe(false);
    expect(shouldAcceptPaneDelta("/other", 2, delta)).toBe(false);
    expect(shouldAcceptPaneDelta("", 0, delta)).toBe(false);

    const inv: Pick<PaneChannelEvent, "kind" | "path" | "revision"> = {
      kind: "invalidate",
      path: "/work",
      revision: 10,
    };
    expect(shouldAcceptPaneDelta("/work", 2, inv)).toBe(true);
    expect(isPaneDeltaGap("/work", 2, inv)).toBe(false);
  });
});
