/**
 * The Bookmarks drop hint must not move anything (#2019).
 *
 * Dragging a folder over Bookmarks shows a "Drop to pin" badge in the section
 * header. The in-flow badge was taller than the header's label line, so the
 * header grew and every bookmark row shifted down while the pointer was over
 * them. The badge is now an overlay, so the header and rows keep their
 * geometry while it is shown.
 */
import { test, expect } from "./fixtures";
import { waitForEntries } from "./helpers";

type Box = { x: number; y: number; width: number; height: number };

test("showing the Bookmarks drop hint leaves the sidebar layout unchanged (#2019)", async ({ page }) => {
  await page.goto("/?path=/home/user");
  await waitForEntries(page);

  const quickAccess = page.locator(".quick-access");
  const header = quickAccess.locator(".section-header");
  const rows = quickAccess.locator(".bookmark-drop-target");
  await expect(rows.first()).toBeVisible();

  const measure = () =>
    page.evaluate(() => {
      const box = (el: Element): Box => {
        const r = el.getBoundingClientRect();
        return { x: r.x, y: r.y, width: r.width, height: r.height };
      };
      const section = document.querySelector(".quick-access")!;
      return {
        header: box(section.querySelector(".section-header")!),
        rows: [...section.querySelectorAll(".bookmark-drop-target")].map(box),
      };
    });

  const before = await measure();
  expect(before.rows.length).toBeGreaterThan(0);

  // Drag a folder from the file list and hold it over the last bookmark row.
  const folder = page.locator(".pane-tree:not(.retained) .entry-item[data-path='/home/user/Documents']");
  await folder.hover();
  await page.mouse.down();
  const targetBox = (await rows.last().boundingBox())!;
  const cx = targetBox.x + targetBox.width / 2;
  const cy = targetBox.y + targetBox.height / 2;
  await page.mouse.move(cx, cy, { steps: 8 });
  await page.mouse.move(cx + 2, cy, { steps: 2 });

  const hint = header.locator(".drop-hint");
  await expect(hint).toHaveText("Drop to pin");
  await page.screenshot({ path: "screenshots/fix/drop-to-pin-badge-layout/drop-hint-overlay.png" });

  const during = await measure();
  expect(during.header).toEqual(before.header);
  expect(during.rows).toEqual(before.rows);

  // The badge stays inside the header it labels.
  const hintBox = (await hint.boundingBox())!;
  expect(hintBox.y).toBeGreaterThanOrEqual(before.header.y - 0.5);
  expect(hintBox.y + hintBox.height).toBeLessThanOrEqual(before.header.y + before.header.height + 0.5);

  await page.keyboard.press("Escape");
  await page.mouse.up();
});
