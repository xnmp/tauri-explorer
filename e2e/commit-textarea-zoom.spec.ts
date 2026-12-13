/**
 * Empty commit message boxes at non-100% root zoom (#2172).
 *
 * WebKit lays a textarea's placeholder out too wide when the root is zoomed,
 * so the box overflows horizontally, draws a scrollbar and boxes its resize
 * grip. Both boxes wrap, so horizontal overflow must never be scrollable.
 */
import { test, expect, type Locator, type Page } from "./fixtures";
import { applySettingsAndReload, seedSettings, waitForEntries } from "./helpers";

const ZOOM = 140;

function evidencePath(name: string): string {
  return process.env.CAPTURE_EVIDENCE
    ? `screenshots/fix/commit-textarea-zoom-scrollbar/${name}`
    : `test-results/${name}`;
}

/** A horizontal scrollbar is drawn when the content overflows and overflow-x is scrollable. */
async function expectNoHorizontalScrollbar(box: Locator): Promise<void> {
  await expect(box).toBeVisible();
  await expect(box).toHaveValue("");
  const m = await box.evaluate((el) => ({
    overflowX: getComputedStyle(el).overflowX,
    scrollWidth: el.scrollWidth,
    clientWidth: el.clientWidth,
  }));
  const scrollable = m.overflowX === "auto" || m.overflowX === "scroll";
  expect(scrollable && m.scrollWidth > m.clientWidth, JSON.stringify(m)).toBe(false);
}

async function expectNoScrollbar(page: Page, box: Locator): Promise<void> {
  // Zoom really applied, otherwise the assertion proves nothing.
  expect(await page.evaluate(() => document.documentElement.style.zoom)).toBe(`${ZOOM}%`);
  await expectNoHorizontalScrollbar(box);
}

test.describe(`Commit message box at ${ZOOM}% zoom (#2172)`, () => {
  test("git graph commit panel: empty box has no horizontal scrollbar", async ({ page }) => {
    await seedSettings(page, { enableGitGraph: true, zoomLevel: ZOOM });
    await page.goto("/?path=/home/user/Documents/project");
    await waitForEntries(page);
    await page.keyboard.press("Control+Shift+p");
    await page.locator("input:focus").fill("Toggle Commit Graph");
    await page.keyboard.press("Enter");
    const view = page.locator('[data-testid="git-graph-view"]');
    await view.locator(".commit-row", { hasText: "Uncommitted Changes" }).first().click();
    const box = view.locator('[data-testid="git-graph-commit-message"]');
    await expectNoScrollbar(page, box);
    await box.screenshot({ path: evidencePath("git-graph-commit-box-140.png") });
  });

  test("SCM commit panel: empty box has no horizontal scrollbar", async ({ page }) => {
    await page.goto("/");
    await applySettingsAndReload(page, {
      showGitStatus: true,
      showScmPanel: true,
      scmTreeView: false,
      zoomLevel: ZOOM,
    });
    await page.getByText("Documents", { exact: true }).first().dblclick();
    await page.getByText("project", { exact: true }).first().dblclick();
    const box = page.locator(".scm-panel").first().locator(".commit-message");
    await expectNoScrollbar(page, box);
    await box.screenshot({ path: evidencePath("scm-commit-box-140.png") });
  });
});
