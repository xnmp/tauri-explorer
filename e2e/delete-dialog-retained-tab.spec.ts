/**
 * The delete confirmation opens in the tab that asked for it (#1956).
 *
 * Retained hidden tabs keep their panes mounted (#1173), and every pane
 * renders a DeleteDialog. While its open state was window-wide, Delete opened
 * a copy in each pane; the newest mount won input ownership, so after opening
 * a tab and returning to an older one the dialog opened invisibly inside the
 * hidden tab and every shortcut stayed dead until Escape.
 */
import { test, expect, type Page } from "./fixtures";
import { waitForEntries } from "./helpers";

const shownTab = (page: Page) => page.locator(".pane-tree:not(.retained)");

test("Delete after returning from a newer tab shows its dialog and keeps shortcuts alive", async ({ page }) => {
  await page.goto("/?path=/home/user/Documents");
  await waitForEntries(page);

  // A newer tab mounts its pane (and DeleteDialog) after the first one.
  await page.keyboard.press("Control+t");
  await expect(page.locator(".tab")).toHaveCount(2);
  await page.locator(".tab").first().click();

  const notes = shownTab(page).locator(".entry-item", { hasText: "notes.md" }).first();
  await notes.click();
  await page.keyboard.press("Delete");

  const dialog = page.getByRole("alertdialog");
  await expect(dialog).toHaveCount(1);
  await expect(dialog).toBeVisible();
  await expect(dialog).toContainText("notes.md");
  await page.screenshot({ path: "screenshots/fix/delete-dialog-per-pane/delete-dialog-visible.png", animations: "disabled" });

  await page.keyboard.press("Escape");
  await expect(dialog).toHaveCount(0);

  // Shortcuts still reach the visible tab: F2 starts an inline rename.
  await notes.click();
  await page.keyboard.press("F2");
  await expect(shownTab(page).locator(".entry-item input")).toBeVisible();
  await page.keyboard.press("Escape");

  // And confirming deletes from the tab that asked.
  await notes.click();
  await page.keyboard.press("Delete");
  await dialog.getByRole("button", { name: /^Delete/ }).click();
  await expect(shownTab(page).locator(".entry-item .entry-name", { hasText: "notes.md" })).toHaveCount(0);
});
