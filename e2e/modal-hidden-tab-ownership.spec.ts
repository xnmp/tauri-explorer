/**
 * A window dialog mounted inside a hidden tab never owns input (#1959).
 *
 * Retained hidden tabs keep their panes mounted (#1173). A git-graph dialog
 * opened asynchronously, or one left open when a tab is opened without user
 * input (`tauri-explorer --new-tab`), mounted inside the hidden tab and took
 * window input ownership: nothing visible, every shortcut dead until Escape.
 */
import { test, expect, type Page } from "./fixtures";
import { waitForEntries, seedSettings } from "./helpers";

async function openGraph(page: Page) {
  await seedSettings(page, { enableGitGraph: true });
  await page.goto("/?path=/home/user/Documents/project");
  await waitForEntries(page);
  await page.keyboard.press("Control+Shift+p");
  await page.locator("input:focus").fill("Toggle Commit Graph");
  await page.keyboard.press("Enter");
  const view = page.locator('[data-testid="git-graph-view"]');
  await expect(view.locator(".commit-row").first()).toContainText("Uncommitted Changes");
  return view;
}

test("a PR dialog that resolves after a tab switch waits in its tab instead of locking input", async ({ page }) => {
  await page.addInitScript(() => {
    const control = ((window as any).__mockControl ??= {});
    control.latency = { git_pr_context: 1500 };
  });
  const view = await openGraph(page);
  await view.locator(".ref-branch", { hasText: /^\s*release\b/ }).first().click({ button: "right" });
  await page.getByTestId("git-graph-menu").getByRole("menuitem", { name: /Create pull request…/ }).click();
  await page.keyboard.press("Control+t");
  await expect(page.locator(".tab")).toHaveCount(2);

  // The dialog resolves in the hidden tab: it may mount there, but it must
  // not take input. A further new-tab shortcut still works.
  await expect(page.locator(".pane-tree.retained [role=dialog]")).toHaveCount(1, { timeout: 5000 });
  // Nor does it lift the window body over the title/status bars (#1859).
  await expect(page.locator("html")).not.toHaveAttribute("data-window-overlay-open", /.*/);
  await page.keyboard.press("Control+t");
  await expect(page.locator(".tab")).toHaveCount(3);

  // Back in the tab that asked, the dialog is shown and owns input.
  await page.locator(".tab").first().click();
  await expect(page.locator(".pane-tree:not(.retained) [role=dialog]")).toBeVisible();
  await page.screenshot({ path: "screenshots/fix/modal-hidden-tab-ownership/pr-dialog-after-return.png", animations: "disabled" });
  await page.keyboard.press("Escape");
  await expect(page.locator("[role=dialog]")).toHaveCount(0);
});

test("a tab opened without user input while a graph dialog is open leaves shortcuts working", async ({ page }) => {
  const view = await openGraph(page);
  await view.locator(".commit-row", { hasText: "Hotfix: crash on empty input" }).locator(".ref-pr").click();
  await view.locator('[data-testid="git-graph-pr-detail"]').getByRole("button", { name: "Merge PR", exact: true }).click();
  await expect(page.getByRole("dialog", { name: "Merge pull request" })).toBeVisible();

  // Same call native-launch.ts makes for `tauri-explorer --new-tab PATH`.
  await page.evaluate(async () => {
    const modulePath = "/src/lib/state/window-tabs.svelte.ts";
    const { windowTabsManager } = await import(/* @vite-ignore */ modulePath);
    windowTabsManager.createTab("/home/user");
  });
  await expect(page.locator(".tab")).toHaveCount(2);
  await page.keyboard.press("Control+t");
  await expect(page.locator(".tab")).toHaveCount(3);

  // The dialog kept its state in the tab it belongs to.
  await page.locator(".tab").first().click();
  await expect(page.getByRole("dialog", { name: "Merge pull request" })).toBeVisible();
});
