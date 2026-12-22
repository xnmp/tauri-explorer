/**
 * Hidden file names in Tiles (#2226).
 *
 * With "Show File Names in Tiles" off, tiles are their icon block alone:
 * no name row, shorter rows and more columns. The name stays as the icon's
 * tooltip and the cell's accessible name, the status bar says names are
 * hidden, and a rename (F2) opens no editor: a toast explains why and its
 * "Show names" action brings the names back, after which F2 renames.
 */

import { test, expect, type Page } from "./fixtures";
import { openSettingsSection } from "./helpers";

const SHOTS = "screenshots/feat/tile-hide-names";
const PICTURES = "/home/user/Pictures";

async function openTiles(page: Page, settings: Record<string, unknown>) {
  await page.goto(`/?path=${PICTURES}`);
  await page.evaluate((s) => {
    localStorage.clear();
    localStorage.setItem("explorer-settings", JSON.stringify(s));
  }, settings);
  await page.reload();
  await page.locator(".tiles-view .tile-item:visible").first().waitFor({ timeout: 10000 });
}

const tiles = (page: Page) => page.locator(".tiles-view .tile-item:visible");
const columns = (page: Page) => page.locator(".tiles-view:visible").getAttribute("data-columns").then(Number);

test.describe("Tiles with hidden names (#2226)", () => {
  test("tiles drop their name row but keep the name as tooltip and accessible name", async ({ page }) => {
    await page.setViewportSize({ width: 1100, height: 720 });
    await openTiles(page, { viewMode: "tiles", thumbnailSize: "medium" });
    const shownHeight = (await tiles(page).first().boundingBox())!.height;
    const shownColumns = await columns(page);
    await expect(tiles(page).first().locator("[data-drag-name]")).toBeVisible();
    await expect(page.locator(".status-bar .names-hidden")).toHaveCount(0);

    await openTiles(page, { viewMode: "tiles", thumbnailSize: "medium", tileNames: false });
    const name = "photo1.jpg";
    const first = page.locator(`.tiles-view .tile-item:visible[data-path="${PICTURES}/${name}"]`);
    await expect(first.locator("[data-drag-name]")).toHaveCount(0);
    await expect(first.locator(".tile-icon")).toHaveAttribute("title", name);
    await expect(page.getByRole("gridcell", { name, exact: true })).toBeVisible();
    expect((await first.boundingBox())!.height).toBeLessThan(shownHeight - 30);
    expect(await columns(page)).toBeGreaterThan(shownColumns);
    const hint = page.getByRole("button", { name: "File names are hidden" });
    await expect(hint).toBeVisible();
    // The status bar's first item: the window's lower left corner.
    expect((await hint.boundingBox())!.x).toBeLessThan(40);

    // Selection stays visible without a name: the accent fill.
    await first.click();
    await expect(first).toHaveClass(/selected/);
    await page.mouse.move(0, 0);
    const fill = await first.evaluate((el) => getComputedStyle(el).backgroundColor);
    expect(fill).not.toBe("rgba(0, 0, 0, 0)");
    await page.screenshot({ path: `${SHOTS}/tiles-names-hidden.png`, animations: "disabled" });
  });

  test("F2 shows a toast instead of an editor, and its action shows names", async ({ page }) => {
    await page.setViewportSize({ width: 1100, height: 720 });
    await openTiles(page, { viewMode: "tiles", thumbnailSize: "medium", tileNames: false });
    const first = tiles(page).first();
    const path = (await first.getAttribute("data-path"))!;
    await first.click();
    await page.keyboard.press("F2");

    const toast = page.locator(".toast").filter({ hasText: "File names are hidden in Tiles view" });
    await expect(toast).toBeVisible();
    await expect(page.locator(".tile-rename")).toHaveCount(0);
    await page.screenshot({ path: `${SHOTS}/rename-toast.png`, animations: "disabled" });

    await toast.getByRole("button", { name: "Show names" }).click();
    await expect(toast).toHaveCount(0);
    await expect(page.locator(".status-bar .names-hidden")).toHaveCount(0);
    const tile = page.locator(`.tiles-view .tile-item:visible[data-path="${path}"]`);
    await expect(tile.locator("[data-drag-name]")).toBeVisible();

    await tile.click();
    await page.keyboard.press("F2");
    await expect(page.locator(".tile-rename")).toBeVisible();
  });

  test("the status bar hint and the Settings toggle switch names", async ({ page }) => {
    await page.setViewportSize({ width: 1100, height: 720 });
    await openTiles(page, { viewMode: "tiles", thumbnailSize: "medium", tileNames: false });
    const show = page.locator(".status-bar").getByRole("button", { name: "Show names" });
    await expect(show).toBeHidden();
    await page.getByRole("button", { name: "File names are hidden" }).hover();
    await expect(show).toBeVisible();
    await page.screenshot({ path: "screenshots/feat/file-names-are-hidden/names-hint.png", animations: "disabled" });
    await show.click();
    await expect(tiles(page).first().locator("[data-drag-name]")).toBeVisible();

    await page.keyboard.press("Control+,");
    const dialog = page.locator(".settings-dialog");
    await expect(dialog).toBeVisible({ timeout: 2000 });
    await openSettingsSection(page, "Appearance");
    const row = dialog.locator(".setting-row").filter({
      has: page.locator(".setting-label", { hasText: /^Show File Names in Tiles$/ }),
    });
    await row.scrollIntoViewIfNeeded();
    const toggle = row.locator('input[type="checkbox"]');
    await expect(toggle).toBeChecked();
    await row.locator(".toggle").click();
    await expect(toggle).not.toBeChecked();
    await dialog.screenshot({ path: `${SHOTS}/setting.png`, animations: "disabled" });
    await dialog.locator(".close-btn").click();
    await expect(dialog).toBeHidden();
    await expect(tiles(page).first().locator("[data-drag-name]")).toHaveCount(0);
    await expect(page.locator(".status-bar .names-hidden")).toBeVisible();
  });

  test("a folder without pictures keeps its names, and F2 renames there (#2262)", async ({ page }) => {
    await openTiles(page, { viewMode: "tiles", thumbnailSize: "medium", tileNames: false });
    await expect(tiles(page).first().locator("[data-drag-name]")).toHaveCount(0);
    await page.goto("/?path=/home/user");
    await tiles(page).first().waitFor();
    await expect(tiles(page).first().locator("[data-drag-name]")).toBeVisible();
    await expect(page.locator(".status-bar .names-hidden")).toHaveCount(0);
    await tiles(page).first().click();
    await page.keyboard.press("F2");
    await expect(page.locator(".tile-rename")).toBeVisible();
  });
});
