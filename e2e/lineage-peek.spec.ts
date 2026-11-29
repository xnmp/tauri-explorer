/**
 * Lineage peek (#1431): a provider's lineage groups each file's edits under
 * it in Details through Folder Peek. A + B were merged into m; A was edited
 * into c and d.
 */
import { expect, test, type Page } from "./fixtures";
import { waitForEntries, HOME_URL } from "./helpers";
import { captureEvidence } from "./evidence-shots";

const root = "/lineage-peek";
const P = (name: string) => `${root}/${name}`;
const pane = ".pane-tree:not(.retained)";
const rows = (page: Page, name: string) => page.locator(`${pane} .entry-item[data-path="${P(name)}"]`);
const LINEAGE = { "c.png": ["A.png"], "d.png": ["A.png"], "m.png": ["A.png", "B.png"] };

async function start(page: Page, mode: "details" | "list" | "tiles" = "details", options: { delay?: number; carets?: boolean; pending?: Record<string, string[]>; empty?: boolean; thumbnails?: boolean } = {}) {
  await page.goto(HOME_URL);
  await waitForEntries(page);
  await page.evaluate(async ({ root, lineage, mode, delay, carets, pending, empty, thumbnails }) => {
    if (carets !== null || thumbnails) {
      const { settingsStore } = await import("/src/lib/state/settings.svelte.ts");
      settingsStore.update({ ...(carets !== null && { folderPeekCarets: carets }), ...(thumbnails && { rowThumbnails: true }) });
    }
    const { mockFiles } = await import("/src/lib/api/mock-fixtures.ts");
    const at = Date.UTC(2026, 0, 1);
    const file = (name: string, size = 4096) => ({ name, path: `${root}/${name}`, kind: "file" as const, size, modified: new Date(at).toISOString() });
    mockFiles[root] = empty ? [] : ["A.png", "B.png", "c.png", "d.png", "m.png", "notes.txt"].map(name => file(name));
    const provider = await import("/src/test-support/lineage-provider.ts");
    provider.install(root, lineage, { delay, pending });
    const { windowTabsManager } = await import("/src/lib/state/window-tabs.svelte.ts");
    const explorer = windowTabsManager.getActiveExplorer()!;
    explorer.setViewMode(mode);
    await explorer.navigateTo(root, { autoEnterSingleSubdir: false });
  }, { root, lineage: LINEAGE, mode, delay: options.delay ?? 0, carets: options.carets ?? null, pending: options.pending, empty: options.empty ?? false, thumbnails: options.thumbnails ?? false });
}

async function explorerCall(page: Page, method: "selectWithEdits" | "collapseAllPeeks") {
  await page.evaluate(async method => {
    const { windowTabsManager } = await import("/src/lib/state/window-tabs.svelte.ts");
    await windowTabsManager.getActiveExplorer()![method]();
  }, method);
}

const level = (locator: ReturnType<Page["locator"]>) => locator.locator("xpath=..").getAttribute("aria-level");

test.afterEach(async ({ page }) => {
  await page.evaluate(async () => (await import("/src/test-support/lineage-provider.ts")).uninstall()).catch(() => {});
});

