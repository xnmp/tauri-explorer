/**
 * E2E: Translucency Opacity setting (#1735, #1757). One slider, shown wherever the
 * unified Translucency setting is on (macOS and Windows), drives the Floating Islands coverage variables inline.
 */
import { test, expect, type Page } from "./fixtures";
import { parseCssColor } from "../src/lib/domain/material-compensation";
import { HOME_URL, applySettingsAndReload, pressShortcut, runPaletteCommand, seedSettings, waitForEntries } from "./helpers";

test.describe("Translucency Opacity (#1735)", () => {
  async function open(page: Page, { platform = "MacIntel", translucency = true, theme = "dark", extra = {} } = {}) {
    await page.addInitScript((value) => {
      Object.defineProperty(window.navigator, "platform", { get: () => value, configurable: true });
    }, platform);
    await seedSettings(page, {
      layoutTheme: "floating-islands",
      theme,
      translucency,
      ...extra,
    });
    await page.goto("/");
    // A simulated Windows page rewrites paths to backslashes, which the POSIX
    // mock filesystem cannot list: there are no rows to wait for.
    if (platform.startsWith("Win")) await expect(page.locator(".explorer").first()).toBeVisible();
    else await waitForEntries(page);
  }

  async function openSettings(page: Page) {
    await pressShortcut(page, ",", { ctrlKey: true });
    await expect(page.locator(".settings-dialog")).toBeVisible();
  }

  /** The island fill as the page computes it (a probe painted with the variable). */
  async function islandAlpha(page: Page): Promise<number> {
    return page.evaluate(() => {
      const probe = document.createElement("div");
      probe.style.background = "var(--islands-fill)";
      document.documentElement.appendChild(probe);
      const colour = getComputedStyle(probe).backgroundColor;
      probe.remove();
      // `rgba(r, g, b, a)` or the modern `color(srgb r g b / a)`; no alpha = opaque.
      const slash = /\/\s*([\d.]+%?)\s*\)/.exec(colour);
      const comma = /rgba\([^,]+,[^,]+,[^,]+,\s*([\d.]+)\s*\)/.exec(colour);
      const raw = slash?.[1] ?? comma?.[1];
      if (raw === undefined) return 1;
      return raw.endsWith("%") ? Number(raw.slice(0, -1)) / 100 : Number(raw);
    });
  }

  const slider = (page: Page) => page.locator(".translucency-opacity-input");

  test("moving the slider changes the island fill alpha live and persists", async ({ page }) => {
    await open(page);
    await expect(page.locator("html")).toHaveAttribute("data-material", "vibrancy");
    // Default 55% = today's dark defaults: alpha 1 - 0.455 / 0.7.
    expect(await islandAlpha(page)).toBeCloseTo(0.35, 2);

    await openSettings(page);
    await expect(slider(page)).toHaveValue("55");
    await slider(page).fill("20");
    // Dark island coverage 0.2 over body 0.11: alpha ~ 0.101.
    await expect.poll(() => islandAlpha(page)).toBeCloseTo(0.101, 2);
    const seeThrough = await islandAlpha(page);

    await slider(page).fill("100");
    await expect.poll(() => islandAlpha(page)).toBeCloseTo(1, 2);
    expect(await islandAlpha(page)).toBeGreaterThan(seeThrough);

    await slider(page).fill("20");
    await page.reload();
    await waitForEntries(page);
    expect(await islandAlpha(page)).toBeCloseTo(0.101, 2);
  });

  test("light themes change too and stay readable", async ({ page }) => {
    await open(page, { theme: "light" });
    const normal = await islandAlpha(page);
    await openSettings(page);
    await slider(page).fill("20");
    // The theme's panel colour carries its own alpha, so compare relatively:
    // light island alpha goes 0.98 -> 0.79 (x0.8), more see-through but readable.
    await expect.poll(async () => (await islandAlpha(page)) / normal).toBeLessThan(0.9);
    expect((await islandAlpha(page)) / normal).toBeGreaterThan(0.7);
  });

  // A user theme like Flexoki Light: opaque card, no --vibrancy-island-card.
  // `initial` makes the variable unset, so the layout's fallback applies.
  const OPAQUE_LIGHT_THEME = `:root {
    --vibrancy-island-card: initial;
    --background-solid: #fffcf0;
    --background-card: #f2efe4;
    --background-card-secondary: #e6e4d9;
  }`;

  test("a light theme without a vibrancy card still shows the material (#1953)", async ({ page }) => {
    await open(page, { platform: "Win32", theme: "light", extra: { translucencyOpacity: 83 } });
    await expect(page.locator("html")).toHaveAttribute("data-material", "acrylic");
    const builtIn = await islandAlpha(page);
    await page.addStyleTag({ content: OPAQUE_LIGHT_THEME });
    // Before #1953 the opaque card made the island ~0.99 opaque.
    const userTheme = await islandAlpha(page);
    expect(userTheme).toBeLessThan(0.5);
    expect(Math.abs(userTheme - builtIn)).toBeLessThan(0.05);
  });

  test("screenshot: opaque-card light theme over a wallpaper stand-in (#1953)", async ({ page }) => {
    await page.setViewportSize({ width: 1100, height: 700 });
    await open(page, { theme: "light", extra: { translucencyOpacity: 83 } });
    await expect(page.locator("html")).toHaveAttribute("data-material", "vibrancy");
    // The browser has no native material: a vivid backdrop stands in for the
    // wallpaper. `fixed`: the body is absolutely positioned, so the root box
    // has no height and a scrolling gradient tile would be zero pixels tall.
    await page.addStyleTag({
      content: `${OPAQUE_LIGHT_THEME}
        html { background: linear-gradient(135deg, #d14d41, #d0a215 35%, #879a39 65%, #205ea6) fixed !important; }`,
    });
    await page.screenshot({
      path: "screenshots/fix/light-theme-translucency/floating-islands-light-translucency.png",
      animations: "disabled",
    });
  });

  test("the setting beats a theme's own coverage values", async ({ page }) => {
    await open(page, { extra: { translucencyOpacity: 100 } });
    // A stylesheet value (a theme) loses to the inline setting.
    await page.addStyleTag({ content: ":root { --island-coverage-dark: 0.1; }" });
    expect(await islandAlpha(page)).toBeCloseTo(1, 2);
  });

  test("macOS vibrancy is not compensated (#1966)", async ({ page }) => {
    await open(page, { extra: { translucencyOpacity: 80 } });
    await expect(page.locator("html")).toHaveAttribute("data-material", "vibrancy");
    const style = await page.evaluate(() => {
      const root = document.documentElement;
      const probe = document.createElement("div");
      probe.style.backgroundColor = "var(--material-window-fill)";
      root.appendChild(probe);
      const theme = getComputedStyle(probe).backgroundColor;
      probe.remove();
      return {
        inline: root.style.getPropertyValue("--acrylic-window-fill"),
        body: getComputedStyle(document.querySelector(".explorer")!).backgroundColor,
        theme,
      };
    });
    expect(style.inline).toBe("");
    expect(style.body).toBe(style.theme);
  });

  test("on Linux with translucency on: no material, no backdrop, no Translucency row", async ({ page }) => {
    await open(page, { platform: "Linux x86_64" });
    const html = page.locator("html");
    await expect(html).not.toHaveAttribute("data-material");
    await expect(html).not.toHaveAttribute("data-native-backdrop");
    await openSettings(page);
    await expect(page.locator(".setting-label", { hasText: /^Translucency$/ })).toHaveCount(0);
    await expect(page.getByText("Translucency Opacity")).toHaveCount(0);
    const inline = await page.evaluate(() => document.documentElement.style.getPropertyValue("--island-coverage-dark"));
    expect(inline).toBe("");
  });

  test("with translucency off the opacity row is absent and variables are removed", async ({ page }) => {
    await open(page, { translucency: false });
    await openSettings(page);
    // The toggle row stays (macOS), the slider row is gone.
    await expect(page.locator(".setting-label", { hasText: /^Translucency$/ })).toHaveCount(1);
    await expect(page.getByText("Translucency Opacity")).toHaveCount(0);
    const inline = await page.evaluate(() => document.documentElement.style.getPropertyValue("--island-coverage"));
    expect(inline).toBe("");
  });

  test("a runtime toggle does not change the live window; a reload applies it", async ({ page }) => {
    await page.addInitScript(() => {
      Object.defineProperty(window.navigator, "platform", { get: () => "MacIntel", configurable: true });
    });
    await page.goto(HOME_URL);
    await applySettingsAndReload(page, { layoutTheme: "floating-islands", translucency: false });
    await waitForEntries(page);
    const html = page.locator("html");
    await expect(html).not.toHaveAttribute("data-material");

    await openSettings(page);
    await page.locator(".setting-row", { has: page.locator(".setting-label", { hasText: /^Translucency$/ }) }).locator(".toggle").click();
    await expect(slider(page)).toBeVisible();
    // The native window was created without a material: the page keeps its attributes.
    await expect(html).not.toHaveAttribute("data-material");
    await expect(html).not.toHaveAttribute("data-native-backdrop");

    await page.keyboard.press("Escape");
    await page.reload();
    await waitForEntries(page);
    await expect(html).toHaveAttribute("data-material", "vibrancy");
    await expect(html).toHaveAttribute("data-native-backdrop", "");

    // And back: turned off, the next window (here the reload) has no material.
    await applySettingsAndReload(page, { translucency: false });
    await waitForEntries(page);
    await expect(html).not.toHaveAttribute("data-material");
  });

  test.describe("Windows (acrylic)", () => {
    test("enabling translucency in Settings explains where it takes effect", async ({ page }) => {
      await open(page, { platform: "Win32", translucency: false });
      await openSettings(page);
      await page.getByPlaceholder("Filter settings...").fill("translucency");
      await page.locator(".setting-row", { has: page.locator(".setting-label", { hasText: /^Translucency$/ }) }).locator(".toggle").click();

      const toast = page.getByRole("status").filter({ hasText: "Translucency changes apply to new windows." });
      await expect(toast).toBeVisible();
      await expect(toast).toHaveCSS("opacity", "1");
      await expect(slider(page)).toBeVisible();
      await expect(page.locator("html")).not.toHaveAttribute("data-material");
    });

    test("disabling translucency from the command palette explains where it takes effect", async ({ page }) => {
      await open(page, { platform: "Win32" });
      await runPaletteCommand(page, "Toggle Translucency");

      await expect(page.getByRole("status").filter({ hasText: "Translucency changes apply to new windows." })).toBeVisible();
      await expect(page.locator("html")).toHaveAttribute("data-material", "acrylic");
      await openSettings(page);
      await expect(slider(page)).toHaveCount(0);
    });

    test("material, transparent body, coverage vars and the slider match macOS", async ({ page }) => {
      await open(page, { platform: "Win32" });
      const html = page.locator("html");
      await expect(html).toHaveAttribute("data-material", "acrylic");
      await expect(html).toHaveAttribute("data-native-backdrop", "");
      expect(await page.evaluate(() => getComputedStyle(document.body).backgroundColor)).toBe("rgba(0, 0, 0, 0)");
      const vars = await page.evaluate(() => {
        const style = document.documentElement.style;
        return ["--island-coverage-dark", "--material-window-coverage", "--material-window-coverage-dark"]
          .map((name) => style.getPropertyValue(name));
      });
      for (const value of vars) expect(value).not.toBe("");

      expect(await islandAlpha(page)).toBeCloseTo(0.35, 2);
      await openSettings(page);
      await slider(page).fill("20");
      await expect.poll(() => islandAlpha(page)).toBeCloseTo(0.101, 2);
      await slider(page).fill("100");
      await expect.poll(() => islandAlpha(page)).toBeCloseTo(1, 2);
    });

    /** The panes island's and window body's painted colours, and what they
     *  would be uncompensated (a probe painted with the theme's own fills). */
    async function paintedFills(page: Page) {
      return page.evaluate(() => {
        const paint = (value: string, property: "backgroundColor" | "backgroundImage") => {
          const probe = document.createElement("div");
          probe.style.background = value;
          document.documentElement.appendChild(probe);
          const colour = getComputedStyle(probe)[property];
          probe.remove();
          return colour;
        };
        const panes = document.querySelector<HTMLElement>('[data-region="panes"]')!;
        const explorer = document.querySelector<HTMLElement>(".explorer")!;
        return {
          island: getComputedStyle(panes).backgroundImage,
          themeIsland: paint(
            "linear-gradient(var(--islands-fill), var(--islands-fill)), var(--islands-fill-base)",
            "backgroundImage",
          ),
          body: getComputedStyle(explorer).backgroundColor,
          themeBody: paint("var(--material-window-fill)", "backgroundColor"),
          solid: paint("var(--background-solid)", "backgroundColor"),
        };
      });
    }

    const channels = (colour: string) => parseCssColor(colour)?.rgb ?? [Number.NaN, Number.NaN, Number.NaN];

    test("acrylic compensates the grey floor with a neutral offset (#1966)", async ({ page }) => {
      await open(page, { platform: "Win32", extra: { translucencyOpacity: 80 } });
      await expect(page.locator("html")).toHaveAttribute("data-material", "acrylic");
      // Settings, layout and theme land after first paint; the compensation
      // follows each. Acrylic lifts the backdrop: the body paints darker by
      // the same amount on every channel, so the theme's hue is kept.
      await expect(page.locator("html")).toHaveAttribute("data-layout-base", "floating-islands");
      const bodyOffsets = async () => {
        const fills = await paintedFills(page);
        const painted = channels(fills.body);
        return channels(fills.themeBody).map((v, i) => Math.round(v - painted[i]));
      };
      await expect
        .poll(async () => {
          const [r, g, b] = await bodyOffsets();
          return r > 1 && Math.abs(g - r) <= 1 && Math.abs(b - r) <= 1;
        })
        .toBe(true);
      const acrylic = await paintedFills(page);
      expect(acrylic.body).not.toBe(acrylic.themeBody);
      expect(acrylic.island).not.toBe(acrylic.themeIsland);

      // A slider change recompensates.
      await openSettings(page);
      await slider(page).fill("55");
      await expect.poll(() => islandAlpha(page)).toBeCloseTo(0.35, 2);
      await expect.poll(async () => (await paintedFills(page)).island).not.toBe(acrylic.island);
    });

    test("light themes on acrylic paint the plain theme fills (#1966 decision)", async ({ page }) => {
      await open(page, { platform: "Win32", theme: "light", extra: { translucencyOpacity: 80 } });
      const html = page.locator("html");
      await expect(html).toHaveAttribute("data-material", "acrylic");
      await expect(html).toHaveAttribute("data-layout-base", "floating-islands");
      await expect.poll(() => page.evaluate(() => getComputedStyle(document.documentElement).colorScheme)).toBe("light");
      // Settled state: no compensated fill, and painted = theme fill.
      await expect
        .poll(async () => {
          const fills = await paintedFills(page);
          return fills.body === fills.themeBody && fills.island === fills.themeIsland;
        })
        .toBe(true);
      const inline = await page.evaluate(() =>
        ["--acrylic-window-fill", "--acrylic-islands-fill", "--acrylic-islands-structural-fill"].map((name) =>
          document.documentElement.style.getPropertyValue(name),
        ),
      );
      expect(inline).toEqual(["", "", ""]);
    });

    test("reduced transparency keeps acrylic surfaces solid (#1966)", async ({ page, browserName }) => {
      test.skip(browserName !== "chromium", "media feature emulation needs CDP");
      const cdp = await page.context().newCDPSession(page);
      await cdp.send("Emulation.setEmulatedMedia", {
        features: [{ name: "prefers-reduced-transparency", value: "reduce" }],
      });
      await open(page, { platform: "Win32" });
      await expect(page.locator("html")).toHaveAttribute("data-material", "acrylic");
      await expect(page.locator("html")).toHaveAttribute("data-layout-base", "floating-islands");
      const fills = await paintedFills(page);
      expect(fills.body).toBe(fills.solid);
    });

    test("Settings shows one Translucency toggle and no backdrop rows", async ({ page }) => {
      await open(page, { platform: "Win32" });
      await openSettings(page);
      await expect(page.locator(".setting-label", { hasText: /^Translucency$/ })).toHaveCount(1);
      await expect(slider(page)).toBeVisible();
      await expect(page.getByText("Window Backdrop")).toHaveCount(0);
      await expect(page.getByText("Backdrop Opacity")).toHaveCount(0);
    });
  });

  for (const [label, platform] of [["macos", "MacIntel"], ["windows", "Win32"]] as const) {
    test(`screenshot: Appearance > Translucency (${label})`, async ({ page }) => {
      await page.setViewportSize({ width: 1100, height: 760 });
      await open(page, { platform, extra: { translucencyOpacity: 40 } });
      await openSettings(page);
      await slider(page).scrollIntoViewIfNeeded();
      await expect(page.locator(".setting-label", { hasText: /^Translucency$/ })).toBeVisible();
      await expect(slider(page)).toBeVisible();
      await page.screenshot({
        path: `screenshots/feat/unified-translucency/settings-${label}.png`,
        animations: "disabled",
      });
    });
  }
});
