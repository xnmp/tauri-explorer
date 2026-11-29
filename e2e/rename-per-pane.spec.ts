/**
 * Inline rename belongs to the pane that started it (#1960).
 *
 * The rename used to be window-wide and matched rows by path, so every pane
 * listing the folder — a second split pane, a retained hidden tab (#1173) —
 * mounted its own editor. Those copies cancelled each other through blur and
 * outside-pointer handlers. In Details, scrolling the row out of the virtual
 * window unmounted the editor, lost the draft, and left the window-wide flag
 * gating every shortcut.
 */
import { test, expect, type Page } from "./fixtures";
import { VIEW_MODES, switchViewMode, waitForEntries } from "./helpers";
import type { MockControl } from "../src/lib/api/mock-control";

const DOCUMENTS = "/home/user/Documents";
const shownTab = (page: Page) => page.locator(".pane-tree:not(.retained)");
const pane = (page: Page, index: number) => shownTab(page).locator(".explorer-pane").nth(index);
const entry = (scope: ReturnType<Page["locator"]>, name: string) =>
  scope.locator(".entry-item", { hasText: name }).first();

for (const viewMode of VIEW_MODES) {
  test.describe(`rename per pane [${viewMode}]`, () => {
    test("both split panes on the same folder: F2 renames in the pane that asked", async ({ page }) => {
      await page.goto(`/?path=${DOCUMENTS}`);
      await waitForEntries(page);
      if (viewMode !== "details") await switchViewMode(page, viewMode);
      await page.keyboard.press("Control+\\");
      await expect(page.locator(".pane-split")).toBeVisible();
      // The second pane opens on the parent; take it into the same folder.
      const right = pane(page, 1);
      await entry(right, "Documents").dblclick();
      await expect(entry(right, "notes.md")).toBeVisible();

      const left = pane(page, 0);
      await entry(left, "notes.md").click();
      await page.keyboard.press("F2");
      const box = left.locator(".rename-input");
      await expect(box).toBeFocused();
      // Only the pane that asked shows an editor.
      await expect(page.locator(".rename-input")).toHaveCount(1);
      await page.screenshot({ path: "screenshots/fix/rename-per-pane/dual-pane-rename.png", animations: "disabled" });

      await page.keyboard.type("meeting-notes");
      await page.keyboard.press("Enter");

      await expect(left.locator(".entry-item .entry-name", { hasText: "meeting-notes.md" })).toHaveCount(1);
      await expect(left.locator(".entry-item .entry-name", { hasText: /^notes\.md$/ })).toHaveCount(0);
    });

    test("a retained tab on the same folder never cancels the visible rename", async ({ page }) => {
      await page.goto(`/?path=${DOCUMENTS}`);
      await waitForEntries(page);
      if (viewMode !== "details") await switchViewMode(page, viewMode);
      await page.keyboard.press("Control+t");
      await expect(page.locator(".tab")).toHaveCount(2);
      await page.locator(".tab").first().click();

      await entry(shownTab(page), "notes.md").click();
      await page.keyboard.press("F2");
      const box = shownTab(page).locator(".rename-input");
      await expect(box).toBeFocused();
      await page.keyboard.type("minutes");
      // A click inside the box is not "outside" for any editor.
      await box.click();
      await expect(box).toHaveValue("minutes.md");
      await page.keyboard.press("Enter");

      await expect(shownTab(page).locator(".entry-item .entry-name", { hasText: "minutes.md" })).toHaveCount(1);
    });
  });
}

test.describe("rename in a long Details listing", () => {
  const FOLDER = "/home/many";
  const NAMES = Array.from({ length: 400 }, (_, i) => `file-${String(i).padStart(3, "0")}.txt`);

  test.beforeEach(async ({ page }) => {
    await page.addInitScript(({ folder, names }) => {
      const control = ((window as unknown as { __mockControl?: MockControl }).__mockControl ??= {});
      control.directoryEntries = (path) => path === folder ? names.map((name) => ({
        name, path: `${folder}/${name}`, kind: "file" as const, size: 10, modified: "2026-01-01T00:00:00Z",
      })) : [];
    }, { folder: FOLDER, names: NAMES });
  });

  /** F2 on the first file, type a draft, then wheel its row far out of view. */
  async function renameThenScrollAway(page: Page) {
    await page.goto(`/?path=${FOLDER}`);
    await waitForEntries(page);
    await entry(shownTab(page), "file-000.txt").click();
    await page.keyboard.press("F2");
    const box = shownTab(page).locator(".rename-input");
    await expect(box).toBeFocused();
    await page.keyboard.type("draft-name");
    await expect(box).toHaveValue("draft-name.txt");
    await shownTab(page).locator(".details-view .virtual-viewport").hover();
    await page.mouse.wheel(0, 8000);
    // Its neighbour has left the virtual window.
    await expect(entry(shownTab(page), "file-001.txt")).toHaveCount(0);
    return box;
  }

  test("scrolling the renaming row away and back keeps its draft", async ({ page }) => {
    const box = await renameThenScrollAway(page);

    await page.mouse.wheel(0, -8000);
    await expect(entry(shownTab(page), "file-001.txt")).toBeVisible();
    await expect(box).toHaveValue("draft-name.txt");
    await expect(box).toBeFocused();
  });

  test("while the renaming row is scrolled away, window shortcuts still work", async ({ page }) => {
    await renameThenScrollAway(page);

    await page.keyboard.press("Control+Shift+P");
    await expect(page.locator(".command-palette-dialog")).toBeVisible();
  });
});