test("groups edits under their parents, with a merge output under each parent", async ({ page }) => {
  await start(page);
  // Depth 0 holds the roots and ordinary files only.
  await expect(rows(page, "A.png")).toBeVisible();
  await expect(rows(page, "notes.txt")).toBeVisible();
  await expect(rows(page, "c.png")).toHaveCount(0);
  await expect(rows(page, "m.png")).toHaveCount(0);

  await rows(page, "A.png").getByRole("button", { name: "Expand A.png", exact: true }).click();
  const groupOfA = page.locator(`${pane} [data-lineage-group="group:${P("A.png")}|${P("B.png")}"]`);
  await expect(groupOfA).toBeVisible();
  await expect(groupOfA).toContainText("with B.png");
  await expect(rows(page, "c.png")).toBeVisible();
  expect(await level(rows(page, "c.png"))).toBe("2");
  // A's group opens with A: m sits beneath it, one level deeper.
  await expect(rows(page, "m.png")).toHaveCount(1);
  expect(await level(rows(page, "m.png"))).toBe("3");

  await rows(page, "B.png").getByRole("button", { name: "Expand B.png", exact: true }).click();
  await expect(page.locator(`${pane} [data-lineage-group="group:${P("B.png")}|${P("A.png")}"]`)).toContainText("with A.png");
  await expect(rows(page, "m.png")).toHaveCount(2);

  // Group rows come before direct children, and are not files.
  const order = await page.locator(`${pane} [role="row"]`).evaluateAll(elements => elements.map(element =>
    element.querySelector("[data-lineage-group]")?.textContent?.trim().replace(/\s+/g, " ")
    ?? element.querySelector(".entry-item")?.getAttribute("data-path")?.split("/").pop()));
  expect(order).toEqual(["A.png", "with B.png 1", "m.png", "c.png", "d.png", "B.png", "with A.png 1", "m.png", "notes.txt"]);

  // Selecting one occurrence highlights both; the status bar counts the file once.
  await rows(page, "m.png").nth(1).click();
  await expect(rows(page, "m.png").nth(0)).toHaveClass(/selected/);
  await expect(rows(page, "m.png").nth(1)).toHaveClass(/selected/);
  const selected = await page.evaluate(async () => (await import("/src/lib/state/window-tabs.svelte.ts")).windowTabsManager.getActiveExplorer()!.getSelectedEntries().map(entry => entry.name));
  expect(selected).toEqual(["m.png"]);
  // The cursor is the clicked (second) occurrence: only it is the tab stop.
  await expect(rows(page, "m.png").nth(1)).toHaveAttribute("tabindex", "0");
  await expect(rows(page, "m.png").nth(0)).toHaveAttribute("tabindex", "-1");
  await page.screenshot({ path: "screenshots/feat/lineage-peek/details-lineage.png" });

  // Collapsing B keeps the other occurrence selected (a path stays while any occurrence shows).
  await rows(page, "B.png").getByRole("button", { name: "Collapse B.png", exact: true }).click();
  await expect(rows(page, "m.png")).toHaveCount(1);
  await expect(rows(page, "m.png")).toHaveClass(/selected/);
  // A group row is not a file: clicking it toggles it and previews the parents it combines.
  await groupOfA.click();
  await expect(rows(page, "m.png")).toHaveCount(0);
  const target = await page.evaluate(async () => (await import("/src/lib/state/window-tabs.svelte.ts")).windowTabsManager.getActiveExplorer()!.previewTarget?.target);
  expect(target?.details).toEqual([{ label: "Parents", value: "A.png, B.png" }, { label: "Files", value: "1" }]);
});

test("Shift ranges follow the visible occurrences and skip group rows", async ({ page }) => {
  await start(page);
  await rows(page, "A.png").getByRole("button", { name: "Expand A.png", exact: true }).click();
  await rows(page, "B.png").getByRole("button", { name: "Expand B.png", exact: true }).click();
  await rows(page, "m.png").nth(1).click();
  await rows(page, "notes.txt").click({ modifiers: ["Shift"] });
  const selected = await page.evaluate(async () => [...(await import("/src/lib/state/window-tabs.svelte.ts")).windowTabsManager.getActiveExplorer()!.selectedPaths].sort());
  // From B's m down to notes: not A's children above.
  expect(selected).toEqual([P("m.png"), P("notes.txt")]);
  // ArrowUp from B's m walks to B (past the group row), not to A's m.
  await rows(page, "m.png").nth(1).click();
  await page.keyboard.press("ArrowUp");
  await expect(rows(page, "B.png")).toHaveClass(/selected/);
});

test("a name filter suspends grouping and matches show flat", async ({ page }) => {
  await start(page);
  await expect(rows(page, "m.png")).toHaveCount(0);
  await page.evaluate(async () => {
    const { windowTabsManager } = await import("/src/lib/state/window-tabs.svelte.ts");
    const explorer = windowTabsManager.getActiveExplorer()!;
    explorer.openFilter(); explorer.setFilter("m.");
  });
  await expect(rows(page, "m.png")).toHaveCount(1);
  expect(await level(rows(page, "m.png"))).toBe("1");
  await page.evaluate(async () => (await import("/src/lib/state/window-tabs.svelte.ts")).windowTabsManager.getActiveExplorer()!.closeFilter());
  await expect(rows(page, "m.png")).toHaveCount(0);
  await expect(rows(page, "A.png")).toBeVisible();
});

