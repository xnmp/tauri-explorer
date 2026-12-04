import { test, expect, type Page } from "./fixtures";
import { seedSettings } from "./helpers";

let pageErrors: string[] = [];
test.beforeEach(({ page }) => { pageErrors = []; page.on("pageerror", error => pageErrors.push(error.message)); });
test.afterEach(() => expect(pageErrors).toEqual([]));

async function openPanels(page: Page, zoomLevel = 100) {
  await seedSettings(
    page,
    { zoomLevel, showGitStatus: true, showScmPanel: true, millerLayers: 1 },
    { replace: true },
  );
  await page.setViewportSize({ width: 1800, height: 1000 });
  await page.goto("/?path=/home/user/Documents");
  await expect(page.locator('.file-list .entry-item[data-path="/home/user/Documents/notes.md"]')).toBeVisible();
}

for (const zoom of [80, 150]) {
  test(`sidebar drag follows the pointer at ${zoom}% and persists its CSS width`, async ({ page }) => {
    await openPanels(page, zoom);
    const panel = page.locator(".sidebar-container");
    const handle = page.getByRole("separator", { name: "Resize sidebar", exact: true });
    const before = (await panel.boundingBox())!;
    const box = (await handle.boundingBox())!;
    const x = box.x + box.width / 2, y = box.y + box.height / 2;
    await page.mouse.move(x, y); await page.mouse.down();
    await page.mouse.move(x + 60, y, { steps: 3 }); await page.mouse.up();
    await expect.poll(async () => (await panel.boundingBox())!.width - before.width).toBeCloseTo(60, 0);
    const saved = await page.evaluate(() => Number(localStorage.getItem("explorer-sidebar-width")));
    expect(saved).toBeCloseTo(240 + 60 / (zoom / 100), 0);
  });
}

test("blur retires a panel drag before later pointer movement", async ({ page }) => {
  await openPanels(page);
  const panel = page.locator(".sidebar-container");
  const handle = (await page.getByRole("separator", { name: "Resize sidebar", exact: true }).boundingBox())!;
  const x = handle.x + handle.width / 2, y = handle.y + 100;
  await page.mouse.move(x, y); await page.mouse.down();
  await page.evaluate(() => window.dispatchEvent(new Event("blur")));
  const before = (await panel.boundingBox())!.width;
  await page.mouse.move(x + 60, y); await page.mouse.up();
  expect((await panel.boundingBox())!.width).toBeCloseTo(before, 0);
  await expect(panel).not.toHaveClass(/resizing/);
});

for (const name of ["Resize sidebar", "Resize source control panel", "Resize miller columns"]) {
  test(`${name} supports keyboard sizing without moving file selection`, async ({ page }) => {
    await openPanels(page);
    const file = page.locator('.file-list .entry-item[data-path="/home/user/Documents/notes.md"]');
    await file.click();
    const handle = page.getByRole("separator", { name, exact: true });
    await expect(handle).toHaveAttribute("tabindex", "0");
    await handle.focus();
    const before = Number(await handle.getAttribute("aria-valuenow"));
    await page.keyboard.press("ArrowRight");
    await expect.poll(async () => Number(await handle.getAttribute("aria-valuenow"))).toBeGreaterThan(before);
    await expect(file).toHaveClass(/selected/);
    await page.keyboard.press("Home");
    expect(await handle.getAttribute("aria-valuenow")).toBe(await handle.getAttribute("aria-valuemin"));
    await page.keyboard.press("End");
    expect(await handle.getAttribute("aria-valuenow")).toBe(await handle.getAttribute("aria-valuemax"));
  });
}

