/**
 * One row icon (#2054). The inline new-folder editor kept its own 16px
 * FileIcon after rows gained 48px thumbnails, so it no longer looked like a
 * row. Real rows and the editor's Details/List variants now draw their icon
 * through `RowIcon.svelte`; geometry is covered by
 * `e2e/inline-new-folder-row-layout.spec.ts`.
 */
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const read = (name: string) => readFileSync(`src/lib/components/${name}`, "utf8");

describe("row icon choice", () => {
  it("lives only in RowIcon", () => {
    expect(read("RowIcon.svelte")).toMatch(/<RowThumbnail[\s\S]*<FileIcon[^>]*size="small"/);
    for (const file of ["FileItem.svelte", "ListView.svelte", "ListColumnsView.svelte", "InlineNewFolder.svelte"]) {
      const src = read(file);
      expect(src, file).toContain("<RowIcon");
      expect(src, file).not.toContain("<RowThumbnail");
      expect(src, file).not.toMatch(/<FileIcon[^>]*size="small"/);
    }
  });
});