test("a new edit is held until the lineage knows it, never flashing at depth 0", async ({ page }) => {
  await start(page);
  await rows(page, "A.png").getByRole("button", { name: "Expand A.png", exact: true }).click();
  await expect(rows(page, "c.png")).toBeVisible();
  // Record every frame in which the new file is a depth-0 row.
  await page.evaluate(path => {
    const seen: string[] = [];
    (window as unknown as { __rootFlash: string[] }).__rootFlash = seen;
    const check = () => {
      const row = document.querySelector(`.pane-tree:not(.retained) .entry-item[data-path="${path}"]`);
      if (row && row.parentElement?.getAttribute("aria-level") === "1") seen.push("depth0");
      requestAnimationFrame(check);
    };
    requestAnimationFrame(check);
  }, P("n.png"));
  await page.evaluate(async ({ root }) => {
    const { mockFiles } = await import("/src/lib/api/mock-fixtures.ts");
    mockFiles[root] = [...mockFiles[root], { name: "n.png", path: `${root}/n.png`, kind: "file", size: 4096, modified: new Date().toISOString() }];
    const { windowTabsManager } = await import("/src/lib/state/window-tabs.svelte.ts");
    await windowTabsManager.getActiveExplorer()!.refresh({ silent: true });
    // The provider learns of the edit a little later, then signals `changed`.
    setTimeout(async () => (await import("/src/test-support/lineage-provider.ts")).update({
      "c.png": ["A.png"], "d.png": ["A.png"], "m.png": ["A.png", "B.png"], "n.png": ["A.png"],
    }), 120);
  }, { root });
  await expect(rows(page, "n.png")).toBeVisible();
  expect(await level(rows(page, "n.png"))).toBe("2");
  expect(await page.evaluate(() => (window as unknown as { __rootFlash: string[] }).__rootFlash)).toEqual([]);
});

test("an unknown arrival appears at depth 0 once the hold expires", async ({ page }) => {
  await start(page);
  await page.evaluate(async ({ root }) => {
    const { mockFiles } = await import("/src/lib/api/mock-fixtures.ts");
    mockFiles[root] = [...mockFiles[root], { name: "plain.txt", path: `${root}/plain.txt`, kind: "file", size: 1, modified: new Date().toISOString() }];
    const { windowTabsManager } = await import("/src/lib/state/window-tabs.svelte.ts");
    await windowTabsManager.getActiveExplorer()!.refresh({ silent: true });
  }, { root });
  await expect(rows(page, "plain.txt")).toBeVisible();
  expect(await level(rows(page, "plain.txt"))).toBe("1");
});

test("Select with Edits opens and selects every lineage descendant", async ({ page }) => {
  await start(page);
  await rows(page, "A.png").click();
  await explorerCall(page, "selectWithEdits");
  const selected = await page.evaluate(async () => [...(await import("/src/lib/state/window-tabs.svelte.ts")).windowTabsManager.getActiveExplorer()!.selectedPaths].sort());
  expect(selected).toEqual(["A.png", "c.png", "d.png", "m.png"].map(P));
  for (const name of ["c.png", "d.png", "m.png"]) await expect(rows(page, name).first()).toHaveClass(/selected/);
  // Ctrl+A stays at depth 0.
  await page.evaluate(async () => (await import("/src/lib/state/window-tabs.svelte.ts")).windowTabsManager.getActiveExplorer()!.selectAll());
  const all = await page.evaluate(async () => [...(await import("/src/lib/state/window-tabs.svelte.ts")).windowTabsManager.getActiveExplorer()!.selectedPaths].sort());
  expect(all).toEqual(["A.png", "B.png", "notes.txt"].map(P));
});

