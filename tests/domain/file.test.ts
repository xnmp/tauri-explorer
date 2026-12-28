/**
 * Tests for domain layer - file entry operations.
 * Issue: tauri-explorer-1yj
 */

import { describe, it, expect } from "vitest";
import {
  sortEntries,
  filterHidden,
  isSystemHidden,
  formatSize,
  type FileEntry,
} from "$lib/domain/file";

const mockEntries: FileEntry[] = [
  {
    name: "zebra.txt",
    path: "/zebra.txt",
    kind: "file",
    size: 100,
    modified: "2025-01-01T00:00:00",
  },
  {
    name: "alpha",
    path: "/alpha",
    kind: "directory",
    size: 0,
    modified: "2025-01-02T00:00:00",
  },
  {
    name: ".hidden",
    path: "/.hidden",
    kind: "file",
    size: 50,
    modified: "2025-01-03T00:00:00",
  },
  {
    name: "beta.txt",
    path: "/beta.txt",
    kind: "file",
    size: 200,
    modified: "2025-01-04T00:00:00",
  },
  {
    name: "~$report.docx",
    path: "/~$report.docx",
    kind: "file",
    size: 162,
    modified: "2025-01-05T00:00:00",
  },
];

describe("sortEntries", () => {
  it("places directories before files", () => {
    const sorted = sortEntries(mockEntries);
    expect(sorted[0].kind).toBe("directory");
  });

  it("returns a NEW array in the same order for already-sorted input", () => {
    const sorted = sortEntries(mockEntries);
    const again = sortEntries(sorted);
    expect(again).toEqual(sorted); // order preserved
    expect(again).not.toBe(sorted); // still a fresh array (mutation safety)
  });

  it("re-sorting already-sorted input is idempotent for every field and direction", () => {
    for (const by of ["name", "size", "modified", "type"] as const) {
      for (const ascending of [true, false]) {
        const sorted = sortEntries(mockEntries, by, ascending);
        expect(sortEntries(sorted, by, ascending)).toEqual(sorted);
      }
    }
  });

  it("sorts files alphabetically by name (case-insensitive)", () => {
    const sorted = sortEntries(mockEntries);
    const fileNames = sorted.filter((e) => e.kind === "file").map((e) => e.name);
    expect(fileNames).toEqual([".hidden", "~$report.docx", "beta.txt", "zebra.txt"]);
  });

  it("sorts by size when specified", () => {
    const sorted = sortEntries(mockEntries, "size");
    const files = sorted.filter((e) => e.kind === "file");
    expect(files[0].size).toBeLessThanOrEqual(files[1].size);
  });

  it("sorts by modified date when specified", () => {
    const sorted = sortEntries(mockEntries, "modified");
    const files = sorted.filter((e) => e.kind === "file");
    expect(files[0].modified).toBe("2025-01-01T00:00:00");
  });

  it("respects descending order", () => {
    const sorted = sortEntries(mockEntries, "name", false);
    const fileNames = sorted.filter((e) => e.kind === "file").map((e) => e.name);
    expect(fileNames).toEqual(["zebra.txt", "beta.txt", "~$report.docx", ".hidden"]);
  });

  it("sorts by extension then case-insensitive name, keeping equal keys in input order", () => {
    const f = (name: string) => ({ name, path: `/${name}`, kind: "file" as const, size: 0, modified: "" });
    const input = [f("b.TXT"), f("Zed.md"), f("A.txt"), f("a.txt"), f("noext"), f("c.Md")];
    expect(sortEntries(input, "type").map((e) => e.name)).toEqual(["noext", "c.Md", "Zed.md", "A.txt", "a.txt", "b.TXT"]);
    expect(sortEntries(input, "name").map((e) => e.name)).toEqual(["A.txt", "a.txt", "b.TXT", "c.Md", "noext", "Zed.md"]);
    expect(sortEntries(input, "name", false).map((e) => e.name)).toEqual(["Zed.md", "noext", "c.Md", "b.TXT", "A.txt", "a.txt"]);
  });

  it("falls back to a name sort for an unknown sort key (e.g. a corrupt saved preference)", () => {
    const f = (name: string) => ({ name, path: `/${name}`, kind: "file" as const, size: 0, modified: "" });
    const input = [f("b"), f("C"), f("a")];
    const unknown = "bogus" as unknown as Parameters<typeof sortEntries>[1];
    expect(sortEntries(input, unknown).map((e) => e.name)).toEqual(["a", "b", "C"]);
  });

  it("does not mutate the original array", () => {
    const original = [...mockEntries];
    sortEntries(mockEntries);
    expect(mockEntries).toEqual(original);
  });

  it("sorts numbered names naturally (chapters, leading zeros, dates, versions, long runs)", () => {
    const f = (name: string): FileEntry => ({ name, path: `/${name}`, kind: "file", size: 0, modified: "" });
    const names = (list: readonly string[]) => sortEntries(list.map(f)).map((e) => e.name);

    expect(names(["chapter 20", "chapter 2", "chapter 10", "chapter 1", "chapter 11", "chapter 3", "chapter 9"])).toEqual([
      "chapter 1",
      "chapter 2",
      "chapter 3",
      "chapter 9",
      "chapter 10",
      "chapter 11",
      "chapter 20",
    ]);
    // Already-sorted check rejects lexicographic order ("file10" before "file2") and re-sorts.
    expect(names(["file10", "file2"])).toEqual(["file2", "file10"]);
    expect(names(["v1.10.0", "v1.2.10", "v1.2.9", "v1.2.0"])).toEqual(["v1.2.0", "v1.2.9", "v1.2.10", "v1.10.0"]);
    expect(names(["2026-1-10", "2026-1-2", "2026-10-1", "2026-2-1"])).toEqual(["2026-1-2", "2026-1-10", "2026-2-1", "2026-10-1"]);
    // Longer than JS MAX_SAFE_INTEGER and u128 (>40 digits).
    const bigA = "n" + "9".repeat(45);
    const bigB = "n1" + "0".repeat(45);
    expect(names([bigB, bigA])).toEqual([bigA, bigB]);
    // Leading zeros compare equal numerically, so trailing text decides.
    expect(names(["007b", "7a"])).toEqual(["7a", "007b"]);
    // Type sort tie-breaks by natural name order too.
    expect(sortEntries([f("file10.txt"), f("file2.txt")], "type").map((e) => e.name)).toEqual(["file2.txt", "file10.txt"]);
  });
});