for (const mode of ["details", "list", "tiles"]) {
  test(`inline panels retain usable ${mode} files in a narrow split`, async ({ page }, info) => {
    await openPanels(page);
    await page.evaluate(async viewMode => {
      const load = new Function("return import('/src/lib/state/window-tabs.svelte.ts')");
      const manager = (await load()).windowTabsManager;
      const leaf = (id: string) => ({ type: "leaf", id, path: "/home/user/Documents", millerLayers: 1, viewMode });
      manager.restoreFromState({ version: 3, activeTabId: "panels", tabs: [{ id: "panels", kind: "explorer", activePaneId: "right", layout: {
        type: "split", id: "split", direction: "row", ratio: 0.5, first: leaf("left"), second: leaf("right"),
      } }] });
      for (const explorer of manager.getAllExplorers()) explorer.setViewMode(viewMode);
    }, mode);
    await page.setViewportSize({ width: 800, height: 600 });
    const active = page.locator(".explorer-pane.active");
    await expect(active.locator(".miller-columns")).toHaveCount(1);
    await expect(active.locator(".scm-panel")).toHaveCount(1);
    // Panes shrink to fit (#2005). Two panels in a pane this narrow go below
    // their own minimums, so the file list holds its reserve, min(96px, half)
    // (domain/inline-panels.ts).
    await expect.poll(() => active.locator(".file-list").evaluate(el =>
      el.clientWidth >= Math.min(95, el.parentElement!.clientWidth / 2 - 1))).toBe(true);
    // The workspace cannot scroll (#2005); WebKit counts clipped overflow in scrollWidth.
    expect(await page.locator(".pane-container").evaluate(el => { el.scrollLeft = 80; el.scrollTop = 80; const moved = el.scrollLeft + el.scrollTop; el.scrollLeft = 0; el.scrollTop = 0; return moved; })).toBe(0);
    const file = active.locator('.file-list .entry-item[data-path="/home/user/Documents/notes.md"]');
    for (const paneId of ["left", "right"]) {
      await page.evaluate(async id => {
        const load = new Function("return import('/src/lib/state/window-tabs.svelte.ts')");
        (await load()).windowTabsManager.setActivePane(id);
      }, paneId);
      // The name starts inside the file list, which may truncate it.
      await expect.poll(() => file.locator(".entry-name").evaluate(element => {
        const list = element.closest(".file-list");
        if (!list || element.textContent !== "notes.md") return false;
        const clip = list.getBoundingClientRect(), text = element.getBoundingClientRect();
        return text.width > 0 && text.left >= clip.left && text.left + 8 <= clip.right;
      })).toBe(true);
      // Click its visible start, as a person would: the row runs past the list.
      await file.click({ position: { x: 24, y: 8 } }); await expect(file).toHaveClass(/selected/);
    }
    await page.screenshot({ path: info.outputPath(`inline-panels-${mode}.png`) });
  });
}

for (const mode of ["Details", "List", "Tiles"]) {
  test(`opening inline panels through commands keeps ${mode} filenames reachable`, async ({ page }) => {
    await seedSettings(
      page,
      { zoomLevel: 100, showGitStatus: true, showScmPanel: false, millerLayers: 0 },
      { replace: true },
    );
    await page.setViewportSize({ width: 800, height: 600 });
    await page.goto("/?path=/home/user/Documents");
    await expect(page.locator('.file-list .entry-item[data-path="/home/user/Documents/notes.md"]')).toBeVisible();
    async function command(label: string) {
      await page.keyboard.press("Control+Shift+p");
      const palette = page.locator(".command-palette-dialog");
      await palette.locator(".search-input").fill(label);
      await page.keyboard.press("Enter");
      await expect(palette).toBeHidden();
    }
    await command("Split Pane Right");
    await command(`${mode} View`);
    await command("Miller Columns: 1 Layer");
    await command("Toggle Source Control Panel");
    const active = page.locator(".explorer-pane.active");
    await expect(active.locator(".miller-columns")).toBeVisible();
    await expect(active.locator(".scm-panel")).toBeVisible();
    const file = active.locator('.file-list .entry-item[data-path="/home/user/Documents/notes.md"]');
    // Panes shrink to fit (#2005): the name starts inside the file list, which
    // may truncate it, and the workspace never scrolls.
    await expect.poll(() => file.locator(".entry-name").evaluate(element => {
      const list = element.closest(".file-list");
      if (!list) return false;
      const clip = list.getBoundingClientRect(), text = element.getBoundingClientRect();
      return text.width > 0 && text.left >= clip.left && text.left + 8 <= clip.right;
    })).toBe(true);
    // The workspace cannot scroll (#2005); WebKit counts clipped overflow in scrollWidth.
    expect(await page.locator(".pane-container").evaluate(el => { el.scrollLeft = 80; el.scrollTop = 80; const moved = el.scrollLeft + el.scrollTop; el.scrollLeft = 0; el.scrollTop = 0; return moved; })).toBe(0);
    await file.click({ position: { x: 24, y: 8 } });
    await expect(file).toHaveClass(/selected/);
    await page.screenshot({ path: `screenshots/refactor/repo-health-cleanup/inline-panel-commands-${mode.toLowerCase()}.png` });
  });
}