test("the View menu's Show traces turns grouping off for the pane", async ({ page }) => {
  await start(page);
  await expect(rows(page, "c.png")).toHaveCount(0);
  await page.locator(`${pane} .file-list .content`).click({ button: "right", position: { x: 400, y: 330 } });
  const option = page.getByRole("menuitemcheckbox", { name: "Show traces" });
  await expect(option).toHaveAttribute("aria-checked", "true");
  await page.screenshot({ path: "screenshots/feat/lineage-peek/view-menu-show-traces.png" });
  await option.click();
  await expect(rows(page, "c.png")).toBeVisible();
  expect(await level(rows(page, "m.png"))).toBe("1");
  expect(await page.evaluate(async () => (await import("/src/lib/state/window-tabs.svelte.ts")).windowTabsManager.getActiveExplorer()!.lineageHidden)).toEqual(["e2e.lineage"]);
});

test("first paint waits for a slow lineage instead of showing a flat listing", async ({ page }) => {
  await page.goto(HOME_URL);
  await waitForEntries(page);
  await page.evaluate(path => {
    const seen: string[] = [];
    (window as unknown as { __flat: string[] }).__flat = seen;
    const check = () => {
      if (document.querySelector(`.pane-tree:not(.retained) .entry-item[data-path="${path}"]`)) seen.push("flat");
      requestAnimationFrame(check);
    };
    requestAnimationFrame(check);
  }, P("c.png"));
  await page.evaluate(async ({ root, lineage }) => {
    const { mockFiles } = await import("/src/lib/api/mock-fixtures.ts");
    const file = (name: string) => ({ name, path: `${root}/${name}`, kind: "file" as const, size: 1, modified: new Date().toISOString() });
    mockFiles[root] = ["A.png", "B.png", "c.png", "d.png", "m.png"].map(file);
    (await import("/src/test-support/lineage-provider.ts")).install(root, lineage, { delay: 150 });
    const { windowTabsManager } = await import("/src/lib/state/window-tabs.svelte.ts");
    const explorer = windowTabsManager.getActiveExplorer()!;
    explorer.setViewMode("details");
    await explorer.navigateTo(root, { autoEnterSingleSubdir: false });
  }, { root, lineage: LINEAGE });
  await expect(rows(page, "A.png")).toBeVisible();
  await expect(rows(page, "c.png")).toHaveCount(0);
  expect(await page.evaluate(() => (window as unknown as { __flat: string[] }).__flat)).toEqual([]);
});

test("List shows an open lineage as a card with its group row", async ({ page }) => {
  await start(page, "list");
  await rows(page, "A.png").getByRole("button", { name: "Expand A.png", exact: true }).click();
  const card = page.locator(`${pane} [data-card-scroll][data-path="${P("A.png")}"]`);
  await expect(card.locator(`[data-lineage-group="group:${P("A.png")}|${P("B.png")}"]`)).toContainText("with B.png");
  for (const name of ["m.png", "c.png", "d.png"]) await expect(card.locator(`.entry-item[data-path="${P(name)}"]`)).toBeVisible();
  await page.screenshot({ path: "screenshots/feat/lineage-peek/list-lineage-card.png" });
});

test("Tiles opens lineage panels, and spatial keys keep each duplicate's own panel", async ({ page }) => {
  await start(page, "tiles");
  const tile = (name: string) => page.locator(`${pane} .tile-row .entry-item[data-path="${P(name)}"]`);
  await tile("A.png").getByRole("button", { name: "Expand A.png", exact: true }).click();
  await tile("B.png").getByRole("button", { name: "Expand B.png", exact: true }).click();
  const panelOf = (name: string) => page.locator(`${pane} .tile-panel[data-path="${P(name)}"]`);
  await expect(panelOf("A.png").locator(`.entry-item[data-path="${P("m.png")}"]`)).toBeVisible();
  await expect(panelOf("B.png").locator(`.entry-item[data-path="${P("m.png")}"]`)).toBeVisible();
  await page.screenshot({ path: "screenshots/feat/lineage-peek/tiles-lineage-panels.png" });
  const focusedPanel = () => page.evaluate(() => document.activeElement?.closest(".tile-panel")?.getAttribute("data-path") ?? null);
  // A's panel takes the band below the row, so B's opens above it.
  for (const [name, key] of [["A.png", "ArrowDown"], ["B.png", "ArrowUp"]] as const) {
    await tile(name).click();
    await page.keyboard.press(key);
    await expect.poll(focusedPanel).toBe(P(name));
    await expect.poll(() => page.evaluate(() => (document.activeElement as HTMLElement | null)?.dataset.path)).toBe(P("m.png"));
    // Both occurrences of m highlight, but the cursor is this panel's.
    await expect(page.locator(`${pane} .tile-panel .entry-item.selected[data-path="${P("m.png")}"]`)).toHaveCount(2);
  }
});

