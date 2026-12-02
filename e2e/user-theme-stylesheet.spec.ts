/**
 * User colour themes arrive as one stylesheet (#1996): the selected user theme
 * must paint and be listed after startup. The browser mock stands in for the
 * `usertheme:` scheme; skipping a broken file so it cannot swallow the next is
 * the Rust server's job (`user_theme_protocol` tests), and the scheme's CORS
 * and CSP need a real webview.
 */
import { expect, test } from "./fixtures";
import { waitForEntries } from "./helpers";
import { MOCK_LOCAL_KEYS } from "../src/lib/api/mock-control";

const USER_THEME = `[data-theme="sheet-user"] {
  color-scheme: dark;
  --theme-name: "Sheet User";
  --theme-description: "Seeded user theme";
  --theme-order: 50;
  --accent: #c0ffee;
  --background-solid: #101820;
  --divider: #203040;
}`;

test("a selected user theme paints and is listed after startup", async ({ page }) => {
  await page.addInitScript(({ key, files }) => {
    localStorage.setItem(key, JSON.stringify(files));
  }, {
    key: MOCK_LOCAL_KEYS.configSeed,
    files: {
      "settings.json": JSON.stringify({ theme: "sheet-user" }),
      "themes/sheet-user.css": USER_THEME,
    },
  });
  await page.goto("/?path=/home/user");
  await waitForEntries(page);

  await expect
    .poll(() => page.evaluate(() => document.documentElement.getAttribute("data-theme")))
    .toBe("sheet-user");
  await expect
    .poll(() => page.evaluate(() => getComputedStyle(document.documentElement).getPropertyValue("--accent").trim()))
    .toBe("#c0ffee");

  await page.keyboard.press("Control+Shift+p");
  await page.locator("input:focus").fill("Switch Theme");
  await page.keyboard.press("Enter");
  const picker = page.locator(".theme-picker-dialog");
  await expect(picker).toBeVisible();
  await picker.locator(".search-input").fill("Sheet");
  await expect(picker.getByRole("option", { name: /^Sheet User/ })).toHaveCount(1);
});
