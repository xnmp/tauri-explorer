/**
 * System file-picker mode (?picker=...) — Explorer-based portal FileChooser UI.
 * Reuses Sidebar (with bookmarks), 1-layer MillerColumns, NavigationBar
 * (breadcrumbs + BreadcrumbAutocomplete + Ctrl+F FilterBar), FileList, and
 * PickerQuickOpen inside an ephemeral session.
 */

import { test, expect, type Page } from "./fixtures";
import { MOCK_LOCAL_KEYS } from "../src/lib/api/mock-control";

async function readResponse(page: Page): Promise<{ token: string; paths: string[]; cancelled: boolean }> {
  await expect
    .poll(() => page.evaluate((key) => localStorage.getItem(key), MOCK_LOCAL_KEYS.pickerResponse), {
      timeout: 3000,
    })
    .not.toBeNull();
  const raw = await page.evaluate((key) => localStorage.getItem(key), MOCK_LOCAL_KEYS.pickerResponse);
  return JSON.parse(raw!);
}

function entryRow(page: Page, name: string) {
  return page.locator(".file-list .entry-item", { hasText: name });
}

async function openAddressInput(page: Page) {
  await page.keyboard.press("Control+l");
  const input = page.locator(".navigation-bar .path-input");
  await expect(input).toBeVisible();
  return input;
}