test("revealing a grouped edit opens its lineage to one occurrence and selects it", async ({ page }) => {
  await start(page);
  await expect(rows(page, "m.png")).toHaveCount(0);
  const revealed = await page.evaluate(async path => (await import("/src/lib/state/window-tabs.svelte.ts")).windowTabsManager.getActiveExplorer()!.revealEntry(path), P("m.png"));
  expect(revealed).toBe(true);
  await expect(rows(page, "m.png").first()).toBeVisible();
  await expect(rows(page, "m.png").first()).toHaveClass(/selected/);
  expect(await level(rows(page, "m.png").first())).toBe("3");
});

// #1443: a reveal issued while the lineage is still loading selects the file
// at depth 0; when grouping lands it must open the file's lineage rather than
// hide the selection under a closed parent. 250 ms is inside the first-paint
// hold, 700 ms lands after it expired and the listing painted flat.
for (const delay of [250, 700]) {
  test(`revealing a grouped edit before a ${delay} ms lineage load lands keeps it visible and selected`, async ({ page }) => {
    await start(page, "details", { delay });
    const revealed = await page.evaluate(async path => (await import("/src/lib/state/window-tabs.svelte.ts")).windowTabsManager.getActiveExplorer()!.revealEntry(path), P("m.png"));
    expect(revealed).toBe(true);
    // Grouping has landed: m left depth 0 for its parents' groups.
    await expect(page.locator(`${pane} [data-lineage-group]`).first()).toBeVisible();
    await expect(rows(page, "m.png").first()).toBeVisible();
    await expect(rows(page, "m.png").first()).toHaveClass(/selected/);
    expect(await level(rows(page, "m.png").first())).toBe("3");
  });
}

test("typeahead stays at depth 0 while grouped edits are hidden", async ({ page }) => {
  await start(page);
  await rows(page, "notes.txt").click();
  await page.keyboard.type("c");
  // c.png is hidden under A; typing "c" must not select it.
  const selected = await page.evaluate(async () => [...(await import("/src/lib/state/window-tabs.svelte.ts")).windowTabsManager.getActiveExplorer()!.selectedPaths]);
  expect(selected).not.toContain(P("c.png"));
  await page.waitForTimeout(900);
  await page.keyboard.type("b");
  await expect(rows(page, "B.png")).toHaveClass(/selected/);
});

for (const mode of ["details", "list"] as const) {
  test(`caret-less ${mode}: a lineage parent keeps a toggle, and its row click still only selects (#1448)`, async ({ page }) => {
    await start(page, mode, { carets: false });
    const parent = rows(page, "A.png");
    await expect(parent).toBeVisible();
    // Folders keep their caret-less behaviour; only lineage parents gain a toggle.
    await expect(page.locator(`${pane} .peek-caret`)).toHaveCount(0);
    await expect(rows(page, "notes.txt").locator(".peek-toggle")).toHaveCount(0);
    const toggle = parent.getByRole("button", { name: "Expand A.png", exact: true });
    await expect(toggle).toBeVisible();
    await expect(toggle).toHaveAttribute("aria-expanded", "false");

    // A plain click on the image selects it and does not open its edits.
    await parent.click();
    await expect(parent).toHaveClass(/selected/);
    await expect(rows(page, "c.png")).toHaveCount(0);

    await toggle.click();
    await expect(rows(page, "c.png")).toBeVisible();
    await expect(rows(page, "d.png")).toBeVisible();
    await expect(parent.getByRole("button", { name: "Collapse A.png", exact: true })).toHaveAttribute("aria-expanded", "true");
    // The toggle is its own control: the selection stays on A.
    await expect(parent).toHaveClass(/selected/);
    if (captureEvidence && mode === "details") {
      await page.screenshot({ path: "screenshots/fix/lineage-peek-caretless-affordance/details-caretless-lineage.png" });
    }

    await parent.getByRole("button", { name: "Collapse A.png", exact: true }).click();
    await expect(rows(page, "c.png")).toHaveCount(0);
  });
}