test("failed pointer capture rolls back the resize lifetime", async ({ page }) => {
  await openPanels(page);
  const handle = page.getByRole("separator", { name: "Resize sidebar", exact: true });
  await handle.evaluate(el => { el.setPointerCapture = () => { throw new DOMException("inactive pointer", "NotFoundError"); }; });
  const box = (await handle.boundingBox())!, x = box.x + box.width / 2, y = box.y + 100;
  await page.mouse.move(x, y); await page.mouse.down(); await page.mouse.move(x + 60, y); await page.mouse.up();
  await expect(page.locator(".sidebar-container")).not.toHaveClass(/resizing/);
  expect((await page.locator(".sidebar-container").boundingBox())!.width).toBeCloseTo(240, 0);
});

test("zoom change retires old-scale pointer work", async ({ page }) => {
  await openPanels(page);
  const handle = page.getByRole("separator", { name: "Resize sidebar", exact: true });
  const box = (await handle.boundingBox())!, x = box.x + box.width / 2, y = box.y + 100;
  await page.mouse.move(x, y); await page.mouse.down();
  await page.evaluate(() => { document.documentElement.style.zoom = "1.5"; });
  await expect(page.locator(".sidebar-container")).not.toHaveClass(/resizing/);
  await page.mouse.move(x + 60, y); await page.mouse.up();
  expect(await page.locator(".sidebar-container").evaluate(el => parseFloat((el as HTMLElement).style.width))).toBe(240);
});


test("inline panels release geometry on hide and island hoist", async ({ page }) => {
  await openPanels(page);
  await page.setViewportSize({ width: 640, height: 600 });
  // Inline panels lease width onto the pane's (soft) minimum (#2005).
  const canvasWidth = () => page.evaluate(async () => {
    const load = new Function("return import('/src/lib/state/window-tabs.svelte.ts')");
    const manager = (await load()).windowTabsManager;
    return manager.paneViewport.minima?.get(manager.activeTab.layout.id)?.width;
  });
  await expect.poll(canvasWidth).toBe(720);
  await page.evaluate(async () => {
    const load = new Function("return import('/src/lib/state/window-tabs.svelte.ts')");
    (await load()).windowTabsManager.toggleScmInActivePane();
  });
  await expect(page.locator(".scm-panel")).toHaveCount(0);
  await expect.poll(canvasWidth).toBe(440);
  await page.evaluate(async () => {
    const load = new Function("return import('/src/lib/state/settings.svelte.ts')");
    (await load()).settingsStore.update({ showSidebar: false, layoutTheme: "floating-islands" });
  });
  await expect(page.locator(".miller-island .miller-columns")).toHaveCount(1);
  await expect(page.locator(".explorer-pane .miller-columns")).toHaveCount(0);
  await expect.poll(canvasWidth).toBeLessThan(440);
  await expect(page.locator('.file-list .entry-item[data-path="/home/user/Documents/notes.md"] .entry-name')).toBeInViewport();
});

