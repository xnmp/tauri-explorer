import { test, expect, type Page } from "./fixtures";
import { seedSettings, waitForEntries } from "./helpers";

// #2101: the Date column was narrower than a date that shows its year
// ("17 Nov 2026"), so the cell wrapped and "2026" painted into the next row.

async function openGraph(page: Page, zoom: number) {
  await seedSettings(page, { zoomLevel: zoom, enableGitGraph: true }, { replace: true });
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto("/?path=/home/user/Documents/project");
  await waitForEntries(page);
  await page.keyboard.press("Control+Shift+p");
  await page.locator("input:focus").fill("Toggle Commit Graph");
  await page.keyboard.press("Enter");
  const view = page.getByTestId("git-graph-view");
  await expect(view.locator(".commit-row:not(.uncommitted) .date").first()).toBeVisible();
  return view;
}

for (const locale of ["en-GB", "en-US"]) {
  test.describe(`Date column (${locale})`, () => {
    test.use({ locale });

    for (const zoom of [80, 100, 150]) {
      test(`dates with a year stay on one line inside their row at ${zoom}%`, async ({ page }) => {
        const view = await openGraph(page, zoom);
        const report = await view.evaluate(element => {
          const cells = [...element.querySelectorAll<HTMLElement>(".commit-row:not(.uncommitted) .date")];
          const first = cells[0];
          // The widest date this format can produce: every month, a two-digit day.
          const formatter = new Intl.DateTimeFormat(undefined, { year: "numeric", month: "short", day: "numeric" });
          const probe = document.createElement("span");
          probe.className = first.className;
          probe.style.cssText = "position:absolute;visibility:hidden;width:auto;white-space:nowrap";
          first.parentElement!.appendChild(probe);
          let widest = 0;
          let widestText = "";
          for (let month = 0; month < 12; month++) {
            probe.textContent = formatter.format(new Date(2026, month, 28));
            const width = probe.getBoundingClientRect().width;
            if (width > widest) { widest = width; widestText = probe.textContent; }
          }
          probe.remove();
          return {
            count: cells.length,
            sample: first.textContent,
            widestText,
            overflow: widest - first.getBoundingClientRect().width,
            bad: cells.flatMap(cell => {
              const row = cell.closest(".commit-row")!.getBoundingClientRect();
              const box = cell.getBoundingClientRect();
              const lineHeight = parseFloat(getComputedStyle(cell).lineHeight) || parseFloat(getComputedStyle(cell).fontSize) * 1.5;
              const oneLine = cell.scrollHeight <= Math.ceil(lineHeight) + 1;
              const inside = box.top >= row.top - 0.5 && box.bottom <= row.bottom + 0.5;
              // Sub-pixel text width against the cell's box, both in the same
              // (zoomed) coordinates: WebKit's integer scrollWidth/clientWidth
              // disagree by a pixel under CSS zoom even for "now".
              const text = document.createRange();
              text.selectNodeContents(cell);
              const fits = text.getBoundingClientRect().width <= box.width + 0.5;
              return oneLine && inside && fits ? [] : [`${cell.textContent} oneLine=${oneLine} inside=${inside} fits=${fits}`];
            }),
          };
        });
        expect(report.count).toBeGreaterThan(0);
        expect(report.sample).toMatch(/\d{4}/);
        expect(report.bad).toEqual([]);
        // The default width fits the widest month too, not only the fixture's.
        expect(report.overflow, report.widestText).toBeLessThanOrEqual(0);
        if (zoom === 100 && locale === "en-GB") {
          await page.screenshot({ path: "screenshots/fix/git-graph-date-wrap/after.png" });
        }
      });
    }

    test("a narrowed Date column truncates with an ellipsis instead of wrapping", async ({ page }) => {
      const view = await openGraph(page, 100);
      const handle = view.getByTestId("handle-date");
      await handle.focus();
      await page.keyboard.press("Home");
      const cell = view.locator(".commit-row:not(.uncommitted) .date").first();
      const style = await cell.evaluate(element => {
        const computed = getComputedStyle(element);
        return {
          whiteSpace: computed.whiteSpace, textOverflow: computed.textOverflow,
          width: element.getBoundingClientRect().width,
          height: element.getBoundingClientRect().height,
          rowHeight: element.closest(".commit-row")!.getBoundingClientRect().height,
        };
      });
      expect(style.whiteSpace).toBe("nowrap");
      expect(style.textOverflow).toBe("ellipsis");
      expect(style.width).toBeLessThan(60);
      expect(style.height).toBeLessThanOrEqual(style.rowHeight);
    });
  });
}
