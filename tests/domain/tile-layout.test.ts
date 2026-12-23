/**
 * Tile geometry shared by the Tiles view and the plugin SDK's file tiles.
 */
import { describe, expect, it } from "vitest";
import type { FileEntry } from "$lib/domain/file";
import { canRenameInline, showsTileNames, gridFocusStep, isThumbnailSize, paneTileSize, tileGridMetrics, THUMBNAIL_SIZE_CONFIG, tileLayout, type ThumbnailSize } from "$lib/domain/tile-layout";

describe("tileGridMetrics (ui/file-tile)", () => {
  it("exposes every preset's minimum width, allocated height, gap and grid padding", () => {
    expect((["small", "medium", "large", "xlarge"] as const).map(tileGridMetrics)).toEqual([
      { cellWidth: 84, cellHeight: 103, gap: 2, gridPadding: 8 },
      { cellWidth: 108, cellHeight: 129, gap: 6, gridPadding: 8 },
      { cellWidth: 140, cellHeight: 161, gap: 6, gridPadding: 8 },
      { cellWidth: 172, cellHeight: 193, gap: 6, gridPadding: 8 },
    ]);
  });

  it("matches the host's virtual row stride and returns immutable geometry", () => {
    for (const preset of ["small", "medium", "large", "xlarge"] as const) {
      const metrics = tileGridMetrics(preset);
      expect(metrics.cellHeight + metrics.gap).toBe(tileLayout(preset).rowHeight);
      expect(Object.isFrozen(metrics)).toBe(true);
    }
  });

  it("uses medium for absent, unknown and malformed presets", () => {
    for (const preset of [undefined, null, "", "huge", "constructor", "__proto__", 1e9, {}]) {
      expect(tileGridMetrics(preset as ThumbnailSize)).toEqual(tileGridMetrics("medium"));
    }
  });
});

describe("tileLayout", () => {
  it("sizes rows to padding, icon, name, selection border and gap", () => {
    expect(tileLayout("small")).toMatchObject({ gap: 2, padding: "6px 4px 6px", rowHeight: 12 + 48 + 4 + 37 + 2 + 2 });
    expect(tileLayout("medium")).toMatchObject({ gap: 6, padding: "12px 8px 10px", rowHeight: 22 + 64 + 4 + 37 + 2 + 6 });
    expect(tileLayout("xlarge").rowHeight).toBe(22 + 128 + 4 + 37 + 2 + 6);
  });

  it("carries the size's thumbnail settings and icon scale", () => {
    for (const size of Object.keys(THUMBNAIL_SIZE_CONFIG) as ThumbnailSize[]) {
      const layout = tileLayout(size);
      expect(layout).toMatchObject(THUMBNAIL_SIZE_CONFIG[size]);
      expect(layout.iconScale).toBe(THUMBNAIL_SIZE_CONFIG[size].displaySize / 64);
    }
  });

  it("shows folder previews only at large sizes", () => {
    expect(["small", "medium", "large", "xlarge"].map((size) => tileLayout(size as ThumbnailSize).showFolderThumbnails))
      .toEqual([false, false, true, true]);
  });

  it("falls back to medium for an unknown size", () => {
    for (const bad of ["huge", "", "constructor", "__proto__", undefined, null]) {
      expect(tileLayout(bad as unknown as ThumbnailSize)).toEqual(tileLayout("medium"));
    }
  });

  it("compact density (#1878) keeps about three quarters of the spacing, in whole px", () => {
    expect(tileLayout("small", true)).toMatchObject({ gap: 2, padding: "5px 3px 5px", paddingTop: 5, paddingY: 10 });
    expect(tileLayout("medium", true)).toMatchObject({ gap: 5, padding: "9px 6px 8px", paddingTop: 9, paddingY: 17 });
    expect(tileLayout("medium", true).rowHeight).toBe(17 + 64 + 4 + 37 + 2 + 5);
  });

  it("compact density never changes a tile's icon, name or column width, and its rows only shrink", () => {
    for (const size of Object.keys(THUMBNAIL_SIZE_CONFIG) as ThumbnailSize[]) {
      const regular = tileLayout(size);
      const compact = tileLayout(size, true);
      expect(compact).toMatchObject({
        displaySize: regular.displaySize,
        gridMinWidth: regular.gridMinWidth,
        iconScale: regular.iconScale,
        nameHeight: regular.nameHeight,
      });
      expect(compact.gap).toBeLessThanOrEqual(regular.gap);
      expect(compact.paddingY).toBeLessThan(regular.paddingY);
      expect(compact.rowHeight).toBeLessThan(regular.rowHeight);
    }
    expect(tileLayout("bogus" as ThumbnailSize, true)).toEqual(tileLayout("medium", true));
  });
});

describe("paneTileSize (plugin SDK FileViewPane.tileSize)", () => {
  it("gives each preset's thumbnail edge in CSS px", () => {
    expect((["small", "medium", "large", "xlarge"] as const).map((preset) => paneTileSize(preset)))
      .toEqual([
        { preset: "small", imagePx: 48 },
        { preset: "medium", imagePx: 64 },
        { preset: "large", imagePx: 96 },
        { preset: "xlarge", imagePx: 128 },
      ]);
  });

  it("falls back to medium for an unknown preset, like tileLayout", () => {
    for (const bad of ["huge", "", "constructor", "__proto__", "toString", undefined, null]) {
      expect(paneTileSize(bad as unknown as ThumbnailSize)).toEqual({ preset: "medium", imagePx: 64 });
    }
  });

  it("is immutable, so a plugin cannot change it for other readers", () => {
    const value = paneTileSize("large");
    expect(Object.isFrozen(value)).toBe(true);
    expect(() => { (value as { imagePx: number }).imagePx = 1; }).toThrow();
    expect(paneTileSize("large").imagePx).toBe(96);
  });
});