for (const zoom of [80, 150]) {
  test(`left-edge Git columns follow zoomed pointer movement at ${zoom}%`, async ({ page }) => {
    await seedSettings(page, { zoomLevel: zoom, enableGitGraph: true /* opt-in, #1675 */ }, { replace: true });
    await page.setViewportSize({ width: 1800, height: 1000 });
    await page.goto("/?path=/home/user/Documents/project");
    await expect(page.locator(".file-list .entry-item").first()).toBeVisible();
    await page.keyboard.press("Control+Shift+p");
    await page.locator("input:focus").fill("Toggle Commit Graph");
    await page.keyboard.press("Enter");
    await expect(page.locator(".commit-row").first()).toContainText("Uncommitted Changes");
    for (const column of ["author", "date"]) {
      const cell = page.locator(`.gh-${column}`);
      const handle = page.getByRole("separator", { name: `Resize ${column} column`, exact: true });
      const before = (await cell.boundingBox())!.width, box = (await handle.boundingBox())!;
      const x = box.x + box.width / 2, y = box.y + box.height / 2;
      await page.mouse.move(x, y); await page.mouse.down();
      await page.mouse.move(x - 30, y, { steps: 3 }); await page.mouse.up();
      await expect.poll(async () => (await cell.boundingBox())!.width - before).toBeCloseTo(30, 0);
      await handle.focus(); await page.keyboard.press("Home");
      expect(await handle.getAttribute("aria-valuenow")).toBe(await handle.getAttribute("aria-valuemin"));
    }
  });
}

// #2005: panes shrink to fit, so an inline panel can render below its
// preference. Its drag starts from the rendered edge: no dead zone.
test("a squeezed inline panel's edge follows the pointer from the first move", async ({ page }) => {
  await seedSettings(page, { zoomLevel: 100, showGitStatus: true, showScmPanel: false, millerLayers: 1 }, { replace: true });
  await page.addInitScript(() => localStorage.setItem("explorer-miller-width", "500"));
  await page.setViewportSize({ width: 900, height: 600 });
  await page.goto("/?path=/home/user/Documents");
  await expect(page.locator('.file-list .entry-item[data-path="/home/user/Documents/notes.md"]')).toBeVisible();
  const panel = page.locator(".explorer-pane .miller-columns");
  const rendered = async () => (await panel.boundingBox())!.width;
  const start = await rendered();
  expect(start).toBeLessThan(480);
  expect(start).toBeGreaterThan(160);
  const handle = page.getByRole("separator", { name: "Resize miller columns", exact: true });
  const box = (await handle.boundingBox())!, x = box.x + box.width / 2, y = box.y + 100;
  await page.mouse.move(x, y); await page.mouse.down();
  for (const dx of [15, 30, 45]) {
    await page.mouse.move(x - dx, y);
    await expect.poll(rendered).toBeCloseTo(start - dx, 0);
  }
  await page.mouse.up();
  expect(await page.evaluate(() => Number(localStorage.getItem("explorer-miller-width")))).toBeCloseTo(start - 45, 0);
});

test("sidebar drag remains continuous with a constrained workspace", async ({ page }) => {
  await openPanels(page, 150);
  await page.setViewportSize({ width: 800, height: 600 });
  // The panes' minima exceed the workspace, so it is constrained: panes shrink
  // to fit it (#2005). The measured geometry follows CSS a frame later.
  const fitted = () => page.evaluate(async () => {
    const load = new Function("return import('/src/lib/state/window-tabs.svelte.ts')");
    const geometry = (await load()).windowTabsManager.paneViewport.geometry;
    const tree = document.querySelector<HTMLElement>(".pane-tree:not(.retained)")!;
    return !!geometry && geometry.width < 720 && Math.abs(geometry.width - parseFloat(getComputedStyle(tree).width)) < 1;
  });
  await expect.poll(fitted).toBe(true);
  const handle = page.getByRole("separator", { name: "Resize sidebar", exact: true });
  const box = (await handle.boundingBox())!, x = box.x + box.width / 2, y = box.y + 100;
  await page.mouse.move(x, y); await page.mouse.down();
  for (const dx of [15, 30, 45, 60]) {
    await page.mouse.move(x + dx, y);
    await expect.poll(async () => Number(await handle.getAttribute("aria-valuenow"))).toBeCloseTo(240 + dx / 1.5, 0);
  }
  await page.mouse.up();
});
