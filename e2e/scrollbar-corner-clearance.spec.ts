/**
 * A thickened scrollbar thumb keeps clear of a rounded card corner (#2245).
 *
 * The thumb grows on hover by shrinking its transparent border, which also
 * moved its ends toward the track ends: the flat-topped thumb then sat right
 * where the card's rounded corner finishes. Hovering must change only the
 * thumb's thickness; its ends stay where the idle thumb has them, below the
 * corner. Measured on painted pixels (scrollbar pseudo-elements have no
 * computed style) in WebKit, whose classic 8px scrollbars show in headless.
 */
import type { Page } from "@playwright/test";
import { test, expect } from "./fixtures";
import { seedSettings, waitForEntries } from "./helpers";
import { captureEvidence } from "./evidence-shots";

const RADIUS = 14; // Floating Islands' --layout-radius, CSS px

/** Viewport-px y of the thumb's top edge, read upward from a point inside it. */
async function thumbTop(page: Page, x: number, scrollerTop: number, zoom: number): Promise<number> {
  await page.waitForTimeout(150); // let the hover restyle paint
  const png = (await page.screenshot()).toString("base64");
  return page.evaluate(async ({ png, x, scrollerTop, zoom }) => {
    const img = new Image();
    img.src = `data:image/png;base64,${png}`;
    await img.decode();
    const dpr = img.width / window.innerWidth;
    const c = document.createElement("canvas");
    c.width = img.width;
    c.height = img.height;
    const ctx = c.getContext("2d")!;
    ctx.drawImage(img, 0, 0);
    const px = (y: number) => Array.from(ctx.getImageData(Math.round(x * dpr), Math.round(y * dpr), 1, 1).data.slice(0, 3));
    const inside = px(scrollerTop + 60 * zoom);
    for (let y = scrollerTop + 60 * zoom; y > scrollerTop - 10; y -= 1 / dpr) {
      const p = px(y);
      if (Math.hypot(p[0] - inside[0], p[1] - inside[1], p[2] - inside[2]) > 25) return y + 1 / dpr;
    }
    return NaN;
  }, { png, x, scrollerTop, zoom });
}

test.describe("scrollbar thumb at a rounded corner @webkit", () => {
  test.skip(({ browserName }) => browserName !== "webkit", "Chromium hides scrollbars headless; WebKit shows classic ones");

  for (const zoom of [100, 140]) {
    test(`hovering does not move the thumb's ends toward the corner (zoom ${zoom})`, async ({ page }) => {
      await seedSettings(page, { theme: "light", layoutTheme: "floating-islands", zoomLevel: zoom }, { replace: true });
      await page.setViewportSize({ width: 1300, height: 360 }); // short: the sidebar overflows
      await page.goto("/?path=/home/user");
      await waitForEntries(page);
      const g = await page.locator(".sidebar-view").evaluate((el) => {
        const r = el.getBoundingClientRect();
        return { top: r.top, left: r.left, right: r.right, scrolls: el.scrollHeight > el.clientHeight };
      });
      expect(g.scrolls, "the sidebar must overflow").toBe(true);
      const x = g.right - 4 * (zoom / 100); // centre of the 8px gutter

      // Pointer over the scroller (thumb 4px), then on the thumb (6px).
      // Hovered, the thumb used to start R+1 (over the scroller R+2) CSS px below the scroller top; it must start clearly lower.
      const minTop = (RADIUS + 2.4) * (zoom / 100);
      await page.mouse.move(g.left + 60, g.top + 100);
      const overScroller = (await thumbTop(page, x, g.top, zoom / 100)) - g.top;
      await page.mouse.move(x, g.top + 80);
      const overThumb = (await thumbTop(page, x, g.top, zoom / 100)) - g.top;

      if (captureEvidence && zoom === 140) {
        await page.screenshot({
          path: "screenshots/fix/scrollbar-corner-hover/after.png",
          clip: { x: g.right - 70, y: Math.max(0, g.top - 20), width: 90, height: 110 },
        });
      }
      expect(overScroller, "thumb top while the pointer is over the sidebar").toBeGreaterThanOrEqual(minTop);
      expect(overThumb, "thumb top while the pointer is on the thumb").toBeGreaterThanOrEqual(minTop);
    });
  }
});
