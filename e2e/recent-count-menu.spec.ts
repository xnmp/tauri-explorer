import { test, expect, type Page } from "./fixtures";
import { pressShortcut, waitForEntries } from "./helpers";

// #1661: right-clicking the sidebar Recent heading chooses how many recent
// locations it lists, and the choice persists as the shared setting.
const now = new Date("2026-10-01T12:00:00Z");
// Existing mock directories: the sidebar prunes missing recent paths shortly
// after mount, which would change the list underneath the assertions.
const project = "/home/user/Documents/project";
const paths = ["/home/user/Archive", project, ...["assets", "assets/fonts", "assets/images", "config", "docs", "lib"].map((dir) => `${project}/${dir}`)];

async function seedRecent(page: Page) {
  await page.clock.setFixedTime(now);
  await page.addInitScript(({ paths, now }) => {
    if (localStorage.getItem("fixture-1661")) return;
    localStorage.setItem("fixture-1661", "1");
    localStorage.setItem("explorer-frecency", JSON.stringify(
      paths.map((path, i) => ({ path, accesses: [now - (i + 1) * 60_000] })),
    ));
  }, { paths, now: now.getTime() });
}

test("Recent header context menu changes the number of listed recent locations", async ({ page }) => {
  await seedRecent(page);
  await page.goto("/?path=/home/user");
  await waitForEntries(page);

  const items = page.locator(".recent-item");
  const header = page.locator('.section-header:has(> span:text-is("Recent"))');
  await expect(items).toHaveCount(6);

  await header.click({ button: "right" });
  const menu = page.getByRole("menu", { name: "Recent items to show" });
  await expect(menu).toBeVisible();
  await expect(menu.getByRole("menuitemradio", { name: "6", exact: true })).toHaveAttribute("aria-checked", "true");

  await menu.getByRole("menuitemradio", { name: "3", exact: true }).click();
  await expect(menu).toBeHidden();
  await expect(items).toHaveCount(3);

  await header.click({ button: "right" });
  await expect(menu.getByRole("menuitemradio", { name: "3", exact: true })).toHaveAttribute("aria-checked", "true");
  await menu.getByRole("menuitemradio", { name: "10", exact: true }).click();
  await expect(items).toHaveCount(8);

  await page.reload();
  await waitForEntries(page);
  await expect(items).toHaveCount(8);
});

test("Bookmarks header context menu still offers to restore default folders", async ({ page }) => {
  await page.goto("/?path=/home/user");
  await waitForEntries(page);
  await page.locator('.section-header:has(> span:text-is("Bookmarks"))').click({ button: "right" });
  const restore = page.getByRole("menuitem", { name: "Restore default folders" });
  await expect(restore).toBeVisible();
  await expect(restore).toBeDisabled();
  await page.locator(".section-menu-backdrop").click({ position: { x: 600, y: 300 } });
  await expect(restore).toBeHidden();
});

// #1945: the section menu used raw client coordinates as position:fixed
// offsets, which CSS zoom scales, so it opened pointer × zoom away.
for (const zoom of [120, 80]) {
  test(`Recent header menu opens at the pointer at ${zoom}% zoom`, async ({ page }) => {
    await seedRecent(page);
    await page.goto("/?path=/home/user");
    await waitForEntries(page);
    for (let step = 0; step < Math.abs(zoom - 100) / 10; step++) {
      await pressShortcut(page, zoom < 100 ? "-" : "=", { ctrlKey: true });
    }
    await expect.poll(() => page.evaluate(() => document.documentElement.style.zoom)).toBe(`${zoom}%`);

    const header = page.locator('.section-header:has(> span:text-is("Recent"))');
    const box = (await header.boundingBox())!;
    const point = { x: Math.round(box.x + box.width * 0.75), y: Math.round(box.y + box.height / 2) };
    await page.mouse.click(point.x, point.y, { button: "right" });
    const menu = page.getByRole("menu", { name: "Recent items to show" });
    await expect(menu).toBeVisible();
    const viewport = page.viewportSize()!;
    await expect.poll(async () => {
      const m = (await menu.boundingBox())!;
      // Either at the pointer, or clamped inside the viewport's bottom edge.
      const clampedY = Math.min(point.y, viewport.height - m.height - 8);
      return Math.max(Math.abs(m.x - point.x), Math.abs(m.y - clampedY));
    }).toBeLessThanOrEqual(2);
    await page.screenshot({ path: `screenshots/fix/sidebar-section-menus/recent-menu-zoom-${zoom}.png` });
  });
}
