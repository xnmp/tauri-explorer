/**
 * The "Confirm before deleting" row shares the Settings row layout (#2111).
 *
 * It was the last row on the pre-SettingRow `.setting-item` markup, which had
 * no CSS rule left: no flex layout, padding or divider, so its toggle sat
 * under the label instead of at the right edge with every other row's toggle.
 */
import type { Page } from "@playwright/test";
import { expect, test } from "./fixtures";
import { waitForEntries, openSettingsSection } from "./helpers";

const shot = (name: string) =>
  process.env.CAPTURE_EVIDENCE ? `screenshots/fix/settings-confirm-delete-row/${name}` : `test-results/evidence/${name}`;

/**
 * Geometry of the row holding `label`, found structurally (the label's
 * nearest ancestor that also holds a toggle) so the probe does not depend on
 * the row's class name.
 */
async function rowGeometry(page: Page, label: string) {
  return page.evaluate((text) => {
    const labelEl = [...document.querySelectorAll(".settings-dialog span")].find(
      (el) => el.textContent?.trim() === text,
    );
    if (!labelEl) throw new Error(`no label ${text}`);
    let row: Element | null = labelEl.parentElement;
    while (row && !row.querySelector(".toggle")) row = row.parentElement;
    if (!row) throw new Error(`no toggle row for ${text}`);
    const toggle = row.querySelector(".toggle")!.getBoundingClientRect();
    const labelBox = labelEl.getBoundingClientRect();
    const style = getComputedStyle(row);
    return {
      className: row.className,
      toggleRight: toggle.right,
      toggleTop: toggle.top,
      labelBottom: labelBox.bottom,
      style: {
        display: style.display,
        justifyContent: style.justifyContent,
        paddingTop: style.paddingTop,
        borderBottomWidth: style.borderBottomWidth,
      },
    };
  }, label);
}

test("Confirm before deleting row aligns its toggle with neighbouring rows", async ({ page }) => {
  await page.goto("/?path=/home/user/Documents/project");
  await page.evaluate(() => localStorage.clear());
  await page.reload();
  await waitForEntries(page);

  await page.keyboard.press("Control+,");
  await expect(page.locator(".settings-search")).toBeVisible();
  await openSettingsSection(page, "Behavior");
  await expect(page.locator(".settings-dialog span", { hasText: /^Confirm before deleting$/ })).toBeVisible();

  const confirm = await rowGeometry(page, "Confirm before deleting");
  const neighbour = await rowGeometry(page, "QuickOpen Debug Scores");

  // Toggle sits beside the label, not wrapped beneath it.
  expect(confirm.toggleTop).toBeLessThan(confirm.labelBottom);
  // Toggle right edge matches the neighbouring row's toggle right edge.
  expect(Math.abs(confirm.toggleRight - neighbour.toggleRight)).toBeLessThanOrEqual(1);
  // Same row styles (flex, padding, divider) as every SettingRow.
  expect(confirm.style).toEqual(neighbour.style);
  expect(confirm.className).toBe(neighbour.className);

  // The toggle still drives the setting.
  const row = page.locator(".settings-dialog .setting-row", {
    has: page.locator(".setting-label", { hasText: /^Confirm before deleting$/ }),
  });
  const input = row.locator('input[type="checkbox"]');
  await row.scrollIntoViewIfNeeded();
  await page.screenshot({ path: shot("after.png"), animations: "disabled" });

  const before = await input.isChecked();
  await row.locator("label.toggle").click();
  await expect(input).toBeChecked({ checked: !before });
});
