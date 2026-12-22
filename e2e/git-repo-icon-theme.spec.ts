/**
 * Git repository folders are a rendered theme surface, not a fixed Git-brand
 * colour. The mock listing deliberately includes `my-project` as a repository
 * root beside ordinary folders, so this test observes the actual SVG folder a
 * user sees after changing themes (tinted with `--icon-git-badge`, #1490).
 */
import { test, expect } from "./fixtures";
import { VIEW_MODES, waitForEntries, HOME_URL, switchViewMode, openSettingsSection } from "./helpers";

async function setTheme(page: import("@playwright/test").Page, theme: string) {
  await page.keyboard.press("Control+,");
  const dialog = page.locator(".settings-dialog");
  await expect(dialog).toBeVisible();
  await openSettingsSection(page, "Appearance");
  await dialog.locator(".color-theme-select").selectOption(theme);
  await expect(page.locator("html")).toHaveAttribute("data-theme", theme);
  await dialog.locator(".close-btn").click();
  await expect(dialog).toBeHidden();
}

// Every pack paints its folder in currentColor (filled or outlined, inline or from a sprite).
async function renderedFolderColour(folder: import("@playwright/test").Locator) {
  return folder.evaluate((element) => getComputedStyle(element).color);
}

for (const viewMode of VIEW_MODES) {
test(`Git repository folder badge follows the active theme in ${viewMode} view`, async ({ page }) => {
  await page.goto(HOME_URL);
  await page.evaluate(() => localStorage.clear());
  await page.reload();
  await waitForEntries(page);
  if (viewMode !== "details") await switchViewMode(page, viewMode);

  const repository = page.locator('.entry-item[data-path="/home/user/my-project"]');
  // Since #1490 the repository folder itself is painted in the Git colour.
  const badge = repository.locator(".git-repo-folder svg path").first();
  const folder = page.locator('.entry-item[data-path="/home/user/Documents"] [data-drag-icon] .folder-icon').first();
  await expect(repository.locator(".git-repo-folder .git-repo-emblem")).toBeVisible();

  await setTheme(page, "light");
  const lightBadge = await badge.evaluate((element) => getComputedStyle(element).fill);
  const lightFolder = await renderedFolderColour(folder);
  expect(lightBadge).not.toBe(lightFolder);
  if (viewMode === "tiles") {
    await page.screenshot({ path: "evidence/ac-1-light-theme-git-badge.png" });
  }

  await setTheme(page, "dark");
  const darkBadge = await badge.evaluate((element) => getComputedStyle(element).fill);
  const darkFolder = await renderedFolderColour(folder);
  expect(darkBadge).not.toBe(darkFolder);
  expect(darkBadge).not.toBe(lightBadge);
  if (viewMode === "tiles") {
    await page.screenshot({ path: "evidence/ac-2-dark-theme-git-badge.png" });
  }

  await setTheme(page, "aurora");
  const auroraBadge = await badge.evaluate((element) => getComputedStyle(element).fill);
  const auroraFolder = await renderedFolderColour(folder);
  expect(auroraBadge).not.toBe(auroraFolder);
  expect(auroraBadge).not.toBe(darkBadge);
  if (viewMode === "tiles") {
    await page.screenshot({ path: "evidence/ac-3-theme-change-git-badge.png" });
  }

  await setTheme(page, "hacker");
  const hackerBadge = await badge.evaluate((element) => getComputedStyle(element).fill);
  const hackerFolder = await renderedFolderColour(folder);
  expect(hackerBadge).not.toBe(hackerFolder);
  expect(hackerBadge).not.toBe(darkBadge);

  // #1552: Horizon painted repositories in its error red (the accent). They
  // now take Horizon's lavender, distinct from its peach folders.
  await setTheme(page, "horizon");
  const horizonBadge = await badge.evaluate((element) => getComputedStyle(element).fill);
  const horizonFolder = await renderedFolderColour(folder);
  expect(horizonBadge).toBe("rgb(184, 119, 219)");
  expect(horizonBadge).not.toBe("rgb(233, 86, 120)");
  expect(horizonBadge).not.toBe(horizonFolder);
  await page.screenshot({ path: `screenshots/fix/git-folder-is-too-red/horizon-${viewMode}.png` });
});
}