describe("filterHidden", () => {
  it("hides dotfiles when showHidden is false", () => {
    const filtered = filterHidden(mockEntries, false);
    expect(filtered.find((e) => e.name === ".hidden")).toBeUndefined();
  });

  it("shows dotfiles when showHidden is true", () => {
    const filtered = filterHidden(mockEntries, true);
    expect(filtered.find((e) => e.name === ".hidden")).toBeDefined();
  });

  it("hides MS Office temp files (~$) when showHidden is false", () => {
    const filtered = filterHidden(mockEntries, false);
    expect(filtered.find((e) => e.name === "~$report.docx")).toBeUndefined();
  });

  it("shows MS Office temp files when showHidden is true", () => {
    const filtered = filterHidden(mockEntries, true);
    expect(filtered.find((e) => e.name === "~$report.docx")).toBeDefined();
  });

  it("does not mutate the original array", () => {
    const original = [...mockEntries];
    filterHidden(mockEntries, false);
    expect(mockEntries).toEqual(original);
  });

  it("hides Windows system folders (case-insensitive) by default", () => {
    const sysEntries = [
      { name: "$RECYCLE.BIN", path: "/$RECYCLE.BIN", kind: "directory", size: 0, modified: "" },
      { name: "System Volume Information", path: "/System Volume Information", kind: "directory", size: 0, modified: "" },
      { name: "Documents", path: "/Documents", kind: "directory", size: 0, modified: "" },
    ] as unknown as typeof mockEntries;
    const filtered = filterHidden(sysEntries, false);
    expect(filtered.map((e) => e.name)).toEqual(["Documents"]);
  });

  it("matches system names case-insensitively whatever their case mapping", () => {
    // U+212A KELVIN SIGN lowercases to "k"; U+0130 lowercases to two units.
    for (const name of ["DES\u212ATOP.INI", "Thumbs.DB", "found.000", "CONFIG.MSI"]) expect(isSystemHidden(name)).toBe(true);
    for (const name of ["desktop.ini.bak", "thumbs", "\u0130recovery", "Recovery2", ""]) expect(isSystemHidden(name)).toBe(false);
  });

  it("shows system folders when showHidden is true", () => {
    const sysEntries = [
      { name: "$Recycle.Bin", path: "/$Recycle.Bin", kind: "directory", size: 0, modified: "" },
    ] as unknown as typeof mockEntries;
    expect(filterHidden(sysEntries, true)).toHaveLength(1);
  });

  it("hides desktop.ini and Thumbs.db by default, reveals with showHidden (#160)", () => {
    const sysEntries = [
      { name: "desktop.ini", path: "/desktop.ini", kind: "file", size: 10, modified: "" },
      { name: "Desktop.INI", path: "/Desktop.INI", kind: "file", size: 10, modified: "" },
      { name: "Thumbs.db", path: "/Thumbs.db", kind: "file", size: 10, modified: "" },
      { name: "notes.txt", path: "/notes.txt", kind: "file", size: 10, modified: "" },
    ] as unknown as typeof mockEntries;
    expect(filterHidden(sysEntries, false).map((e) => e.name)).toEqual(["notes.txt"]);
    expect(filterHidden(sysEntries, true)).toHaveLength(4);
  });
});

describe("formatSize", () => {
  // Previous expectation encoded a bug: formatSize(0) returned "" so 0-byte
  // files showed no size. Directory blanks are handled by callers (which
  // skip formatSize for directories), not by the formatter.
  it("formats 0 as '0 bytes' so empty files show a size", () => {
    expect(formatSize(0)).toBe("0 bytes");
  });

  it("returns empty string for negative sizes (malformed input)", () => {
    expect(formatSize(-1)).toBe("");
    expect(formatSize(-1048576)).toBe("");
  });

  it("returns empty string for non-finite input", () => {
    expect(formatSize(NaN)).toBe("");
    expect(formatSize(Infinity)).toBe("");
  });

  it("clamps sizes >= 1 PB to TB instead of rendering 'undefined'", () => {
    const twoPB = 2 * Math.pow(1024, 5);
    expect(formatSize(twoPB)).toBe("2048 TB");
  });

  it("formats bytes correctly - Windows 11 style", () => {
    expect(formatSize(1)).toBe("1 byte");
    expect(formatSize(500)).toBe("500 bytes");
  });

  it("formats kilobytes correctly - whole numbers without decimals", () => {
    expect(formatSize(1024)).toBe("1 KB");
    expect(formatSize(1536)).toBe("1.5 KB");
  });

  it("formats megabytes correctly", () => {
    expect(formatSize(1048576)).toBe("1 MB");
  });

  it("formats gigabytes correctly", () => {
    expect(formatSize(1073741824)).toBe("1 GB");
  });
});
