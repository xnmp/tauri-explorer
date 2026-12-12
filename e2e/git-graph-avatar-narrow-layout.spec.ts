import { test, expect, type Page } from "./fixtures";
import { waitForEntries, seedSettings } from "./helpers";

// The commit graph is an opt-in experimental feature (#1675).
test.beforeEach(async ({ page }) => {
  await seedSettings(page, { enableGitGraph: true });
});

async function openGraph(page: Page) {
  await page.goto("/?path=/home/user/Documents/project");
  await waitForEntries(page);
  await page.keyboard.press("Control+Shift+p");
  await page.locator("input:focus").fill("Toggle Commit Graph");
  await page.keyboard.press("Enter");
  const view = page.getByTestId("git-graph-view");
  await expect(view.locator(".commit-row").first()).toContainText("Uncommitted Changes");
  return view;
}

test("visible avatars do not widen narrow commit details beyond the graph viewport", async ({ page }) => {
  await page.setViewportSize({ width: 700, height: 800 });
  const view = await openGraph(page);
  await expect(view.getByTestId("author-avatar").first()).toBeVisible();

  await view
    .locator(".commit-row", { hasText: "Fix bug in argument parser" })
    .locator(".summary")
    .click();
  const detail = view.getByTestId("git-graph-detail");
  await expect(detail).toBeVisible();

  // The existing metadata columns require 109px of horizontal overflow in
  // Chromium and 117px in WebKit for this fixture (88/96px before #2101 sized
  // the Date column to fit a dated year: 84px -> 105px in en-US). Avatars
  // belong inside the flexible message cell and must not add their own 28px
  // to that boundary.
  await expect.poll(() => view.evaluate((root) => {
    const scroller = root.querySelector<HTMLElement>(".graph-scroller");
    const panel = root.querySelector<HTMLElement>(".commit-detail-inline");
    if (!scroller || !panel) return Number.POSITIVE_INFINITY;
    return Math.max(
      scroller.scrollWidth - scroller.clientWidth,
      panel.getBoundingClientRect().right - scroller.getBoundingClientRect().right,
    );
  })).toBeLessThanOrEqual(121);
});
