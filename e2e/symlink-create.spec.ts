/** #2127/#2128: a new link reads as a link, not a copy, in every view. */
import { test, expect, type Page } from "./fixtures";
import { ALL_VIEW_MODES, waitForEntries, switchViewMode } from "./helpers";

const root = "/symlink-proof";
const entryAt = (page: Page, name: string) => page.locator(`.pane-tree:not(.retained) .entry-item[data-path="${root}/${name}"]`);

async function linkFromMenu(page: Page, name: string): Promise<void> {
  await entryAt(page, name).click();
  await entryAt(page, name).click({ button: "right" });
  await page.getByRole("menuitem", { name: "Create Symlink" }).click();
}

test("Create Symlink names, badges and iconifies the link like its target", async ({ page }) => {
  await page.goto("/?path=/home/user");
  await waitForEntries(page);
  await page.evaluate(async (root) => {
    const moduleUrl = "/src/lib/api/mock-fixtures.ts";
    const { mockFiles } = await import(/* @vite-ignore */ moduleUrl);
    mockFiles[root] = [
      { name: "Folder", path: `${root}/Folder`, kind: "directory", size: 0, modified: "2026-10-01T00:00:00Z" },
      { name: "song.mp3", path: `${root}/song.mp3`, kind: "file", size: 120, modified: "2026-10-01T00:00:00Z" },
    ];
    mockFiles[`${root}/Folder`] = [];
  }, root);
  await page.keyboard.press("Control+l");
  await page.locator(".path-input").fill(root);
  await page.locator(".path-input").press("Enter");
  await expect(entryAt(page, "song.mp3")).toBeVisible();

  await linkFromMenu(page, "Folder");
  await expect(entryAt(page, "Folder - Link")).toBeVisible();
  await linkFromMenu(page, "song.mp3");
  await expect(entryAt(page, "song - Link.mp3")).toBeVisible();

  for (const mode of ALL_VIEW_MODES) {
    await switchViewMode(page, mode);
    // The folder link was indistinguishable from a copy: no badge at all.
    await expect(entryAt(page, "Folder - Link").locator(".symlink-badge")).toBeVisible();
    await expect(entryAt(page, "Folder").locator(".symlink-badge")).toHaveCount(0);
    await expect(entryAt(page, "song - Link.mp3").locator(".symlink-badge")).toBeVisible();
    // The file link wears the same icon as the file it points at.
    const iconOf = (name: string) => entryAt(page, name).locator("[data-drag-icon]").evaluate((el) => el.outerHTML.replace(/blob:[^"]+/g, "blob:"));
    expect(await iconOf("song - Link.mp3")).toBe(await iconOf("song.mp3"));
  }
});
