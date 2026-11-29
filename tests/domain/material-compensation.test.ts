/**
 * Acrylic grey compensation (#1966): computed colours through the measured
 * acrylic model, not screen pixels.
 */
import { describe, expect, it } from "vitest";
import {
  MATERIAL_RESPONSE,
  compensate,
  compensateAcrylicSurfaces,
  lum,
  materialBackdrop,
  parseCssColor,
  type MaterialLayer,
  type MaterialResponse,
  type Rgb,
} from "$lib/domain/material-compensation";

const DARK = MATERIAL_RESPONSE.acrylic.dark;
const LIGHT = MATERIAL_RESPONSE.acrylic.light;
const ARTZEN: Rgb = [0x18, 0x1c, 0x1f];
const BLACK: Rgb = [0, 0, 0];

const over = (a: number, top: Rgb, below: Rgb): Rgb =>
  top.map((v, i) => a * v + (1 - a) * below[i]) as unknown as Rgb;

/** The pixel a stack of painted layers renders over wallpaper `w` on acrylic. */
function rendered(layers: readonly MaterialLayer[], colors: readonly Rgb[], w: Rgb, response: MaterialResponse): Rgb {
  return layers.reduce<Rgb>((below, { alpha }, i) => over(alpha, colors[i], below), materialBackdrop(w, response));
}

/** What the stack should look like: its theme colours over the raw wallpaper. */
function intended(layers: readonly MaterialLayer[], w: Rgb): Rgb {
  return layers.reduce<Rgb>((below, { target, alpha }) => over(alpha, target, below), w);
}

function expectClose(actual: Rgb, expected: Rgb, tolerance: number): void {
  for (let i = 0; i < 3; i++) expect(Math.abs(actual[i] - expected[i])).toBeLessThanOrEqual(tolerance);
}

describe("acrylic model (#1966 calibration, build 26200)", () => {
  const samples: [Rgb, Rgb, Rgb][] = [
    [[0, 0, 0], [54, 54, 54], [135, 135, 135]],
    [[0x40, 0x40, 0x40], [77, 77, 77], [158, 158, 158]],
    [[0x80, 0x80, 0x80], [100, 100, 100], [181, 181, 181]],
    [[255, 255, 255], [146, 146, 146], [227, 227, 227]],
    [[255, 0, 0], [255, 7, 7], [255, 123, 123]],
    [[0, 255, 0], [0, 183, 0], [95, 255, 95]],
    [[0, 0, 255], [40, 40, 255], [132, 132, 255]],
    [ARTZEN, [60, 64, 67], [142, 146, 149]],
  ];
  it.each(samples)("over %j reproduces the measured dark %j and light %j backdrops", (w, dark, light) => {
    expectClose(materialBackdrop(w, DARK), dark, 1);
    expectClose(materialBackdrop(w, LIGHT), light, 1);
  });
});