test.describe("File picker mode", () => {
  for (const key of ["explorer-recent-files", "explorer-frecency"]) {
    test(`malformed ${key} does not prevent selecting a file`, async ({ page }) => {
      await page.addInitScript(k => localStorage.setItem(k, "null"), key);
      await page.goto("/?picker=open&token=malformed&folder=%2Fhome%2Fuser");
      await entryRow(page, "notes.md").dblclick();
      expect(await readResponse(page)).toMatchObject({ cancelled: false, paths: ["/home/user/notes.md"] });
    });
  }

  test("renders Explorer sidebar with bookmarks, 1 Miller column, address bar, and no status bar", async ({ page }) => {
    await page.addInitScript(() => {
      localStorage.setItem("explorer-bookmarks", JSON.stringify([
        { path: "/home/user/Documents/project", name: "My Project" },
      ]));
      localStorage.setItem("explorer-tabs", JSON.stringify({
        version: 3,
        tabs: [{ id: "saved-tab", kind: "explorer", layout: { type: "leaf", id: "p1" }, panes: { p1: { path: "/home/user/Pictures" } }, activePaneId: "p1" }],
        activeTabId: "saved-tab",
      }));
    });
    await page.goto("/?picker=open&token=t1&multiple=0&directory=0&folder=%2Fhome%2Fuser");

    await expect(page.locator(".picker")).toBeVisible();
    await expect(page.locator(".tab-area")).toHaveCount(0);
    await expect(page.locator('[data-region="status-bar"], .status-bar')).toHaveCount(0);

    // Real Explorer sidebar with bookmarks.
    await expect(page.locator(".sidebar")).toBeVisible();
    const bookmark = page.locator(".sidebar .nav-item", { hasText: "My Project" });
    await expect(bookmark).toBeVisible();

    // Miller column is collapsed by default.
    await expect(page.locator(".miller-columns")).toHaveCount(0);

    // Select button disabled while a folder is focused (first entry is a directory).
    const select = page.locator(".btn-select");
    await expect(select).toBeDisabled();

    // Clicking the bookmark navigates cleanly; toggling Miller shows 1 ancestor column (/home/user/Documents).
    await bookmark.click();
    await expect(entryRow(page, "README.md")).toBeVisible();
    await page.getByRole("button", { name: "Toggle Miller column" }).click();
    await expect(page.locator(".miller-columns .miller-col")).toHaveCount(1);
    await expect(page.locator('.miller-columns .miller-col[data-path="/home/user/Documents"]')).toBeVisible();

    // Clicking a file enables Select and confirms it.
    await entryRow(page, "README.md").click();
    await expect(select).toBeEnabled();
    await select.click();

    expect(await readResponse(page)).toMatchObject({
      token: "t1",
      cancelled: false,
      paths: ["/home/user/Documents/project/README.md"],
    });

    // Ephemeral picker session must not overwrite persisted explorer tabs.
    const persistedTabs = await page.evaluate(() => JSON.parse(localStorage.getItem("explorer-tabs")!));
    expect(persistedTabs.activeTabId).toBe("saved-tab");
    expect(persistedTabs.tabs[0].panes.p1.path).toBe("/home/user/Pictures");
  });

  test("defaults to List view and toggles sidebar, Miller column, and view modes locally", async ({ page }) => {
    await page.addInitScript(() => {
      localStorage.setItem("explorer-settings", JSON.stringify({ viewMode: "details", showSidebar: true, millerLayers: 0 }));
    });
    await page.goto("/?picker=open&token=controls&multiple=0&directory=0&folder=%2Fhome%2Fuser%2FDocuments");
    await expect(entryRow(page, "notes.md")).toBeVisible();

    const listBtn = page.getByRole("button", { name: "List view" });
    const detailsBtn = page.getByRole("button", { name: "Details view" });
    const tilesBtn = page.getByRole("button", { name: "Tiles view" });
    const sidebarBtn = page.getByRole("button", { name: "Toggle sidebar" });
    const millerBtn = page.getByRole("button", { name: "Toggle Miller column" });

    // Default view mode is List.
    await expect(listBtn).toHaveAttribute("aria-pressed", "true");
    await expect(page.locator(".file-list .list-view, .file-list .list-columns-view")).toBeVisible();

    // Switch to Details, then Tiles, then back to List.
    await detailsBtn.click();
    await expect(detailsBtn).toHaveAttribute("aria-pressed", "true");
    await expect(page.locator(".file-list .details-view")).toBeVisible();

    await tilesBtn.click();
    await expect(tilesBtn).toHaveAttribute("aria-pressed", "true");
    await expect(page.locator(".file-list .tiles-view, .file-list .tile-panels-view")).toBeVisible();

    await listBtn.click();
    await expect(listBtn).toHaveAttribute("aria-pressed", "true");
    await expect(page.locator(".file-list .list-view, .file-list .list-columns-view")).toBeVisible();

    // Collapse & expand sidebar.
    await expect(sidebarBtn).toHaveAttribute("aria-pressed", "true");
    await sidebarBtn.click();
    await expect(sidebarBtn).toHaveAttribute("aria-pressed", "false");
    await expect(page.locator(".sidebar")).toHaveCount(0);
    await sidebarBtn.click();
    await expect(sidebarBtn).toHaveAttribute("aria-pressed", "true");
    await expect(page.locator(".sidebar")).toBeVisible();

    // Miller column starts collapsed and toggles on (1 column) & back off.
    await expect(millerBtn).toHaveAttribute("aria-pressed", "false");
    await expect(page.locator(".miller-columns")).toHaveCount(0);
    await millerBtn.click();
    await expect(millerBtn).toHaveAttribute("aria-pressed", "true");
    await expect(page.locator(".miller-columns .miller-col")).toHaveCount(1);
    await millerBtn.click();
    await expect(millerBtn).toHaveAttribute("aria-pressed", "false");
    await expect(page.locator(".miller-columns")).toHaveCount(0);

    // Picker toggles must not mutate persisted Explorer settings.
    const saved = await page.evaluate(() => JSON.parse(localStorage.getItem("explorer-settings")!));
    expect(saved.viewMode).toBe("details");
    expect(saved.showSidebar).toBe(true);
    expect(saved.millerLayers).toBe(0);
  });

  test("remembers sidebar and Miller column expand/collapse state across picker openings (#2103)", async ({ page }) => {
    await page.goto("/?picker=open&token=persist-1&multiple=0&directory=0&folder=%2Fhome%2Fuser%2FDocuments");
    await expect(entryRow(page, "notes.md")).toBeVisible();

    const sidebarBtn = page.getByRole("button", { name: "Toggle sidebar" });
    const millerBtn = page.getByRole("button", { name: "Toggle Miller column" });

    // Collapse sidebar and expand Miller column.
    await sidebarBtn.click();
    await millerBtn.click();
    await expect(page.locator(".sidebar")).toHaveCount(0);
    await expect(page.locator(".miller-columns .miller-col")).toHaveCount(1);

    // Opening a fresh picker window restores the remembered panel states.
    await page.goto("/?picker=open&token=persist-2&multiple=0&directory=0&folder=%2Fhome%2Fuser%2FDocuments");
    await expect(entryRow(page, "notes.md")).toBeVisible();
    await expect(sidebarBtn).toHaveAttribute("aria-pressed", "false");
    await expect(page.locator(".sidebar")).toHaveCount(0);
    await expect(millerBtn).toHaveAttribute("aria-pressed", "true");
    await expect(page.locator(".miller-columns .miller-col")).toHaveCount(1);
    await expect(page.locator('.miller-columns .miller-col[data-path="/home/user"]')).toBeVisible();
  });

  test("stays within the viewport and scrolls to the bottom under root CSS zoom (#2102)", async ({ page }) => {
    await page.setViewportSize({ width: 900, height: 560 });
    await page.addInitScript(() => {
      localStorage.setItem("explorer-settings", JSON.stringify({ zoomLevel: 125 }));
      const now = Date.now();
      localStorage.setItem("explorer-frecency", JSON.stringify([
        { path: "/home/user/Recent1", accesses: [now - 1000] },
        { path: "/home/user/Recent2", accesses: [now - 2000] },
        { path: "/home/user/Recent3", accesses: [now - 3000] },
        { path: "/home/user/Recent4", accesses: [now - 4000] },
        { path: "/home/user/Recent5", accesses: [now - 5000] },
        { path: "/home/user/Recent6", accesses: [now - 6000] },
      ]));
    });
    await page.goto("/?picker=open&token=zoom&multiple=0&directory=0&folder=%2Fhome%2Fuser%2FDocuments%2Fproject");
    await expect(entryRow(page, "README.md")).toBeVisible();

    // Picker action bar must stay inside the viewport (not clipped off the bottom by 100vh * zoom).
    const actionsBox = await page.locator(".picker-actions").boundingBox();
    expect(actionsBox).not.toBeNull();
    expect(actionsBox!.y + actionsBox!.height).toBeLessThanOrEqual(560.5);

    // Sidebar scrolls all the way to the 6th Recent item and keeps it visible.
    const lastRecent = page.locator(".sidebar .recent-item", { hasText: "Recent6" });
    await lastRecent.scrollIntoViewIfNeeded();
    const recentBox = await lastRecent.boundingBox();
    expect(recentBox).not.toBeNull();
    expect(recentBox!.y + recentBox!.height).toBeLessThanOrEqual(actionsBox!.y + 1);
  });

  test("address bar supports BreadcrumbAutocomplete when typing", async ({ page }) => {
    await page.goto("/?picker=open&token=ac1&multiple=0&directory=0&folder=%2Fhome%2Fuser");
    await expect(entryRow(page, "Documents")).toBeVisible();

    const input = await openAddressInput(page);
    await expect(input).toHaveValue("/home/user");

    // Type a partial path and verify autocomplete suggestions appear.
    await input.fill("/home/user/Doc");
    const suggestion = page.locator(".suggestions-dropdown .suggestion-item", { hasText: "Documents" });
    await expect(suggestion).toBeVisible();

    // Tab completes the suggestion and Enter navigates into it.
    await input.press("Tab");
    await expect(input).toHaveValue("/home/user/Documents/");
    await input.press("Enter");

    await expect(entryRow(page, "notes.md")).toBeVisible();
    await expect(page.locator(".navigation-bar")).toContainText("Documents");
  });

  test("Escape in address bar closes autocomplete before cancelling the picker", async ({ page }) => {
    await page.goto("/?picker=open&token=ac-esc&multiple=0&directory=0&folder=%2Fhome%2Fuser");
    await expect(entryRow(page, "Documents")).toBeVisible();

    const input = await openAddressInput(page);
    await input.fill("/home/user/Doc");
    await expect(page.locator(".suggestions-dropdown")).toBeVisible();

    // 1st Escape closes suggestions; 2nd exits edit mode — picker stays open.
    await input.press("Escape");
    await expect(page.locator(".suggestions-dropdown")).toHaveCount(0);
    await expect(input).toBeVisible();
    await input.press("Escape");
    await expect(input).toHaveCount(0);
    expect(await page.evaluate(key => localStorage.getItem(key), MOCK_LOCAL_KEYS.pickerResponse)).toBeNull();
  });

  test("double-clicking a directory navigates (1 Miller column); double-clicking a file confirms", async ({ page }) => {
    await page.goto("/?picker=open&token=t2&multiple=0&directory=0&folder=%2Fhome%2Fuser");
    await expect(entryRow(page, "Documents")).toBeVisible();

    await entryRow(page, "Documents").dblclick();
    await expect(entryRow(page, "notes.md")).toBeVisible();
    await page.getByRole("button", { name: "Toggle Miller column" }).click();
    await expect(page.locator(".miller-columns .miller-col")).toHaveCount(1);
    await expect(page.locator('.miller-columns .miller-col[data-path="/home/user"]')).toBeVisible();

    // Clicking a sibling in the Miller column switches folders cleanly.
    await page.locator('.miller-columns .col-entry[data-path="/home/user/Downloads"]').click();
    await expect(page.locator(".navigation-bar")).toContainText("Downloads");

    // Navigate back to Documents via Miller column and double-click notes.md to confirm.
    await page.locator('.miller-columns .col-entry[data-path="/home/user/Documents"]').click();
    await entryRow(page, "notes.md").dblclick();

    expect(await readResponse(page)).toMatchObject({
      token: "t2",
      cancelled: false,
      paths: ["/home/user/Documents/notes.md"],
    });
  });

  test("directory mode lists only folders and selects the current directory", async ({ page }) => {
    await page.goto("/?picker=open&token=t3&multiple=0&directory=1&folder=%2Fhome%2Fuser");
    await expect(entryRow(page, "Documents")).toBeVisible();

    // Files are hidden in directory mode.
    await expect(entryRow(page, "notes.md")).toHaveCount(0);

    await entryRow(page, "Documents").dblclick();
    await expect(page.locator(".selection-hint")).toHaveText("/home/user/Documents");
    await page.locator(".btn-select").click();

    expect(await readResponse(page)).toMatchObject({
      token: "t3",
      cancelled: false,
      paths: ["/home/user/Documents"],
    });
  });

  test("save mode joins the typed name with the current directory", async ({ page }) => {
    await page.goto(
      "/?picker=save&token=t4&multiple=0&directory=0&folder=%2Fhome%2Fuser&name=download.bin",
    );
    await expect(entryRow(page, "notes.md")).toBeVisible();

    const nameInput = page.locator(".name-input");
    await expect(nameInput).toHaveValue("download.bin");
    await nameInput.fill("renamed.bin");
    await page.locator(".btn-select").click();

    expect(await readResponse(page)).toMatchObject({
      token: "t4",
      cancelled: false,
      paths: ["/home/user/renamed.bin"],
    });
  });

  test("Escape cancels the request", async ({ page }) => {
    await page.goto("/?picker=open&token=t5&multiple=0&directory=0&folder=%2Fhome%2Fuser");
    await expect(page.locator(".picker")).toBeVisible();

    await page.keyboard.press("Escape");

    expect(await readResponse(page)).toMatchObject({ token: "t5", cancelled: true, paths: [] });
  });

  test("Ctrl+F filters the current folder and Escape clears it without cancelling", async ({ page }) => {
    await page.goto("/?picker=open&token=filter&folder=%2Fhome%2Fuser");
    await expect(entryRow(page, "notes.md")).toBeVisible();
    await page.keyboard.press("Control+f");
    const filter = page.locator(".filter-bar .filter-input");
    await expect(filter).toBeFocused();
    await filter.fill("NOTES");
    await expect(page.locator(".file-list .entry-item")).toHaveCount(1);
    await filter.press("Escape");
    await expect(filter).toHaveCount(0);
    await expect(entryRow(page, "Documents")).toBeVisible();
    expect(await page.evaluate(key => localStorage.getItem(key), MOCK_LOCAL_KEYS.pickerResponse)).toBeNull();
    await page.keyboard.press("Control+f");
    await expect(filter).toBeFocused();
    await filter.fill("notes");
    await filter.press("Enter");
    await page.keyboard.press("Enter");
    expect(await readResponse(page)).toMatchObject({ cancelled: false, paths: ["/home/user/notes.md"] });
  });

  test("typing selects a folder and Enter navigates before picking a file", async ({ page }) => {
    await page.goto("/?picker=open&token=typing&folder=%2Fhome%2Fuser");
    await expect(entryRow(page, "Documents")).toBeVisible();
    await page.keyboard.press("d");
    await page.keyboard.press("Enter");
    await expect(entryRow(page, "notes.md")).toBeVisible();
    await expect(page.locator(".navigation-bar")).toContainText("Documents");
    await page.keyboard.press("n");
    await page.keyboard.press("Enter");
    expect(await readResponse(page)).toMatchObject({ token: "typing", cancelled: false, paths: ["/home/user/Documents/notes.md"] });
  });

  test("typing a longer prefix scrolls its matching file into view", async ({ page }) => {
    await page.goto("/?picker=open&token=prefix&folder=%2Fperf%2Fhuge-500");
    await expect(page.locator(".file-list .entry-item").first()).toBeVisible();
    await page.keyboard.type("file-00499");
    const match = entryRow(page, "file-00499.html");
    await expect(match).toBeFocused();
    await page.keyboard.press("Enter");
    const response = await readResponse(page);
    expect(response.paths).toEqual(["/perf/huge-500/file-00499.html"]);
  });

  test("extension filter hides unrelated files while folders remain navigable", async ({ page }) => {
    await page.goto("/?picker=open&token=filtered&folder=%2Fhome%2Fuser&extension=MD");
    await expect(entryRow(page, "notes.md")).toBeVisible();
    await expect(entryRow(page, "readme.txt")).toHaveCount(0);
    await entryRow(page, "Documents").dblclick();
    await entryRow(page, "notes.md").dblclick();
    expect(await readResponse(page)).toMatchObject({ token: "filtered", cancelled: false, paths: ["/home/user/Documents/notes.md"] });
  });

  test("a history file deleted after Quick Open appears is not confirmed", async ({ page }) => {
    await page.addInitScript(() => {
      localStorage.setItem("explorer-recent-files", JSON.stringify([{ name: "notes.md", path: "/home/user/notes.md", kind: "file", timestamp: Date.now() }]));
      let observations = 0;
      (globalThis as unknown as { __mockControl: { checkPathsExist: (paths: string[]) => boolean[] } }).__mockControl = {
        checkPathsExist: paths => {
          if (paths.includes("/home/user/notes.md")) {
            observations++;
            document.documentElement.dataset.historyObservation = String(observations);
          }
          return paths.map(path => path !== "/home/user/notes.md" || observations === 1);
        },
      };
    });
    await page.goto("/?picker=open&token=deleted&folder=%2Fhome%2Fuser");
    await expect(page.locator(".picker")).toBeVisible();
    await page.keyboard.press("Control+p");
    await expect(page.locator("html")).toHaveAttribute("data-history-observation", "1");
    const result = page.locator('[data-testid="picker-quick-open"] .pqo-result', { hasText: "notes.md" });
    await result.click();
    await expect(page.locator(".toast.error")).toContainText("no longer exists");
    expect(await page.evaluate(key => localStorage.getItem(key), MOCK_LOCAL_KEYS.pickerResponse)).toBeNull();
  });

  test("a remembered file replaced by a directory is not uploaded", async ({ page }) => {
    await page.addInitScript(() => localStorage.setItem("explorer-recent-files", JSON.stringify([
      { name: "Documents", path: "/home/user/Documents", kind: "file", timestamp: Date.now() },
    ])));
    await page.goto("/?picker=open&token=changed-kind&folder=%2Fhome%2Fuser");
    await expect(page.locator(".picker")).toBeVisible();
    await page.keyboard.press("Control+p");
    await page.locator(".pqo-result", { hasText: "Documents" }).click();
    await expect(page.locator(".toast.error")).toContainText("changed type");
    expect(await page.evaluate(key => localStorage.getItem(key), MOCK_LOCAL_KEYS.pickerResponse)).toBeNull();
  });

  test("a delayed history folder pick cannot undo newer navigation", async ({ page }) => {
    await page.addInitScript(() => {
      localStorage.setItem("explorer-recent-files", JSON.stringify([
        { name: "Documents", path: "/home/user/Documents", kind: "directory", timestamp: Date.now() },
      ]));
      let observations = 0;
      const control = globalThis as unknown as { __mockControl: { checkPathsExist: (paths: string[]) => boolean[] | Promise<boolean[]> }; releasePickerValidation: () => void };
      control.__mockControl = { checkPathsExist: paths => {
        if (paths.includes("/home/user/Documents") && ++observations > 1) {
          document.documentElement.dataset.validationPending = "true";
          return new Promise(resolve => { control.releasePickerValidation = () => {
            document.documentElement.dataset.validationPending = "false";
            resolve(paths.map(() => true));
          }; });
        }
        return paths.map(() => true);
      } };
    });
    await page.goto("/?picker=open&token=stale-navigation&folder=%2Fhome%2Fuser");
    await expect(entryRow(page, "Downloads")).toBeVisible();
    await page.keyboard.press("Control+p");
    await page.locator(".pqo-result", { hasText: "Documents" }).click();
    await expect(page.locator("html")).toHaveAttribute("data-validation-pending", "true");
    await entryRow(page, "Downloads").dblclick();
    await expect(page.locator(".navigation-bar")).toContainText("Downloads");
    await page.evaluate(() => (globalThis as unknown as { releasePickerValidation: () => void }).releasePickerValidation());
    await expect(page.locator("html")).toHaveAttribute("data-validation-pending", "false");
    await expect(page.locator(".navigation-bar")).toContainText("Downloads");
  });

  test("Ctrl+P refreshes history written by another window and preserves it on pick", async ({ page }) => {
    await page.goto("/?picker=open&token=history-reader&folder=%2Fhome%2Fuser");
    await expect(entryRow(page, "notes.md")).toBeVisible();
    const writer = await page.context().newPage();
    await writer.goto("/?picker=open&token=history-writer&folder=%2Fhome%2Fuser");
    await entryRow(writer, "notes.md").dblclick();
    await readResponse(writer);
    await writer.close();
    await page.keyboard.press("Control+p");
    const overlay = page.locator('[data-testid="picker-quick-open"]');
    await expect(overlay.locator(".pqo-result", { hasText: "notes.md" })).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(overlay).not.toBeVisible();
    await page.evaluate(key => localStorage.removeItem(key), MOCK_LOCAL_KEYS.pickerResponse);
    await entryRow(page, "readme.txt").dblclick();
    expect(await readResponse(page)).toMatchObject({ token: "history-reader", paths: ["/home/user/readme.txt"] });
    const history = await page.evaluate(() => JSON.parse(localStorage.getItem("explorer-recent-files")!));
    expect(history.map((entry: { path: string }) => entry.path)).toEqual(expect.arrayContaining(["/home/user/notes.md", "/home/user/readme.txt"]));
  });

  test("Ctrl+P shows recent files and frequent folders without typing", async ({ page }) => {
    await page.addInitScript(() => {
      localStorage.setItem("explorer-recent-files", JSON.stringify([{ name: "notes.md", path: "/home/user/Documents/notes.md", kind: "file", timestamp: Date.now() }]));
      localStorage.setItem("explorer-frecency", JSON.stringify([{ path: "/home/user/Documents", accesses: [Date.now(), Date.now()] }]));
    });
    await page.goto("/?picker=open&token=history&folder=%2Fhome%2Fuser");
    await expect(entryRow(page, "notes.md")).toBeVisible();
    await page.keyboard.press("n");
    await expect(entryRow(page, "notes.md")).toBeFocused();
    await page.keyboard.press("Control+p");
    const overlay = page.locator('[data-testid="picker-quick-open"]');
    await expect(overlay.locator(".pqo-result", { hasText: "notes.md" })).toBeVisible();
    await overlay.locator(".pqo-result").filter({ has: page.locator(".pqo-name", { hasText: /^Documents$/ }) }).click();
    await expect(overlay).not.toBeVisible();
    await expect(page.locator(".navigation-bar")).toContainText("Documents");
    await expect(entryRow(page, "notes.md")).toBeVisible();
    await page.keyboard.press("Control+p");
    await overlay.locator(".pqo-result", { hasText: "notes.md" }).click();
    expect(await readResponse(page)).toMatchObject({ cancelled: false, paths: ["/home/user/Documents/notes.md"] });
  });

  test("reports a failed picker import in the portal window", async ({ page }) => {
    await page.route("**/FilePicker.svelte*", (route) => route.abort());
    await page.goto("/?picker=open&token=failed&folder=%2Fhome%2Fuser");
    await expect(page.locator(".toast", { hasText: "Could not load File Picker" })).toBeVisible();
    await expect(page.locator(".picker")).toHaveCount(0);
    await expect(page.locator(".tab-area")).toHaveCount(0);
  });

  test("preserves Windows drive and UNC roots through navigation and selection", async ({ page }) => {
    const driveFolder = "C:\\Users\\runneradmin\\picker-fixture";
    const uncFolder = "\\\\server\\share\\folder";
    await page.goto("/?picker=open&token=windows-paths&multiple=0&directory=1&folder=%2Fhome%2Fuser");
    await expect(page.locator(".picker")).toBeVisible();

    await page.evaluate(async ([drive, unc]) => {
      const load = new Function("return import('/src/lib/api/mock-fixtures.ts')");
      const { mockFiles } = await load();
      const driveEntry = [{ name: "picker-fixture", path: drive, kind: "directory", size: 0, modified: "2026-01-01T00:00:00Z" }];
      const uncEntry = [{ name: "folder", path: unc, kind: "directory", size: 0, modified: "2026-01-01T00:00:00Z" }];
      // Seed both separator styles so the mock resolves on Linux and Windows hosts alike.
      for (const key of ["C:\\Users\\runneradmin", "C:/Users/runneradmin"]) mockFiles[key] = driveEntry;
      for (const key of [drive, drive.replace(/\\/g, "/")]) mockFiles[key] = [];
      for (const key of ["\\\\server\\share", "//server/share"]) mockFiles[key] = uncEntry;
      for (const key of [unc, unc.replace(/\\/g, "/")]) mockFiles[key] = [];
    }, [driveFolder, uncFolder]);

    await page.getByRole("button", { name: "Toggle Miller column" }).click();
    const input = await openAddressInput(page);
    await input.fill(driveFolder);
    await input.press("Enter");
    await expect(page.locator(".miller-columns .miller-col")).toHaveCount(1);
    await expect(page.locator('.miller-columns .miller-col[data-path="C:\\\\Users\\\\runneradmin"]')).toBeVisible();

    await page.locator(".btn-select").click();
    const driveResponse = await readResponse(page);
    expect(driveResponse).toMatchObject({ token: "windows-paths", cancelled: false });
    expect(driveResponse.paths[0].replace(/\\/g, "/")).toBe("C:/Users/runneradmin/picker-fixture");

    await page.evaluate((key) => localStorage.removeItem(key), MOCK_LOCAL_KEYS.pickerResponse);
    const uncInput = await openAddressInput(page);
    await uncInput.fill(uncFolder);
    await uncInput.press("Enter");

    await expect(page.locator(".miller-columns .miller-col")).toHaveCount(1);
    await expect(page.locator('.miller-columns .miller-col[data-path="\\\\\\\\server\\\\share"]')).toBeVisible();
    await page.locator(".btn-select").click();
    const uncResponse = await readResponse(page);
    expect(uncResponse).toMatchObject({ token: "windows-paths", cancelled: false });
    expect(uncResponse.paths[0].replace(/\\/g, "/")).toBe("//server/share/folder");
  });
});