describe("isThumbnailSize", () => {
  it("accepts exactly the presets", () => {
    expect(["small", "medium", "large", "xlarge"].every(isThumbnailSize)).toBe(true);
    for (const bad of ["Small", "huge", "", "constructor", "hasOwnProperty", 64, null, undefined, {}]) {
      expect(isThumbnailSize(bad), String(bad)).toBe(false);
    }
  });
});

describe("gridFocusStep", () => {
  // 7 items, 3 columns:  0 1 2 / 3 4 5 / 6
  it("moves along rows and columns", () => {
    expect(gridFocusStep(4, 7, 3, "ArrowLeft")).toBe(3);
    expect(gridFocusStep(4, 7, 3, "ArrowRight")).toBe(5);
    expect(gridFocusStep(4, 7, 3, "ArrowUp")).toBe(1);
    expect(gridFocusStep(3, 7, 3, "ArrowDown")).toBe(6);
    expect(gridFocusStep(2, 7, 3, "ArrowRight")).toBe(3);
    expect(gridFocusStep(4, 7, 3, "Home")).toBe(0);
    expect(gridFocusStep(4, 7, 3, "End")).toBe(6);
  });

  it("stays put at the edges, including below a short last row", () => {
    expect(gridFocusStep(0, 7, 3, "ArrowLeft")).toBe(0);
    expect(gridFocusStep(6, 7, 3, "ArrowRight")).toBe(6);
    expect(gridFocusStep(1, 7, 3, "ArrowUp")).toBe(1);
    expect(gridFocusStep(4, 7, 3, "ArrowDown")).toBe(4);
  });

  it("ignores other keys and empty grids", () => {
    expect(gridFocusStep(0, 7, 3, "Enter")).toBeNull();
    expect(gridFocusStep(0, 0, 3, "ArrowRight")).toBeNull();
  });

  it("tolerates malformed columns and indices", () => {
    expect(gridFocusStep(1, 5, 0, "ArrowDown")).toBe(2);
    expect(gridFocusStep(1, 5, Number.NaN, "ArrowUp")).toBe(0);
    expect(gridFocusStep(99, 5, 2, "ArrowLeft")).toBe(3);
    expect(gridFocusStep(-4, 5, 2, "ArrowRight")).toBe(1);
    expect(gridFocusStep(0, 1e9, 1e6, "ArrowDown")).toBe(1e6);
  });
});

describe("tile names hidden (#2226)", () => {
  it("drops the name row and narrows columns to the icon block", () => {
    expect(tileLayout("small", false, false)).toMatchObject({ showNames: false, nameHeight: 0, gridMinWidth: 48 + 8 + 12, rowHeight: 12 + 48 + 2 + 2 });
    expect(tileLayout("medium", false, false)).toMatchObject({ nameHeight: 0, gridMinWidth: 64 + 16 + 12, rowHeight: 22 + 64 + 2 + 6 });
    expect(tileLayout("medium", true, false)).toMatchObject({ gridMinWidth: 64 + 12 + 12, rowHeight: 17 + 64 + 2 + 5 });
  });

  it("keeps every other preset value and shows names by default", () => {
    for (const size of Object.keys(THUMBNAIL_SIZE_CONFIG) as ThumbnailSize[]) {
      const { gridMinWidth: _w, rowHeight: _r, nameHeight: _n, showNames: _s, ...rest } = tileLayout(size, false, false);
      const shown = tileLayout(size);
      expect(shown.showNames).toBe(true);
      expect(shown).toMatchObject(rest);
      expect(tileLayout(size, false, false).gridMinWidth).toBeLessThan(shown.gridMinWidth);
    }
  });

  it("refuses inline rename only in Tiles with names hidden", () => {
    expect(canRenameInline("tiles", false)).toBe(false);
    expect(canRenameInline("tiles", true)).toBe(true);
    for (const mode of ["details", "list"]) {
      expect(canRenameInline(mode, false)).toBe(true);
      expect(canRenameInline(mode, true)).toBe(true);
    }
  });

  it("hides names only in a folder with pictures (#2262)", () => {
    const entry = (name: string, kind: "file" | "directory" = "file") =>
      ({ name, path: `/d/${name}`, kind, size: 1, modified: "2024-01-01T00:00:00Z" }) as FileEntry;
    const plain = [entry("notes.txt"), entry("song.mp3"), entry("photos.jpg", "directory")];
    expect(showsTileNames(false, plain)).toBe(true);
    expect(showsTileNames(false, [])).toBe(true);
    expect(showsTileNames(false, [...plain, entry("a.JPG")])).toBe(false);
    expect(showsTileNames(false, [...plain, entry("clip.mp4")])).toBe(false);
    expect(showsTileNames(true, [entry("a.jpg")])).toBe(true);
  });
});