describe("compensate: one layer", () => {
  // Saturated wallpapers the material does not clip (it lifts light ones
  // further, so they are less saturated): there the backdrop is a neutral shift.
  const wallpapers: [string, Rgb, MaterialResponse][] = [
    ["black", BLACK, DARK],
    ["black", BLACK, LIGHT],
    ["grey", [128, 128, 128], DARK],
    ["grey", [128, 128, 128], LIGHT],
    ["saturated red", [200, 40, 40], DARK],
    ["saturated blue", [30, 60, 180], DARK],
    ["saturated red", [120, 40, 40], LIGHT],
    ["saturated blue", [30, 60, 140], LIGHT],
  ];
  const targets: Rgb[] = [ARTZEN, [60, 70, 90], [200, 190, 180]];

  for (const [name, w, response] of wallpapers) {
    it(`renders c·T + (1−c)·W over a ${name} wallpaper (L0 ${response.L0})`, () => {
      const shift = response.L0 - (1 - response.k) * lum(w);
      expectClose(materialBackdrop(w, response), [w[0] + shift, w[1] + shift, w[2] + shift], 1e-9);
      let checked = 0;
      for (const target of targets) {
        for (const alpha of [0.8, 0.9, 0.95]) {
          const layers = [{ target, alpha }];
          const { colors, clamped } = compensate(layers, response, lum(w));
          if (clamped) continue;
          checked++;
          expectClose(rendered(layers, colors, w, response), intended(layers, w), 1);
        }
      }
      expect(checked).toBeGreaterThan(0);
    });
  }

  it("leaves a fully opaque surface at its theme colour", () => {
    expect(compensate([{ target: ARTZEN, alpha: 1 }], DARK)).toEqual({ colors: [ARTZEN], clamped: false });
    expect(compensate([{ target: [250, 250, 250], alpha: 1 }], LIGHT, 255)).toEqual({
      colors: [[250, 250, 250]],
      clamped: false,
    });
  });

  it("Artzen over black: the issue's numbers", () => {
    const at = (alpha: number) => compensate([{ target: ARTZEN, alpha }], DARK);
    expectClose(at(0.8).colors[0], [10.5, 14.5, 17.5], 0.01);
    expect(at(0.8).clamped).toBe(false);
    // Feasibility edge: c >= 54 / (54 + 24) = 0.6923.
    expectClose(at(0.69).colors[0], [0, 4, 7], 0.01);
    expectClose(at(0.7).colors[0], [0.86, 4.86, 7.86], 0.01);
    // The default island coverage clamps to black-ish, keeping the hue.
    expect(at(0.545)).toEqual({ colors: [[0, 4, 7]], clamped: true });
    // ...which still removes most of the lift: about 25,27,29 over black
    // (verified through WebView2) against 38,40,42 uncompensated.
    expectClose(rendered([{ target: ARTZEN, alpha: 0.545 }], at(0.545).colors, BLACK, DARK), [25, 27, 29], 0.7);
    expectClose(rendered([{ target: ARTZEN, alpha: 0.545 }], [ARTZEN], BLACK, DARK), [38, 40, 42], 0.7);
  });

  it("clamps infeasible cases with one neutral offset, inside [0, 255]", () => {
    const cases: [Rgb, number, MaterialResponse, number][] = [
      [ARTZEN, 0.2, DARK, 0],
      [[5, 120, 200], 0.3, LIGHT, 0],
      // A bright wallpaper reference makes the offset negative: near-white clamps at 255.
      [[250, 245, 240], 0.3, LIGHT, 255],
    ];
    for (const [target, alpha, response, lw] of cases) {
      const { colors, clamped } = compensate([{ target, alpha }], response, lw);
      expect(clamped).toBe(true);
      const [c] = colors;
      for (const v of c) {
        expect(v).toBeGreaterThanOrEqual(0);
        expect(v).toBeLessThanOrEqual(255);
      }
      // Hue preserved: every channel moved by the same amount.
      expect(c[1] - c[0]).toBeCloseTo(target[1] - target[0], 9);
      expect(c[2] - c[0]).toBeCloseTo(target[2] - target[0], 9);
    }
  });
});

describe("compensate: stacked layers, bottom-up", () => {
  it("a body and an island render like one layer at their total coverage", () => {
    // Verified through WebView2: body 0.3 + island 0.7143 = one layer at 0.8.
    const body = { target: ARTZEN, alpha: 0.3 };
    const island = { target: ARTZEN, alpha: 1 - 0.2 / 0.7 };
    const single = compensate([{ target: ARTZEN, alpha: 0.8 }], DARK);
    const stacked = compensate([body, island], DARK);
    for (const w of [BLACK, [128, 128, 128], [200, 40, 40]] as Rgb[]) {
      expectClose(
        rendered([body, island], stacked.colors, w, DARK),
        rendered([{ target: ARTZEN, alpha: 0.8 }], single.colors, w, DARK),
        1e-9,
      );
    }
    // The body alone cannot cancel the floor; the island takes up the rest.
    expect(stacked.colors[0]).toEqual([0, 4, 7]);
    expect(stacked.clamped).toBe(true);
    expectClose(rendered([body, island], stacked.colors, BLACK, DARK), intended([body, island], BLACK), 1e-9);
  });

  it("an island over a fully compensated body keeps its theme colour", () => {
    const body = { target: [120, 120, 130] as Rgb, alpha: 0.6 };
    const island = { target: [60, 80, 100] as Rgb, alpha: 0.5 };
    const { colors, clamped } = compensate([body, island], DARK);
    expect(clamped).toBe(false);
    expectClose(colors[1], island.target, 1e-9);
    expectClose(rendered([body, island], colors, BLACK, DARK), intended([body, island], BLACK), 1e-9);
  });
});

