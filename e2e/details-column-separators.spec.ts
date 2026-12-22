import { test, expect } from "./fixtures";
import { seedSettings } from "./helpers";

// #1644: Details column headers show a hairline separator at each column
// boundary, centred in the resize hit area so it marks where dragging resizes.
test("details headers draw a visible hairline at every column boundary", async ({ page }) => {
  await seedSettings(page, { zoomLevel: 100 }, { replace: true });
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto("/?path=/home/user/Documents&viewMode=details");
  await expect(page.locator(".details-view .entry-item").first()).toBeVisible();

  const separators = await page.locator(".pane-tree:not(.retained) .column-resize-handle").evaluateAll(handles =>
    handles.map(handle => {
      const line = getComputedStyle(handle, "::after");
      const header = getComputedStyle(handle.closest(".column-headers")!);
      const box = handle.getBoundingClientRect();
      return {
        content: line.content,
        width: line.width,
        color: line.backgroundColor,
        headerColor: header.backgroundColor,
        handleWidth: box.width,
        headerHeight: handle.closest(".column-headers")!.getBoundingClientRect().height,
        lineHeight: parseFloat(line.height),
      };
    }));

  expect(separators.length).toBeGreaterThanOrEqual(3);
  for (const separator of separators) {
    expect(separator.content).toBe('""');
    expect(separator.width).toBe("1px");
    expect(separator.color).not.toBe("rgba(0, 0, 0, 0)");
    expect(separator.color).not.toBe(separator.headerColor);
    expect(separator.lineHeight).toBeGreaterThan(0);
    expect(separator.lineHeight).toBeLessThan(separator.headerHeight);
  }

  await page.locator(".column-headers").first().screenshot({ path: "screenshots/fix/hairline-column-separators/headers.png" });
});

test("a column separator grows into the panel dividers' accent line on hover (#2260)", async ({ page }) => {
  await page.setViewportSize({ width: 1200, height: 600 });
  await page.goto("/?path=/home/user/Documents&viewMode=details");
  const handle = page.locator(".pane-tree:not(.retained) .column-resize-handle").first();
  await expect(handle).toBeVisible();
  const look = () => handle.evaluate(element => {
    const line = getComputedStyle(element, "::after");
    const probe = document.createElement("i");
    probe.style.color = "var(--accent)";
    element.append(probe);
    const accent = getComputedStyle(probe).color;
    probe.remove();
    const own = getComputedStyle(element);
    return { width: line.width, accent: line.backgroundColor === accent, hitArea: own.backgroundColor, opacity: own.opacity };
  });
  expect(await look()).toEqual({ width: "1px", accent: false, hitArea: "rgba(0, 0, 0, 0)", opacity: "1" });
  await handle.hover();
  await expect.poll(look).toEqual({ width: "3px", accent: true, hitArea: "rgba(0, 0, 0, 0)", opacity: "1" });
  if (process.env.CAPTURE_EVIDENCE) await page.screenshot({ path: "screenshots/feat/column-resize-indicator/hover.png", animations: "disabled" });
});
