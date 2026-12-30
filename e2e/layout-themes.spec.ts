/**
 * Layout themes (#1306): built-in Default / Floating Islands / Hairline
 * Ledger (#1548), user CSS layouts from `<config>/layouts/`, independence from the
 * colour theme, persistence, live reload and fallback to Default; and the
 * compact density setting on every layout (#1878).
 *
 * Assertions measure rendered geometry and computed styles, not just the
 * root attributes: a layout that sets its attribute but paints nothing is a
 * failure.
 */
import { test, expect, type Page } from "./fixtures";
import type { Locator } from "@playwright/test";
import { HOME_URL, MULTI_SELECT_MODIFIER, VIEW_VARIANTS, applySettingsAndReload, pressShortcut, runPaletteCommand, seedSettings, switchViewMode, waitForEntries, openSettingsSection } from "./helpers";

const SEED_KEY = "mock-config-files";

/** Example user layout: the documented hooks are enough to change spacing,
 *  borders, rounding, surfaces and row density. */
const ROOMY = `/*
 * @name Roomy Cards
 * @description Wide gaps, large radii.
 */
:root {
  --layout-gap: 20px;
  --layout-inset: 20px;
  --layout-radius: 22px;
  --layout-border: 3px solid rgb(255, 0, 128);
  --layout-row-height: 40px;
  --layout-surface: rgb(250, 240, 200);
}
`;

let pageErrors: string[] = [];
test.beforeEach(({ page }) => { pageErrors = []; page.on("pageerror", error => pageErrors.push(error.message)); });
test.afterEach(() => expect(pageErrors).toEqual([]));

async function seedLayouts(page: Page, files: Record<string, string>) {
  await page.addInitScript(({ key, files }) => {
    const prefixed = Object.fromEntries(Object.entries(files).map(([name, css]) => [`layouts/${name}`, css]));
    // Seed once: later edits stand in for the file on disk across reloads.
    if (localStorage.getItem(key) === null) localStorage.setItem(key, JSON.stringify(prefixed));
  }, { key: SEED_KEY, files });
}

async function openSettings(page: Page) {
  await pressShortcut(page, ",", { ctrlKey: true });
  const dialog = page.locator(".settings-dialog");
  await expect(dialog).toBeVisible();
  await openSettingsSection(page, "Appearance");
  return dialog;
}

const css = (page: Page, selector: string, property: string) =>
  page.locator(selector).first().evaluate((el, prop) => getComputedStyle(el).getPropertyValue(prop), property);
const pseudoCss = (page: Page, selector: string, pseudo: string, property: string) =>
  page.locator(selector).first().evaluate((el, [p, prop]) => getComputedStyle(el, p).getPropertyValue(prop), [pseudo, property]);
const rect = (page: Page, selector: string) =>
  page.locator(selector).first().evaluate(el => {
    const r = el.getBoundingClientRect();
    return { left: r.left, top: r.top, right: r.right, bottom: r.bottom, width: r.width, height: r.height };
  });
