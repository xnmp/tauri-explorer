/**
 * E2E: the lazily loaded flat layouts under a window material (#2224, #2225).
 * On Windows, Soft Cards painted opaque cards over a bare material ("the
 * islands are opaque while the outer container is translucent") and Hairline
 * Ledger painted every surface opaque, so translucency showed only in
 * Floating Islands. Each layout's panes and sidebar must hide the flat
 * layouts' surface coverage (0.82 at the default slider), as Default does,
 * and stay opaque on an opaque window. Measured from pixels over a black and
 * a white backdrop (e2e/material-pixels.ts): computed styles cannot show
 * layers compounding.
 */
import { test, expect, type Page } from "./fixtures";
import { seedSettings } from "./helpers";
import { hideContent, materialShot } from "./material-pixels";

async function open(page: Page, layoutTheme: string, theme: string, translucency: boolean) {
  // Windows: the reports' platform; its material is acrylic.
  await page.addInitScript(() => {
    Object.defineProperty(window.navigator, "platform", { get: () => "Win32", configurable: true });
  });
  await seedSettings(page, { layoutTheme, theme, translucency });
  await page.goto("/");
  await expect(page.locator("html")).toHaveAttribute("data-layout", layoutTheme);
  // The lazily loaded layout's sheet is injected after first paint.
  await expect(page.locator("style[data-layout-sheet]")).not.toHaveCount(0);
  if (translucency) await expect(page.locator("html")).toHaveAttribute("data-material", "acrylic");
  await expect(page.locator('[data-region="sidebar"]').first()).toBeVisible();
  await hideContent(page);
}

/** Share of the material hidden by the pane card, the sidebar and the gap
 *  left of the sidebar (the window body in Soft Cards). */
async function surfaces(page: Page) {
  const box = async (selector: string) => (await page.locator(selector).first().boundingBox())!;
  const panes = await box('[data-region="panes"]');
  const sidebar = await box('[data-region="sidebar"]');
  const shot = await materialShot(page);
  return {
    pane: shot.at(panes.x + panes.width * 0.6, panes.y + panes.height - 30).alpha,
    sidebar: shot.at(sidebar.x + 20, sidebar.y + sidebar.height - 30).alpha,
    gap: shot.at(sidebar.x - 3, sidebar.y + sidebar.height / 2).alpha,
  };
}

test.describe("flat layouts under a window material (#2224, #2225)", () => {
  for (const layoutTheme of ["soft-cards", "hairline-ledger"]) {
    for (const theme of ["dark", "light"]) {
      test(`${layoutTheme} (${theme}): panes and sidebar show the material`, async ({ page }) => {
        await open(page, layoutTheme, theme, true);
        const glass = await surfaces(page);
        // Before #2224 both were 1: fully opaque.
        expect(glass.pane).toBeGreaterThan(0.79);
        expect(glass.pane).toBeLessThan(0.85);
        expect(glass.sidebar).toBeGreaterThan(0.79);
        expect(glass.sidebar).toBeLessThan(0.85);
        if (layoutTheme === "soft-cards") {
          // The backdrop between the cards is the window tint, not bare
          // material (0 before #2225), and the cards hide more than it.
          expect(glass.gap).toBeGreaterThan(0.1);
          expect(glass.gap).toBeLessThan(glass.pane - 0.05);
        }
      });
    }

    test(`${layoutTheme}: an opaque window stays opaque`, async ({ page }) => {
      await open(page, layoutTheme, "dark", false);
      const solid = await surfaces(page);
      expect(solid.pane).toBeGreaterThan(0.99);
      expect(solid.sidebar).toBeGreaterThan(0.99);
      expect(solid.gap).toBeGreaterThan(0.99);
    });
  }
});