for (const mode of ["details", "list", "tiles"] as const) {
  test(`shows pending outputs with Save and Delete without selecting temp files in ${mode}`, async ({ page }) => {
    await start(page, mode, { carets: true, pending: { "draft.png": ["A.png"], "discard.png": [] } });
    const draft = page.locator('[data-lineage-pending="draft.png"]');
    const discard = page.locator('[data-lineage-pending="discard.png"]');
    await expect(draft).toHaveCount(0);
    await expect(discard).toContainText("Unsaved");
    await rows(page, "A.png").getByRole("button", { name: "Expand A.png", exact: true }).click();
    await expect(draft).toBeVisible();
    await rows(page, "A.png").click();
    await draft.click({ button: "right" });
    await expect(rows(page, "A.png")).toHaveClass(/selected/);
    await expect(page.locator('.entry-item[data-path="/managed/draft.png"]')).toHaveCount(0);
    if (captureEvidence && mode === "details") {
      await page.locator(`${pane} .file-list`).screenshot({ path: "screenshots/feat/plugin-restart-queue/pending-lineage.png" });
    }
    await draft.getByRole("button", { name: "Save image permanently" }).click();
    await expect(draft).toHaveCount(0);
    await expect(rows(page, "draft.png")).toBeVisible();
    await discard.getByRole("button", { name: "Delete unsaved image" }).press("Space");
    await expect(discard).toHaveCount(0);
    await expect(rows(page, "discard.png")).toHaveCount(0);
  });

  test(`shows a generation in an otherwise empty folder in ${mode}`, async ({ page }) => {
    await start(page, mode, { empty: true, pending: { "draft.png": [] } });
    const draft = page.locator('[data-lineage-pending="draft.png"]');
    await expect(draft).toContainText("Unsaved");
    await draft.getByRole("button", { name: "Delete unsaved image" }).click();
    await expect(page.getByText("This folder is empty")).toBeVisible();
  });
}

for (const mode of ["details", "list", "tiles"] as const) {
  test(`previews unsaved output in ${mode} and clears it after deleting`, async ({ page }) => {
    await start(page, mode, { carets: true, thumbnails: true, pending: { "draft.png": ["A.png"] } });
    await rows(page, "A.png").getByRole("button", { name: "Expand A.png", exact: true }).click();
    const draft = page.locator('[data-lineage-pending="draft.png"]');
    const activate = draft.getByRole("button", { name: "Preview draft.png" });
    if (mode === "tiles") {
      await activate.press("Enter");
    } else {
      const thumbnail = draft.locator("[data-pending-thumbnail]");
      const savedThumbnail = rows(page, "c.png").locator("[data-row-thumbnail]");
      await expect(thumbnail).toHaveCSS("width", "48px");
      await expect(savedThumbnail).toHaveCSS("width", "48px");
      expect((await thumbnail.boundingBox())!.x).toBeCloseTo((await savedThumbnail.boundingBox())!.x, 0);
      await thumbnail.click();
    }
    const preview = page.getByRole("region", { name: "Preview of draft.png" });
    await expect(preview.getByRole("img", { name: "draft.png" })).toBeVisible();
    await expect(draft).toHaveAttribute("aria-selected", "true");
    await expect(rows(page, "A.png")).not.toHaveClass(/selected/);
    await draft.getByRole("button", { name: "Delete unsaved image" }).click();
    await expect(preview).toHaveCount(0);
    await expect(draft).toHaveCount(0);
  });
}