test.describe("Picker quick open (#190)", () => {
  test("package matches survive more unrelated hits than the search limit", async ({ page }) => {
    await page.goto("/?picker=open&token=package-search&folder=%2Fhome%2Fuser&extension=teplugin");
    await expect(page.locator(".picker")).toBeVisible();
    await page.evaluate(async () => {
      const load = new Function("return import('/src/lib/api/mock-fixtures.ts')");
      const { mockFiles } = await load();
      const file = (name: string, folder: string) => ({ name, path: `${folder}/${name}`, kind: "file", size: 1, modified: "2026-01-01T00:00:00Z" });
      mockFiles["/home/user"].push(...Array.from({ length: 150 }, (_, i) => file(`plugin-${i}.txt`, "/home/user")));
      mockFiles["/home/user/Documents"].push(file("TraceExplorer.TEPLUGIN", "/home/user/Documents"));
    });
    await page.keyboard.press("Control+p");
    const overlay = page.locator('[data-testid="picker-quick-open"]');
    await overlay.locator("input").fill("plugin");
    await expect(overlay.locator(".pqo-result", { hasText: "TraceExplorer.TEPLUGIN" })).toBeVisible();
    await expect(overlay.locator(".pqo-result", { hasText: ".txt" })).toHaveCount(0);
    await overlay.locator(".pqo-result", { hasText: "TraceExplorer.TEPLUGIN" }).click();
    expect(await readResponse(page)).toMatchObject({ token: "package-search", cancelled: false, paths: ["/home/user/Documents/TraceExplorer.TEPLUGIN"] });
  });

  test("quick open respects the same extension filter before confirming a result", async ({ page }) => {
    await page.goto("/?picker=open&token=filtered-search&folder=%2Fhome%2Fuser&extension=md");
    await expect(page.locator(".picker")).toBeVisible();
    await page.keyboard.press("Control+p");
    const overlay = page.locator('[data-testid="picker-quick-open"]');
    await overlay.locator("input").fill("readme");
    await expect(overlay.locator(".pqo-result", { hasText: "README.md" }).first()).toBeVisible();
    await expect(overlay.locator(".pqo-result", { hasText: "readme.txt" })).toHaveCount(0);
    await overlay.locator("input").fill("notes");
    await overlay.locator(".pqo-result", { hasText: "notes.md" }).first().click();
    expect(await readResponse(page)).toMatchObject({ token: "filtered-search", cancelled: false });
    expect((await readResponse(page)).paths[0]).toMatch(/notes\.md$/);
  });

  test("Ctrl+P fuzzy-finds a file and picking it responds immediately", async ({ page }) => {
    await page.goto("/?picker=open&token=qo1&multiple=0&directory=0&folder=%2Fhome%2Fuser");
    await expect(page.locator(".picker")).toBeVisible();

    await page.keyboard.press("Control+p");
    const overlay = page.locator('[data-testid="picker-quick-open"]');
    await expect(overlay).toBeVisible();

    await page.locator("input:focus").fill("notes");
    const hit = overlay.locator(".pqo-result", { hasText: "notes.md" }).first();
    await expect(hit).toBeVisible();
    await page.keyboard.press("Enter");

    const response = await readResponse(page);
    expect(response.cancelled).toBe(false);
    expect(response.paths[0]).toMatch(/notes\.md$/);
  });

  test("quick open in save mode prefills the name instead of responding", async ({ page }) => {
    await page.goto(
      "/?picker=save&token=qo2&multiple=0&directory=0&folder=%2Fhome%2Fuser&name=untitled.txt",
    );
    await expect(page.locator(".picker")).toBeVisible();
    await page.keyboard.press("Control+p");
    const overlay = page.locator('[data-testid="picker-quick-open"]');
    await expect(overlay).toBeVisible();
    await overlay.locator("input").fill("notes");
    await overlay.locator(".pqo-result", { hasText: "notes.md" }).first().click();

    await expect(overlay).not.toBeVisible();
    await expect(page.locator(".name-input")).toHaveValue("notes.md");
  });
});