describe("parseCssColor", () => {
  it("reads the computed forms a browser returns", () => {
    expect(parseCssColor("rgb(24, 28, 31)")).toEqual({ rgb: [24, 28, 31], alpha: 1 });
    expect(parseCssColor("rgba(24, 28, 31, 0.5)")).toEqual({ rgb: [24, 28, 31], alpha: 0.5 });
    expect(parseCssColor("rgba(0, 7, 12, 0.44)")).toEqual({ rgb: [0, 7, 12], alpha: 0.44 });
    expect(parseCssColor("rgb(24 28 31 / 50%)")).toEqual({ rgb: [24, 28, 31], alpha: 0.5 });
    const srgb = parseCssColor("color(srgb 0.2 0.4 1 / 0.35)");
    expect(srgb?.alpha).toBe(0.35);
    expectClose(srgb!.rgb, [51, 102, 255], 1e-9);
  });

  it("reads the forms other engines serialize (WebKit: tighter slashes, exponents, legacy rgba)", () => {
    expect(parseCssColor("rgba(31, 38, 43, 0.439144)")).toEqual({ rgb: [31, 38, 43], alpha: 0.439144 });
    const tight = parseCssColor("color(srgb 0.121098 0.148863 0.168/0.439144)");
    expect(tight?.alpha).toBe(0.439144);
    expectClose(tight!.rgb, [30.88, 37.96, 42.84], 0.01);
    const tiny = parseCssColor("color(srgb 1.2e-7 0.5 1)");
    expect(tiny?.alpha).toBe(1);
    expectClose(tiny!.rgb, [0, 127.5, 255], 1e-3);
    expect(parseCssColor(" rgb(0 7.08 11.96 / 0.3) ")).toEqual({ rgb: [0, 7.08, 11.96], alpha: 0.3 });
  });

  it("rejects what it cannot read", () => {
    for (const bad of ["", "red", "#181c1f", "rgb(1, 2)", "color(display-p3 0 0 0)", "rgb(300, 0, 0)", "rgb(none 0 0)"]) {
      expect(parseCssColor(bad)).toBeNull();
    }
  });
});

describe("compensateAcrylicSurfaces", () => {
  it("compensates the window body and both islands over it", () => {
    const out = compensateAcrylicSurfaces(
      { window: "rgba(24, 28, 31, 0.8)", island: "rgba(24, 28, 31, 0.5)", structural: "rgba(24, 28, 31, 0.4)" },
      "dark",
    );
    expect(out.window).toBe("rgb(10.5 14.5 17.5 / 0.8)");
    // The body already cancels the floor: the islands keep their colour.
    expect(out.island).toBe("rgb(24 28 31 / 0.5)");
    expect(out.structural).toBe("rgb(24 28 31 / 0.4)");
  });

  it("compensates dark themes with the dark response", () => {
    const dark = compensateAcrylicSurfaces({ window: "rgba(200, 200, 200, 0.9)" }, "dark");
    expect(dark.window).toBe("rgb(194 194 194 / 0.9)");
    // The light response would differ (135 floor): 200 - 135/9.
    expect(compensate([{ target: [200, 200, 200], alpha: 0.9 }], LIGHT).colors[0]).toEqual([185, 185, 185]);
  });

  it("leaves light themes uncompensated: they paint the plain theme fills (#1966 decision)", () => {
    const surfaces = {
      window: "rgba(230, 236, 244, 0.15)",
      island: "rgba(255, 255, 255, 0.296)",
      structural: "rgba(255, 255, 255, 0.217)",
    };
    expect(compensateAcrylicSurfaces(surfaces, "light")).toEqual({});
    expect(compensateAcrylicSurfaces(surfaces, "light", 128)).toEqual({});
  });

  it("leaves a malformed colour uncompensated", () => {
    expect(compensateAcrylicSurfaces({ window: "not a colour", island: "rgba(1, 2, 3, 0.5)" }, "dark")).toEqual({});
    const out = compensateAcrylicSurfaces({ window: "rgba(24, 28, 31, 0.8)", island: "bogus" }, "dark");
    expect(out.island).toBeUndefined();
    expect(out.window).toBeDefined();
  });
});
