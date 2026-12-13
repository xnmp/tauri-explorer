import { test, expect } from "./fixtures";
import { waitForEntries, runPaletteCommand, pressShortcut } from "./helpers";

// #2144: after a palette view switch the list must keep taking keyboard input.
for (const [label, mode] of [["List View", "list"], ["Tiles View", "tiles"]] as const) {
  test(`type-ahead and Ctrl+C work after palette switch to ${mode}`, async ({ page }) => {
    await page.goto("/?path=/home/user");
    await waitForEntries(page);
    await runPaletteCommand(page, label);
    await expect(page.locator(".file-list")).toHaveAttribute("data-view", mode);

    await expect(page.locator(".file-list .entry-item:focus")).toHaveCount(1);
    await page.keyboard.type("notes");
    await expect(page.locator(".entry-item[aria-selected='true']")).toHaveText(/notes\.md/);

    await pressShortcut(page, "c", { ctrlKey: true });
    await expect(page.locator(".toast.clipboard")).toContainText("notes.md");
    await page.screenshot({ path: `screenshots/fix/view-switch-keys/${mode}-typeahead.png` });
  });
}