/** Channels of a computed `rgb()`/`rgba()`/`color(srgb ...)` colour, 0-255. */
const rgb = (color: string): number[] => {
  const srgb = color.match(/^color\(srgb ([\d.]+) ([\d.]+) ([\d.]+)/);
  if (srgb) return srgb.slice(1, 4).map(value => Number(value) * 255);
  return color.match(/[\d.]+/g)!.slice(0, 3).map(Number);
};
/** Name cell's left edge relative to the Name header: the rows' 3px
 *  selection edge, in Default and in any layout that insets its rows. */
const DEFAULT_NAME_CELL_OFFSET = 3;
const nameCellOffset = (page: Page) =>
  page.evaluate(() => {
    const header = document.querySelector(".details-view .name-column")!.getBoundingClientRect().left;
    const cell = document.querySelector('.details-view [data-region="row"] [data-cell="name"]')!.getBoundingClientRect().left;
    return cell - header;
  });
const firstRowHeight = (page: Page) =>
  page.locator(".details-view:visible .entry-item").first().evaluate(el => el.getBoundingClientRect().height);

/** Whether an entry draws the same visible 1px frame on all four sides. */
const evenFrame = (entry: Locator): Promise<boolean> => entry.evaluate(el => {
  const style = getComputedStyle(el);
  const sides = ["top", "right", "bottom", "left"].map(side =>
    `${style.getPropertyValue(`border-${side}-width`)} ${style.getPropertyValue(`border-${side}-color`)}`);
  return new Set(sides).size === 1 && sides[0].startsWith("1px ") && style.borderTopColor !== "rgba(0, 0, 0, 0)";
});

test.describe("Layout themes (#1306)", () => {
  test("built-in layouts are selectable, change geometry, and persist", async ({ page }) => {
    await page.goto(HOME_URL);
    await waitForEntries(page);
    const html = page.locator("html");
    await expect(html).toHaveAttribute("data-layout", "default");
    expect(await firstRowHeight(page)).toBe(32);
    expect(parseFloat(await css(page, ".sidebar-container", "border-radius"))).toBe(0);

    const dialog = await openSettings(page);
    const select = dialog.locator(".layout-theme-select");
    await expect(select.locator("option")).toHaveText(["Default", "Floating Islands", "Hairline Ledger"]);

    await select.selectOption("floating-islands");
    await expect(html).toHaveAttribute("data-layout-base", "floating-islands");
    expect(parseFloat(await css(page, '[data-region="panes"]', "border-radius"))).toBe(14);

    await select.selectOption("hairline-ledger");
    await expect(html).toHaveAttribute("data-layout", "hairline-ledger");
    await page.keyboard.press("Escape");
    await expect(dialog).toBeHidden();
    // Hairline Ledger: square panels, 28px rows, monospaced column headers.
    await expect.poll(() => firstRowHeight(page)).toBe(28);
    expect(parseFloat(await css(page, ".sidebar-container", "border-radius"))).toBe(0);
    expect(await css(page, '[data-region="status-bar"]', "font-family")).toMatch(/Mono|monospace/);

    await page.reload();
    await waitForEntries(page);
    await expect(html).toHaveAttribute("data-layout", "hairline-ledger");
    expect(await firstRowHeight(page)).toBe(28);
  });

  // Compact density (#1878): one setting that tightens whichever layout is
  // applied. Rows at rest per layout, before compact.
  const RESTING_ROW: Record<string, number> = {
    default: 32, "floating-islands": 32, "hairline-ledger": 28,
  };
  const chromeSizes = (page: Page) => page.evaluate(() => {
    const visible = (selector: string) =>
      [...document.querySelectorAll<HTMLElement>(selector)].find(el => el.getClientRects().length > 0)!;
    const height = (selector: string) => visible(selector).getBoundingClientRect().height;
    return {
      titlebar: height('[data-region="titlebar"]'),
      tab: height('[data-region="tab"][aria-selected="true"]'),
      toolbar: height('[data-region="toolbar"]'),
      status: height('[data-region="status-bar"]'),
      row: height('.details-view [data-region="row"]'),
      list: visible(".details-view").clientHeight,
    };
  });
  const toggleCompact = (page: Page) => runPaletteCommand(page, "Toggle Compact Mode");
  /** Issue evidence, written only under CAPTURE_EVIDENCE=1 (e2e/evidence-shots.ts). */
  const shotIfCapturing = (page: Page, name: string) =>
    page.screenshot({ path: `screenshots/feat/compact-mode-toggle/${name}`, animations: "disabled" });

  for (const layout of Object.keys(RESTING_ROW)) {
    test(`Compact tightens ${layout}'s chrome and rows, persists, and turns off cleanly (#1878)`, async ({ page }) => {
      await page.setViewportSize({ width: 1100, height: 700 });
      await seedSettings(page, { layoutTheme: layout, showWindowControls: true });
      await page.goto(HOME_URL);
      await waitForEntries(page);
      const html = page.locator("html");
      await expect(html).toHaveAttribute("data-layout", layout);
      await expect(html).not.toHaveAttribute("data-density");
      await expect.poll(() => firstRowHeight(page)).toBe(RESTING_ROW[layout]);
      const regular = await chromeSizes(page);

      await toggleCompact(page);
      await expect(html).toHaveAttribute("data-density", "compact");
      await expect(html).toHaveAttribute("data-layout", layout);
      await expect.poll(() => firstRowHeight(page)).toBe(22);
      const compact = await chromeSizes(page);
      for (const part of ["titlebar", "tab", "toolbar", "status", "row"] as const) {
        expect(compact[part], `${part} tightens`).toBeLessThan(regular[part]);
      }
      if (layout === "default") {
        // The retired Compact layout's sizes (#1548).
        expect(compact).toMatchObject({ titlebar: 30, tab: 26, toolbar: 32, status: 20, row: 22 });
      }
      // The same window shows more rows.
      const rowsThatFit = (sizes: typeof regular) => Math.floor(sizes.list / sizes.row);
      expect(rowsThatFit(compact)).toBeGreaterThan(rowsThatFit(regular) + 3);
      await shotIfCapturing(page, `${layout}-compact-on.png`);

      await page.reload();
      await waitForEntries(page);
      await expect(html).toHaveAttribute("data-density", "compact");
      await expect.poll(() => chromeSizes(page)).toEqual(compact);

      await toggleCompact(page);
      await expect(html).not.toHaveAttribute("data-density");
      await expect.poll(() => chromeSizes(page)).toEqual(regular);
    });
  }

  test("Compact is an Appearance setting, and gives List rows a shorter slot (#1878)", async ({ page }) => {
    await page.setViewportSize({ width: 1100, height: 700 });
    await page.goto(HOME_URL);
    await waitForEntries(page);
    const html = page.locator("html");
    await shotIfCapturing(page, "default-compact-off.png");
    const dialog = await openSettings(page);
    const row = dialog.locator(".setting-row").filter({ has: page.locator(".setting-label", { hasText: /^Compact$/ }) });
    await expect(row).toBeVisible();
    await expect(row.locator("input")).not.toBeChecked();
    await row.locator(".toggle").click();
    await expect(row.locator("input")).toBeChecked();
    await expect(html).toHaveAttribute("data-density", "compact");
    await row.scrollIntoViewIfNeeded();
    await shotIfCapturing(page, "settings-compact-row.png");
    await page.keyboard.press("Escape");
    await expect(dialog).toBeHidden();
    await expect.poll(() => firstRowHeight(page)).toBe(22);

    // List rows, in the column flow (Folder Peek) and the classic grid.
    const pitch = () => page.locator('[data-region="file-list"][data-view="list"] [data-region="row"]:visible').evaluateAll(rows => {
      // Distinct row tops: the classic grid holds several entries per row.
      const tops = [...new Set(rows.map(row => Math.round(row.getBoundingClientRect().top)))].sort((a, b) => a - b);
      return tops.length < 2 ? null : tops[1] - tops[0];
    });
    await switchViewMode(page, "list");
    await expect.poll(pitch).toBe(26);
    await toggleCompact(page);
    await expect.poll(pitch).toBe(30);
    await applySettingsAndReload(page, { folderPeek: false, compact: true });
    await waitForEntries(page);
    await switchViewMode(page, "list");
    await expect.poll(pitch).toBe(26);
    await toggleCompact(page);
    await expect.poll(pitch).toBe(30);
  });

  test("Compact tightens Tiles spacing but keeps the tile and icon size (#1878)", async ({ page }) => {
    await page.setViewportSize({ width: 1100, height: 700 });
    await seedSettings(page, { thumbnailSize: "medium" });
    await page.goto(HOME_URL);
    await waitForEntries(page);
    await switchViewMode(page, "tiles");
    const tiles = () => page.locator('[data-region="file-list"][data-view="tiles"] [data-region="row"]:visible').evaluateAll(cells => {
      const [first, second] = cells.slice(0, 2).map(cell => cell.getBoundingClientRect());
      const icon = cells[0].querySelector(".tile-icon")!.getBoundingClientRect();
      const nextRow = cells.find(cell => cell.getBoundingClientRect().top > first.bottom);
      return {
        gap: Math.round(second.left - first.right),
        padding: Math.round(icon.top - first.top),
        icon: { width: icon.width, height: icon.height },
        rowPitch: nextRow ? Math.round(nextRow.getBoundingClientRect().top - first.top) : null,
      };
    });
    await expect.poll(async () => (await tiles()).gap).toBe(6);
    const regular = await tiles();
    await shotIfCapturing(page, "tiles-compact-off.png");

    await toggleCompact(page);
    await expect.poll(async () => (await tiles()).gap).toBeLessThan(regular.gap);
    const compact = await tiles();
    expect(compact.icon).toEqual(regular.icon);
    expect(compact.padding).toBeLessThan(regular.padding);
    // About a quarter less spacing, not a different tile.
    expect(compact.gap).toBeGreaterThanOrEqual(regular.gap * 0.66);
    expect(compact.padding).toBeGreaterThanOrEqual(regular.padding * 0.66);
    await shotIfCapturing(page, "tiles-compact-on.png");

    await toggleCompact(page);
    await expect.poll(tiles).toEqual(regular);
  });

  test("Default keeps square, edge-to-edge panels with a hairline split divider (#1854, #1925)", async ({ page }) => {
    await page.setViewportSize({ width: 1100, height: 700 });
    await page.goto(HOME_URL);
    await waitForEntries(page);
    await expect(page.locator("html")).toHaveAttribute("data-layout", "default");
    expect((await rect(page, '[data-region="titlebar"]')).height).toBe(38);
    const row = await rect(page, ".details-view:visible .entry-item");
    const list = await rect(page, '[data-region="file-list"]:visible');
    expect(row.left).toBe(list.left);
    expect(await nameCellOffset(page)).toBe(DEFAULT_NAME_CELL_OFFSET);
    await runPaletteCommand(page, "Split Pane Right");
    // The divider draws the shared resize line at rest; the grip is a gutter layout's.
    const divider = page.locator('[data-region="split-divider"]:visible').first();
    await expect(divider).toBeVisible();
    expect(await divider.evaluate(el => getComputedStyle(el, "::before").width)).toBe("1px");
    await expect(divider.locator('[data-region="split-grip"]')).toBeHidden();
  });

  test("layout and colour theme change independently", async ({ page }) => {
    await seedSettings(page, { theme: "nord" });
    await page.goto(HOME_URL);
    await waitForEntries(page);
    const html = page.locator("html");
    await expect(html).toHaveAttribute("data-theme", "nord");
    const nordText = await css(page, ".explorer-pane", "color");

    const dialog = await openSettings(page);
    await dialog.locator(".layout-theme-select").selectOption("hairline-ledger");
    await expect(html).toHaveAttribute("data-layout", "hairline-ledger");
    await expect(html).toHaveAttribute("data-theme", "nord");
    expect(await css(page, ".explorer-pane", "color")).toBe(nordText);

    await dialog.locator(".color-theme-select").selectOption("light");
    await expect(html).toHaveAttribute("data-theme", "light");
    await expect(html).toHaveAttribute("data-layout", "hairline-ledger");
  });

  test("a user CSS layout is listed, applies through the hooks, and reloads on edit", async ({ page }) => {
    await seedLayouts(page, { "roomy.css": ROOMY });
    await seedSettings(page, { theme: "dark" });
    await page.goto(HOME_URL);
    await waitForEntries(page);

    const dialog = await openSettings(page);
    const select = dialog.locator(".layout-theme-select");
    await expect(select.locator("option", { hasText: "Roomy Cards" })).toHaveCount(1);
    await select.selectOption("roomy.css");
    const html = page.locator("html");
    await expect(html).toHaveAttribute("data-layout", "roomy.css");
    await expect(html).toHaveAttribute("data-theme", "dark");
    await page.keyboard.press("Escape");

    // Spacing, borders/radii, surfaces and density all follow the file.
    expect(await css(page, ".main-content", "gap")).toBe("20px");
    expect(parseFloat(await css(page, ".sidebar-container", "border-radius"))).toBe(22);
    expect(await css(page, ".sidebar-container", "border-top-color")).toBe("rgb(255, 0, 128)");
    expect(await css(page, ".explorer-pane", "background-color")).toBe("rgb(250, 240, 200)");
    await expect.poll(() => firstRowHeight(page)).toBe(40);

    // Edit the file on "disk" and deliver the watcher notification.
    await page.evaluate(async ({ key, next }) => {
      const disk = JSON.parse(localStorage.getItem(key) ?? "{}");
      localStorage.setItem(key, JSON.stringify({ ...disk, "layouts/roomy.css": next }));
      const config = await (new Function("return import('/src/lib/api/config.ts')"))();
      await config.writeConfigFile("layouts/roomy.css", next);
      const watch = await (new Function("return import('/src/lib/state/config-watch.ts')"))();
      await watch.handleConfigFileChanged("layouts/roomy.css");
    }, { key: SEED_KEY, next: ROOMY.replace("22px", "4px").replace("40px", "30px") });
    await expect.poll(() => css(page, ".sidebar-container", "border-radius")).toBe("4px");
    await expect.poll(() => firstRowHeight(page)).toBe(30);

    // A reload paints the cached layout immediately and keeps the selection.
    await page.reload();
    await waitForEntries(page);
    await expect(html).toHaveAttribute("data-layout", "roomy.css");
    expect(await css(page, ".sidebar-container", "border-radius")).toBe("4px");
  });

  test("the layout picker previews live, survives a layouts reload, and reverts on Escape", async ({ page }) => {
    await seedLayouts(page, { "roomy.css": ROOMY });
    await page.goto(HOME_URL);
    await waitForEntries(page);
    const html = page.locator("html");
    await runPaletteCommand(page, "Switch Layout...");
    const picker = page.locator(".theme-picker-dialog");
    await expect(picker).toBeVisible();
    await page.keyboard.press("ArrowDown");
    await page.keyboard.press("ArrowDown");
    await expect(html).toHaveAttribute("data-layout", "hairline-ledger");

    // A layouts/ change while previewing keeps the preview on screen.
    await page.evaluate(async () => {
      const watch = await (new Function("return import('/src/lib/state/config-watch.ts')"))();
      await watch.handleConfigFileChanged("layouts/roomy.css");
    });
    await expect(html).toHaveAttribute("data-layout", "hairline-ledger");
    await expect(picker).toBeVisible();

    await page.keyboard.press("Escape");
    await expect(picker).toBeHidden();
    await expect(html).toHaveAttribute("data-layout", "default");
  });

  test("a missing layout falls back to Default with a notice and a reset", async ({ page }) => {
    await page.goto(HOME_URL);
    await waitForEntries(page);
    await applySettingsAndReload(page, { layoutTheme: "deleted.css" });
    await waitForEntries(page);

    const html = page.locator("html");
    await expect(html).toHaveAttribute("data-layout", "default");
    await expect(page.locator(".toast.error", { hasText: "deleted.css" })).toBeVisible();
    expect(await firstRowHeight(page)).toBe(32);

    const dialog = await openSettings(page);
    await expect(dialog.locator(".layout-fallback")).toContainText("not found in the layouts folder");
    await expect(dialog.locator(".layout-theme-select")).toHaveValue("deleted.css");
    await dialog.locator(".reset-layout").click();
    await expect(dialog.locator(".layout-theme-select")).toHaveValue("default");
    await expect(dialog.locator(".layout-fallback")).toHaveCount(0);
    const saved = await page.evaluate(() => JSON.parse(localStorage.getItem("explorer-settings") ?? "{}").layoutTheme);
    expect(saved).toBe("default");
  });

  test("a layout file with no usable rules falls back to Default", async ({ page }) => {
    await seedLayouts(page, { "prose.css": "This is not CSS at all, just a note." });
    await seedSettings(page, { layoutTheme: "prose.css" });
    await page.goto(HOME_URL);
    await waitForEntries(page);
    await expect(page.locator("html")).toHaveAttribute("data-layout", "default");
    await expect(page.locator(".toast.error", { hasText: "prose.css" })).toBeVisible();
    await expect(page.locator("style[data-layout-sheet]")).toHaveCount(0);
  });

  test("the legacy Floating Islands toggle migrates to the layout setting", async ({ page }) => {
    await seedSettings(page, { floatingIslands: true, settingsVersion: 1 }, { replace: true });
    await page.goto(HOME_URL);
    await waitForEntries(page);
    await expect(page.locator("html")).toHaveAttribute("data-layout", "floating-islands");
    const dialog = await openSettings(page);
    await expect(dialog.locator(".layout-theme-select")).toHaveValue("floating-islands");
  });

  test("Floating Islands split panes cast their shadow into the gutter, unclipped (#1944)", async ({ page }) => {
    await page.setViewportSize({ width: 1200, height: 700 });
    await seedSettings(page, { layoutTheme: "floating-islands", theme: "light" });
    await page.goto(HOME_URL);
    await waitForEntries(page);
    await page.keyboard.press("Control+\\");
    const panes = page.locator('.pane-tree:not(.retained) [data-region="pane"]');
    await expect(panes).toHaveCount(2);
    // The creation motion clips frames while it runs; judge the settled layout.
    await page.waitForFunction(() => document.getAnimations().length === 0);
    const left = await panes.nth(0).boundingBox();
    if (!left) throw new Error("split panes have no boxes");
    const sample = async (points: [number, number][]) => {
      const shot = (await page.screenshot({ animations: "disabled" })).toString("base64");
      return page.evaluate(async ({ shot, points }) => {
        const image = new Image();
        image.src = `data:image/png;base64,${shot}`;
        await image.decode();
        const canvas = new OffscreenCanvas(image.width, image.height);
        const context = canvas.getContext("2d")!;
        context.drawImage(image, 0, 0);
        const scale = image.width / innerWidth;
        return points.map(([x, y]) => {
          const [r, g, b] = context.getImageData(Math.floor(x * scale), Math.floor(y * scale), 1, 1).data;
          return 0.2126 * r + 0.7152 * g + 0.0722 * b;
        });
      }, { shot, points });
    };
    const workspace = await page.locator('[data-region="panes"]').boundingBox();
    if (!workspace) throw new Error("no workspace box");
    const [gutter, backdrop] = await sample([
      // In the gutter just right of the left island's straight edge.
      [left.x + left.width + 1.5, left.y + 200],
      // The window body above the gutter, clear of the shadows that fall down.
      [left.x + left.width + 4, workspace.y - 6],
    ]);
    // The left island's drop shadow reaches into the gutter: a pane-sized clip
    // cut it there and left it only in the corner wedges. Nothing clips the
    // islands' corners at all since #2005, so no wedge can form there.
    expect(backdrop - gutter).toBeGreaterThan(10);
    await page.screenshot({ path: "screenshots/fix/split-pane-island-corner-clip/islands-split-corners.png", animations: "disabled" });
  });

  test("Floating Islands split gaps stay seamless across the workspace's edges (#2005)", async ({ page }) => {
    await page.setViewportSize({ width: 1200, height: 700 });
    await seedSettings(page, { layoutTheme: "floating-islands", theme: "light" });
    await page.goto(HOME_URL);
    await waitForEntries(page);
    await page.keyboard.press("Control+\\");
    const panes = page.locator('.pane-tree:not(.retained) [data-region="pane"]');
    await expect(panes).toHaveCount(2);
    await page.waitForFunction(() => document.getAnimations().length === 0);
    const left = await panes.nth(0).boundingBox();
    const workspace = await page.locator('[data-region="panes"]').boundingBox();
    if (!left || !workspace) throw new Error("split panes have no boxes");
    const shot = (await page.screenshot({ animations: "disabled" })).toString("base64");
    const x = left.x + left.width + 4;
    const top = workspace.y, bottom = workspace.y + workspace.height;
    const [aboveTop, belowTop, aboveBottom, belowBottom] = await page.evaluate(async ({ shot, points }) => {
      const image = new Image();
      image.src = `data:image/png;base64,${shot}`;
      await image.decode();
      const canvas = new OffscreenCanvas(image.width, image.height);
      const context = canvas.getContext("2d")!;
      context.drawImage(image, 0, 0);
      const scale = image.width / innerWidth;
      return points.map(([x, y]) => {
        const [r, g, b] = context.getImageData(Math.floor(x * scale), Math.floor(y * scale), 1, 1).data;
        return 0.2126 * r + 0.7152 * g + 0.0722 * b;
      });
    }, { shot, points: [[x, top - 1.5], [x, top + 1.5], [x, bottom - 1.5], [x, bottom + 1.5]] as [number, number][] });
    // A clip at the workspace's edge cut the islands' shadows off there: the
    // gap stepped in colour across it (by about 22 at the bottom, where the
    // shadows fall; the natural gradient over these 3px is about 5).
    expect(Math.abs(aboveTop - belowTop)).toBeLessThan(10);
    expect(Math.abs(aboveBottom - belowBottom)).toBeLessThan(10);
  });

  test("Hairline Ledger's sidebar markers take the folder colour, not the text's (#1871)", async ({ page }) => {
    await seedSettings(page, { layoutTheme: "hairline-ledger", theme: "dark" });
    // A visited folder is listed under Recent, whose icon has no colour of its own.
    await page.addInitScript(() => localStorage.setItem("explorer-frecency", JSON.stringify([
      { path: "/home/user/Documents/project", accesses: [Date.now() - 60_000, Date.now()] },
    ])));
    await page.goto(HOME_URL);
    await waitForEntries(page);
    const marker = page.locator('.recent-item [data-region="sidebar-icon"]').first();
    await expect(marker).toBeVisible();
    const [fill, text, folder] = await marker.evaluate(el => {
      const probe = document.createElement("i");
      probe.style.color = "var(--icon-folder)";
      document.body.append(probe);
      const folder = getComputedStyle(probe).color;
      probe.remove();
      const label = el.closest('[data-region="sidebar-item"]')!.querySelector('[data-region="sidebar-label"]')!;
      return [getComputedStyle(el).backgroundColor, getComputedStyle(label).color, folder];
    });
    expect(rgb(fill)).toEqual(rgb(folder));
    expect(rgb(fill)).not.toEqual(rgb(text));
  });

  for (const variant of VIEW_VARIANTS) {
    test(`Hairline Ledger renders entries in ${variant.name} view`, async ({ page }) => {
      await seedSettings(page, { layoutTheme: "hairline-ledger", folderPeek: !variant.classic });
      await page.goto(HOME_URL);
      await waitForEntries(page);
      if (variant.viewMode !== "details") await switchViewMode(page, variant.viewMode);
      await expect(page.locator("html")).toHaveAttribute("data-layout", "hairline-ledger");
      const entry = page.locator(".entry-item:visible").first();
      await expect(entry).toBeVisible();
      const nameColor = () => entry.locator('[data-region="entry-name"]').first().evaluate(el => getComputedStyle(el).color);
      await entry.click();
      const selected = page.locator('[data-region="row"][aria-selected="true"]:visible').first();
      await expect(selected).toBeVisible();
      const [bg, fg, ink] = await selected.evaluate(el => {
        const style = getComputedStyle(el);
        return [style.backgroundColor, style.color, getComputedStyle(document.documentElement).getPropertyValue("--text-primary")];
      });
      expect(bg).not.toBe("rgba(0, 0, 0, 0)");
      expect(bg).not.toBe(fg);
      const fullInk = await page.evaluate(c => { const el = document.createElement("i"); el.style.color = c; document.body.append(el); const out = getComputedStyle(el).color; el.remove(); return out; }, ink);
      if (variant.viewMode !== "details") {
        // A selected tile or List entry is ruled, not inverted: no block of
        // ink (white in dark themes) round its picture (#1871), nor a column
        // of separate blocks down a List (#1789).
        expect(rgb(bg)).not.toEqual(rgb(fullInk));
        expect(await evenFrame(selected)).toBe(true);
      } else {
        // A selected Details row inverts ink and background.
        expect(rgb(fg)).not.toEqual(rgb(bg));
        expect(await evenFrame(selected)).toBe(false);
      }
      expect(parseFloat(await selected.evaluate(el => getComputedStyle(el).borderTopLeftRadius))).toBe(0);
      await expect(page.locator(`[data-region="file-list"][data-view="${variant.viewMode}"]:visible`)).toHaveCount(1);
      // The chrome is the ledger's monospace; file names keep the theme's
      // face, in every view (#1879).
      const font = (selector: string) => css(page, selector, "font-family");
      for (const chrome of ['[data-region="tab"]', '[data-region="status-bar"]', '[data-region="sidebar-label"]']) {
        expect(await font(chrome), chrome).toMatch(/^"IBM Plex Mono"/);
      }
      const names = page.locator('[data-region="entry-name"]:visible');
      expect(await names.first().evaluate(el => getComputedStyle(el).fontFamily)).toMatch(/^"Inter Variable"/);
      if (variant.viewMode !== "details") {
        // A selected (and hovered) tile's name is full ink, readable on the
        // tint (#2261); inverted, it faded to the background's (#1879).
        expect(rgb(await nameColor()).map(Math.round)).toEqual(rgb(fullInk).map(Math.round));
      }
    });
  }

  // #1789: List entries are separate cells with gaps between them, and a peek
  // card's rows too; inverted like a Details row, a selection read as a column
  // of black blocks (white in dark themes). They are ruled, as tiles are.
  for (const theme of ["light", "dark"]) {
    test(`Hairline Ledger rules a List selection, peek card included, not inverts it (${theme})`, async ({ page }) => {
      await seedSettings(page, { layoutTheme: "hairline-ledger", theme, viewMode: "list", folderPeek: true });
      await page.goto(HOME_URL);
      await waitForEntries(page);
      const shown = ".pane-tree:not(.retained)";
      await expect(page.locator(`${shown} [data-region="file-list"][data-view="list"]`)).toHaveCount(1);
      const folder = page.locator(`${shown} .entry-item[data-path="/home/user/Documents"]`);
      await folder.locator(":scope > .peek-caret").click();
      await expect(folder).toHaveAttribute("aria-expanded", "true");
      const child = page.locator(`${shown} [data-card-scroll] .entry-item`).first();
      await expect(child).toBeVisible();
      const name = child.locator('[data-region="entry-name"]').first();
      const unselectedName = await name.evaluate(el => getComputedStyle(el).color);
      const top = page.locator(`${shown} .entry-item[data-path="/home/user/Downloads"]`);
      await top.click();
      await child.click({ modifiers: [MULTI_SELECT_MODIFIER] });
      const ink = await page.evaluate(() => { const el = document.createElement("i"); el.style.color = "var(--text-primary)"; document.body.append(el); const out = getComputedStyle(el).color; el.remove(); return out; });
      for (const row of [top, child]) {
        await expect(row).toHaveAttribute("aria-selected", "true");
        const bg = await row.evaluate(el => getComputedStyle(el).backgroundColor);
        expect(bg).not.toBe("rgba(0, 0, 0, 0)");
        expect(rgb(bg), "no block of ink behind a selected List entry").not.toEqual(rgb(ink));
        expect(await evenFrame(row)).toBe(true);
      }
      // The name keeps its own colour, readable on the tint.
      expect(rgb(await name.evaluate(el => getComputedStyle(el).color))).toEqual(rgb(unselectedName));
    });
  }

  // #1891: Floating Islands (what a Windows Mica/Acrylic install migrated to)
  // had lost the selected tab's accent when its fill went (#1734).
  for (const layout of ["default", "floating-islands"]) {
    for (const theme of ["dark", "light"]) {
      test(`the selected tab carries the accent in ${layout}, ${theme} (#1891)`, async ({ page }) => {
        await page.setViewportSize({ width: 1100, height: 700 });
        await seedSettings(page, { layoutTheme: layout, theme });
        await page.goto(HOME_URL);
        await waitForEntries(page);
        await expect(page.locator("html")).toHaveAttribute("data-layout", layout);
        const tab = '[data-region="tab"][aria-selected="true"]';
        await expect(page.locator(tab)).toHaveCount(1);
        const accent = await page.evaluate(() => {
          const probe = Object.assign(document.createElement("span"), { style: "color: var(--accent)" });
          document.body.appendChild(probe);
          const color = getComputedStyle(probe).color;
          probe.remove();
          return color;
        });
        expect(await css(page, tab, "border-top-style")).toBe("solid");
        expect(await css(page, tab, "border-top-width")).toBe("2px");
        expect(rgb(await css(page, tab, "border-top-color"))).toEqual(rgb(accent));
        // Painted, not just computed: the accent's inner row at the tab's
        // middle (its outer row may share the outline's top row).
        const box = await rect(page, tab);
        const png = (await page.screenshot({ clip: { x: Math.floor(box.left + box.width / 2), y: Math.floor(box.top + 1), width: 1, height: 1 } })).toString("base64");
        const pixel = await page.evaluate(async (data) => {
          const image = new Image();
          image.src = `data:image/png;base64,${data}`;
          await image.decode();
          const context = Object.assign(document.createElement("canvas"), { width: 1, height: 1 }).getContext("2d")!;
          context.drawImage(image, 0, 0);
          return [...context.getImageData(0, 0, 1, 1).data.slice(0, 3)];
        }, png);
        rgb(accent).forEach((channel, i) => expect(Math.abs(channel - pixel[i]), `pixel ${pixel} vs accent ${accent}`).toBeLessThanOrEqual(12));
      });
    }
  }

  for (const layout of ["default", "hairline-ledger"]) {
    test(`a rule separates the sidebar from the file pane in ${layout} (#1879)`, async ({ page }) => {
      await page.setViewportSize({ width: 1100, height: 700 });
      await seedSettings(page, { layoutTheme: layout });
      await page.goto(HOME_URL);
      await waitForEntries(page);
      const sidebar = await rect(page, '[data-region="sidebar-body"]');
      const y = Math.round(sidebar.bottom - 40);
      // The sidebar's last column, the column inside it, and the pane beside it.
      const pixel = async (x: number) => {
        const png = (await page.screenshot({ clip: { x: Math.floor(x), y, width: 1, height: 1 } })).toString("base64");
        return page.evaluate(async (data) => {
          const image = new Image();
          image.src = `data:image/png;base64,${data}`;
          await image.decode();
          const context = Object.assign(document.createElement("canvas"), { width: 1, height: 1 }).getContext("2d")!;
          context.drawImage(image, 0, 0);
          return [...context.getImageData(0, 0, 1, 1).data.slice(0, 3)];
        }, png);
      };
      const edge = await pixel(sidebar.right - 0.5);
      const inside = await pixel(sidebar.right - 3.5);
      const pane = await pixel(sidebar.right + 3.5);
      // Sidebar and pane are one surface (to rounding); the rule is darker.
      inside.forEach((channel, i) => expect(Math.abs(channel - pane[i])).toBeLessThanOrEqual(2));
      const luma = ([r, g, b]: number[]) => 0.2126 * r + 0.7152 * g + 0.0722 * b;
      expect(luma(inside) - luma(edge)).toBeGreaterThan(8);
    });
  }
});
