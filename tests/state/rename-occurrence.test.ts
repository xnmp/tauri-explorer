/** Which listed occurrence of a path an inline rename targets (#1960). */
import { describe, expect, it } from "vitest";
import type { FileEntry } from "$lib/domain/file";
import { renameOccurrence } from "$lib/state/rename-request.svelte";

const entry = (path: string): FileEntry => ({ path, name: path.split("/").at(-1)!, kind: "file", size: 1, modified: "" });
// A lineage merge lists /r/out.png under both of its inputs.
const listing = [entry("/r/a.png"), entry("/r/out.png"), entry("/r/b.png"), entry("/r/out.png")];

describe("renameOccurrence", () => {
  it("is the cursor's occurrence when the cursor lists the path", () => {
    expect(renameOccurrence(listing, "/r/out.png", 3)).toBe(3);
    expect(renameOccurrence(listing, "/r/out.png", 1)).toBe(1);
  });

  it("falls back to the first occurrence when the cursor is elsewhere or unset", () => {
    expect(renameOccurrence(listing, "/r/out.png", 0)).toBe(1);
    expect(renameOccurrence(listing, "/r/out.png", -1)).toBe(1);
    expect(renameOccurrence(listing, "/r/out.png", 99)).toBe(1);
  });

  it("is -1 for a path that is not listed (a Miller ancestor column)", () => {
    expect(renameOccurrence(listing, "/elsewhere/x", 0)).toBe(-1);
    expect(renameOccurrence([], "/r/a.png", 0)).toBe(-1);
  });
});
