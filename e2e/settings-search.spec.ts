/**
 * E2E test: settings search filter.
 * Issue: feat/settings-search
 */
import { test, expect } from "./fixtures";
import { HOME_URL, openSettingsSection, waitForEntries } from "./helpers";

test.describe("Settings search filter", () => {
  test("filtering settings shows only matching rows", async ({ page }) => {
    await page.goto(HOME_URL);
    await waitForEntries(page);

    // Open settings
    await page.evaluate(() => window.dispatchEvent(new KeyboardEvent("keydown", { key: ",", ctrlKey: true, bubbles: true, cancelable: true })));

    // Type in search
    const search = page.locator(".settings-search");
    await expect(search).toBeVisible();
    await search.fill("hidden");

    // "Show Hidden Files" should be visible
    await expect(page.locator("text=Show Hidden Files")).toBeVisible();

    // "Theme" should be hidden
    const themeRow = page.locator(".setting-row:has-text('Choose the color theme')");
    await expect(themeRow).toBeHidden();
  });

  test("shows one section at a time, and search spans all of them", async ({ page }) => {
    await page.goto(HOME_URL);
    await waitForEntries(page);
    await page.keyboard.press("Control+,");
    const theme = page.locator(".color-theme-select");
    const hiddenFiles = page.locator(".setting-label", { hasText: /^Show Hidden Files$/ });

    await openSettingsSection(page, "Appearance");
    await expect(theme).toBeVisible();
    await expect(hiddenFiles).toBeHidden();

    // A match outside the open section is found, and Escape returns to it.
    await page.locator(".settings-search").fill("starting with a dot");
    await expect(hiddenFiles).toBeVisible();
    await expect(theme).toBeHidden();
    await page.keyboard.press("Escape");
    await expect(theme).toBeVisible();

    // Choosing a section ends the search.
    await page.locator(".settings-search").fill("hidden");
    await openSettingsSection(page, "Behavior");
    await expect(page.locator(".settings-search")).toHaveValue("");
    await expect(hiddenFiles).toBeVisible();
    await expect(theme).toBeHidden();
  });

  test("a search lists only the rows that contain its words (#2273)", async ({ page }) => {
    await page.goto(HOME_URL);
    await waitForEntries(page);
    await page.keyboard.press("Control+,");
    await page.locator(".settings-search").fill("git status");
    await expect(page.locator(".settings-dialog .setting-label:visible")).toHaveText(["Git Status Indicators"]);
    if (process.env.CAPTURE_EVIDENCE === "1") {
      await page.screenshot({ path: "screenshots/fix/settings-search-matching/settings-search-git-status.png", animations: "disabled" });
    }
  });

  test("a search with no match says so", async ({ page }) => {
    await page.goto(HOME_URL);
    await waitForEntries(page);
    await page.keyboard.press("Control+,");
    await page.locator(".settings-search").fill("zqxjzqxj");
    await expect(page.getByRole("status").filter({ hasText: "No settings match" })).toBeVisible();
  });
});