for (const mode of ["details", "list", "tiles"] as const) {
  test(`shows saved and unsaved generations under their nested source in ${mode}`, async ({ page }) => {
    await start(page, mode, { carets: true });
    await page.evaluate(async root => {
      const { mockFiles } = await import("/src/lib/api/mock-fixtures.ts");
      const file = (name: string, kind: "file" | "directory" = "file") => ({
        name: name.split("/").at(-1)!, path: `${root}/${name}`, kind, size: 4096, modified: new Date(0).toISOString(),
      });
      mockFiles[root] = [file("nested", "directory"), file("saved.png")];
      mockFiles[`${root}/nested`] = [file("nested/original.png"), file("nested/source.png")];
      const peekParent = (name: string) => ({ external: name, key: name, peek: `nested/${name}` });
      const provider = await import("/src/test-support/lineage-provider.ts");
      provider.install(root, {
        "nested/source.png": [peekParent("original.png")],
        "saved.png": [peekParent("source.png")],
      }, { pending: { "draft.png": [peekParent("source.png")] } });
      const { windowTabsManager } = await import("/src/lib/state/window-tabs.svelte.ts");
      await windowTabsManager.getActiveExplorer()!.refresh();
    }, root);

    const saved = rows(page, "saved.png");
    const draft = page.locator('[data-lineage-pending="draft.png"]');
    await expect(saved).toBeVisible();
    await expect(draft).toBeVisible();
    const folder = rows(page, "nested");
    await folder.getByRole("button", { name: "Expand nested", exact: true }).click();
    await expect(saved).toHaveCount(0);
    await expect(draft).toHaveCount(0);
    const source = rows(page, "nested/source.png");
    await expect(source).toHaveCount(0);
    await rows(page, "nested/original.png").getByRole("button", { name: "Expand original.png" }).click();
    await expect(source).toBeVisible();
    await source.getByRole("button", { name: "Expand source.png" }).click();
    await expect(saved).toBeVisible();
    const saveDraft = draft.getByRole("button", { name: "Save image permanently" });
    await expect(saveDraft).toBeVisible();
    const savedDraft = rows(page, "draft.png");
    const position = (await draft.boundingBox())!;
    await saveDraft.click();
    await expect(draft).toHaveCount(0);
    await expect(savedDraft).toBeVisible();
    const savedPosition = (await savedDraft.boundingBox())!;
    expect(Math.abs(savedPosition.y - position.y)).toBeLessThanOrEqual(4);
    if (mode === "details") expect(await level(saved)).toBe("4");
    await folder.getByRole("button", { name: "Collapse nested", exact: true }).click();
    await expect(source).toHaveCount(0);
    await expect(saved).toBeVisible();
    await expect(savedDraft).toBeVisible();
  });
}

for (const dock of ["right", "top", "bottom"] as const) {
  test(`keeps saved and unsaved image previews in place in the ${dock} dock`, async ({ page }) => {
    await start(page, "details", { carets: true, pending: { "draft.png": ["A.png"] } });
    await page.evaluate(async position => {
      const { settingsStore } = await import("/src/lib/state/settings.svelte.ts");
      const { getMockControl } = await import("/src/lib/api/mock-control.ts");
      settingsStore.update({ showPreviewPane: true, showPreviewInfo: true, previewPanePosition: position, previewPaneHeight: 360 });
      const canvas = document.createElement("canvas");
      canvas.width = canvas.height = 1024;
      const url = canvas.toDataURL("image/png");
      getMockControl().previewReadImage = () => url;
    }, dock);
    await rows(page, "A.png").getByRole("button", { name: "Expand A.png", exact: true }).click();
    const saved = rows(page, "c.png");
    const draft = page.getByRole("button", { name: "Preview draft.png" });
    const preview = page.locator(".preview-pane");
    const bounds = async (name: string) => {
      const image = preview.getByRole("img", { name, exact: true });
      await expect(image).toBeVisible();
      return image.boundingBox();
    };
    await saved.click();
    await expect(preview.getByText("Modified", { exact: true })).toBeVisible();
    const first = await bounds("c.png");
    await draft.click();
    expect(await bounds("draft.png")).toEqual(first);
    await saved.click();
    expect(await bounds("c.png")).toEqual(first);
  });
}

