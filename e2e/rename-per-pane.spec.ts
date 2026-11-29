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
import { VIEW_MODES, seedSettings, switchViewMode, waitForEntries } from "./helpers";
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

const FOLDER = "/home/many";
const NAMES = Array.from({ length: 800 }, (_, i) => `file-${String(i).padStart(3, "0")}.txt`);

/** A long folder, served only for FOLDER; classic = Folder Peek off. */
async function longFolder(page: Page, classic = false) {
  if (classic) await seedSettings(page, { folderPeek: false });
  await page.addInitScript(({ folder, names }) => {
    const control = ((window as unknown as { __mockControl?: MockControl }).__mockControl ??= {});
    control.directoryEntries = (path) => path === folder ? names.map((name) => ({
      name, path: `${folder}/${name}`, kind: "file" as const, size: 10, modified: "2026-01-01T00:00:00Z",
    })) : [];
  }, { folder: FOLDER, names: NAMES });
}

/** Open `folder` in `viewMode`, F2 `name` and type a draft over its stem. */
async function startDraft(page: Page, viewMode: string, folder = FOLDER, name = "file-000.txt") {
  await page.goto(`/?path=${folder}&viewMode=${viewMode}`);
  await waitForEntries(page);
  await entry(shownTab(page), name).click();
  await page.keyboard.press("F2");
  const box = shownTab(page).locator(".rename-input");
  await expect(box).toBeFocused();
  await page.keyboard.type("draft-name");
  await expect(box).toHaveValue(`draft-name${name.slice(name.lastIndexOf("."))}`);
  return box;
}

const committedDraft = (page: Page) => shownTab(page).locator(".entry-item .entry-name", { hasText: "draft-name" });

// Every renderer virtualizes differently: Details, List columns (peek),
// classic List, Tile panels (peek) and classic Tiles.
const SCROLL_VARIANTS = [
  { name: "details", viewMode: "details", classic: false, renderer: ".details-view" },
  { name: "list", viewMode: "list", classic: false, renderer: ".list-view .list-entry" },
  { name: "list-classic", viewMode: "list", classic: true, renderer: ".list-view .list-scroller" },
  { name: "tiles", viewMode: "tiles", classic: false, renderer: ".tile-panels-view" },
  { name: "tiles-classic", viewMode: "tiles", classic: true, renderer: ".tiles-view:not(.tile-panels-view)" },
] as const;

for (const { name, viewMode, classic, renderer } of SCROLL_VARIANTS) {
  test(`[${name}] scrolling the renaming row far away and back keeps the edit`, async ({ page }) => {
    await longFolder(page, classic);
    const box = await startDraft(page, viewMode);
    await expect(shownTab(page).locator(renderer).first()).toBeVisible();

    // Far away: the window shows the end of the folder, not its start.
    await shownTab(page).locator(".file-list").first().hover();
    await page.mouse.wheel(30000, 30000);
    await expect(entry(shownTab(page), "file-799.txt")).toBeVisible();
    await expect(entry(shownTab(page), "file-050.txt")).toHaveCount(0);
    // The edit is still live: keys typed while away reach the box.
    await expect(box).toBeFocused();
    await page.keyboard.type("-x");

    await page.mouse.wheel(-30000, -30000);
    await expect(entry(shownTab(page), "file-001.txt")).toBeVisible();
    await expect(box).toHaveValue("draft-name-x.txt");
    await expect(box).toBeFocused();
    // Nothing was committed or cancelled behind the user's back.
    await expect(committedDraft(page)).toHaveCount(0);
  });
}

test.describe("rename editor lifetime and keys", () => {

  test("switching view mode mid-rename resumes the same edit", async ({ page }) => {
    const box = await startDraft(page, "details", DOCUMENTS, "notes.md");
    await page.evaluate(async () => {
      const modulePath = "/src/lib/state/window-tabs.svelte.ts";
      const { windowTabsManager } = await import(/* @vite-ignore */ modulePath);
      windowTabsManager.getActiveExplorer().setViewMode("list");
    });
    await expect(shownTab(page).locator(".details-view")).toHaveCount(0);
    await expect(box).toHaveValue("draft-name.md");
    await expect(box).toBeFocused();
    await expect(committedDraft(page)).toHaveCount(0);
    // Leaving the box now (Escape) cancels, so the original name stays.
    await page.keyboard.press("Escape");
    await expect(box).toHaveCount(0);
    await expect(entry(shownTab(page), "notes.md")).toBeVisible();
  });

  test("the focused rename box keeps window shortcuts; once it commits they work", async ({ page }) => {
    const box = await startDraft(page, "details", DOCUMENTS, "notes.md");
    const tabs = page.locator(".tab");
    await expect(tabs).toHaveCount(1);

    for (const shortcut of ["Control+t", "Control+w", "Control+Tab", "Control+Shift+P"]) {
      await page.keyboard.press(shortcut);
      await expect(tabs).toHaveCount(1);
      await expect(box).toBeFocused();
      await expect(box).toHaveValue("draft-name.md");
    }
    await expect(page.locator(".command-palette-dialog")).toHaveCount(0);

    // Click away: the rename commits, and the window owns its keys again.
    await entry(shownTab(page), "budget.xlsx").click();
    await expect(box).toHaveCount(0);
    await expect(committedDraft(page)).toHaveText("draft-name.md");
    await page.keyboard.press("Control+t");
    await expect(tabs).toHaveCount(2);
  });

  test("a rename with no focused editor blocks nothing", async ({ page }) => {
    await longFolder(page);
    await page.goto(`/?path=${FOLDER}`);
    await waitForEntries(page);
    await page.evaluate(async () => {
      const modulePath = "/src/lib/state/window-tabs.svelte.ts";
      const { windowTabsManager } = await import(/* @vite-ignore */ modulePath);
      (window as unknown as { __firstExplorer: unknown }).__firstExplorer = windowTabsManager.getActiveExplorer();
    });
    await page.keyboard.press("Control+t");
    await expect(page.locator(".tab")).toHaveCount(2);
    // The first tab, now hidden, opens a rename that no focused box shows.
    await page.evaluate(() => {
      const explorer = (window as unknown as { __firstExplorer: { startRename(entry: unknown): void; displayEntries: unknown[] } }).__firstExplorer;
      explorer.startRename(explorer.displayEntries[0]);
    });

    await page.keyboard.press("Control+t");
    await expect(page.locator(".tab")).toHaveCount(3);
    await page.keyboard.press("Control+Shift+P");
    await expect(page.locator(".command-palette-dialog")).toBeVisible();
  });
});