test("saving swaps the unsaved row in place until manual refresh", async ({ page }) => {
  await start(page, "details", { carets: true, pending: { "aaa-draft.png": [], "zzz-draft.png": [] } });
  const draft = page.locator('[data-lineage-pending="aaa-draft.png"]');
  const next = page.locator('[data-lineage-pending="zzz-draft.png"]');
  const saved = rows(page, "aaa-draft.png");
  await expect(draft).toBeVisible();
  const y = (await draft.boundingBox())!.y;
  const nextY = (await next.boundingBox())!.y;
  await page.evaluate(async () => {
    const { setBeforeSaveReply } = await import("/src/test-support/lineage-provider.ts");
    setBeforeSaveReply(() => new Promise<void>(resolve => {
      document.addEventListener("allow-save-reply", () => resolve(), { once: true });
      document.documentElement.setAttribute("data-save-awaiting-reply", "");
    }));
    const missing = { frames: 0 };
    Object.assign(window, { saveRowCheck: missing });
    const observer = new MutationObserver(() => {
      if (document.querySelector('[data-lineage-pending="aaa-draft.png"], .entry-item[data-path="/lineage-peek/aaa-draft.png"]')) return;
      missing.frames++;
    });
    observer.observe(document.querySelector(".file-list")!, { childList: true, subtree: true });
  });
  await draft.getByRole("button", { name: "Save image permanently" }).click();
  await expect(draft).toBeVisible();
  await expect(page.locator("html")).toHaveAttribute("data-save-awaiting-reply", "");
  await expect(saved).toHaveCount(0);
  expect((await next.boundingBox())!.y).toBeCloseTo(nextY, 0);
  await page.evaluate(() => document.dispatchEvent(new Event("allow-save-reply")));
  await expect(draft).toHaveCount(0);
  await expect(saved).toBeVisible();
  expect((await saved.boundingBox())!.y).toBeCloseTo(y, 0);
  expect((await next.boundingBox())!.y).toBeCloseTo(nextY, 0);
  expect(await page.evaluate(() => (window as unknown as { saveRowCheck: { frames: number } }).saveRowCheck.frames)).toBe(0);
  await saved.click();
  await expect(saved).toHaveClass(/selected/);
  await page.keyboard.press("F5");
  await expect.poll(async () => (await saved.boundingBox())!.y).toBeLessThan(y);
});

for (const fail of [false, true]) {
  test(`Delete hides an unsaved row immediately and ${fail ? "restores it on failure" : "keeps it hidden on success"}`, async ({ page }) => {
    await start(page, "details", { carets: true, empty: true, pending: { "draft.png": [] } });
    const draft = page.locator('[data-lineage-pending="draft.png"]');
    await draft.getByRole("button", { name: "Preview draft.png" }).click();
    const preview = page.getByRole("region", { name: "Preview of draft.png" });
    await expect(preview).toBeVisible();
    await page.evaluate(async fail => {
      const { setBeforeDeleteReply } = await import("/src/test-support/lineage-provider.ts");
      setBeforeDeleteReply(() => new Promise<void>((resolve, reject) => {
        document.addEventListener("allow-delete-reply", () => {
          if (fail) reject(new Error("Mock deletion failed"));
          else resolve();
        }, { once: true });
        document.documentElement.setAttribute("data-delete-awaiting-reply", "");
      }));
    }, fail);
    await draft.getByRole("button", { name: "Delete unsaved image" }).click();
    await expect(page.locator("html")).toHaveAttribute("data-delete-awaiting-reply", "");
    await expect(draft).toHaveCount(0);
    await expect(preview).toHaveCount(0);
    await page.evaluate(async root => {
      const { windowTabsManager } = await import("/src/lib/state/window-tabs.svelte.ts");
      const explorer = windowTabsManager.getActiveExplorer()!;
      await explorer.navigateTo("/home/user/Documents");
      await explorer.navigateTo(root);
    }, root);
    await expect(page.getByText("This folder is empty", { exact: true })).toBeVisible();
    await expect(draft).toHaveCount(0);
    await page.evaluate(() => document.dispatchEvent(new Event("allow-delete-reply")));
    await expect(page.locator("html")).toHaveAttribute("data-delete-replied", "");
    if (fail) {
      await expect(draft).toBeVisible();
      await expect(page.getByText(/Could not delete image.*Mock deletion failed/)).toBeVisible();
    } else {
      await expect(page.getByText("This folder is empty", { exact: true })).toBeVisible();
      await expect(draft).toHaveCount(0);
    }
  });
}
