/**
 * Acrylic grey compensation (#1966). Windows 11 acrylic
 * (`DWMSBT_TRANSIENTWINDOW`, what `window-vibrancy` applies on build >= 22523)
 * ignores the tint colour and remaps the wallpaper W's luminance into a fixed
 * band, keeping hue and saturation:
 *
 *   B = SetLum(W, L0 + k·Lum(W))      (8-bit sRGB, W3C blend-mode Lum/SetLum)
 *
 * Without clipping that is a neutral shift, B = W + (L0 − (1−k)·Lum(W)), so a
 * dark wallpaper is lifted to at least L0: the grey that washed translucent
 * dark themes out. Each translucent surface is painted with its theme colour
 * minus a shared neutral offset chosen so the floor cancels: the window then
 * looks like the theme alpha-blended over the raw wallpaper.
 *
 * Layers are solved bottom-up (window body, then an island on it). Each layer
 * cancels the floor still showing through it; when the body cannot (its offset
 * would push a channel out of [0, 255]) the island above takes up the rest.
 * The offset is one number for all three channels, clamped to what every
 * channel can take, so clamping never shifts hue. The target is the
 * uncompensated stack over the raw wallpaper, so a stack renders like one layer
 * of the same colour at its total coverage, and an island over a fully
 * compensated body keeps its theme colour.
 *
 * Pure: the page resolves the surface colours (`state/acrylic-compensation.ts`).
 */

export type Rgb = readonly [number, number, number];

export interface MaterialResponse {
  /** Backdrop luminance over a black wallpaper, 0-255. */
  readonly L0: number;
  /** Share of the wallpaper's luminance the backdrop keeps. */
  readonly k: number;
}

/**
 * Measured on Windows 11 build 26200 with Transparency effects on (#1966,
 * calibration script in the issue); the model reproduces all 16 samples to
 * within 0.7/255. Mica samples only the wallpaper, so it is not modelled.
 */
export const MATERIAL_RESPONSE = {
  acrylic: {
    dark: { L0: 54, k: 92 / 255 },
    light: { L0: 135, k: 92 / 255 },
  },
} as const satisfies Record<string, Record<"dark" | "light", MaterialResponse>>;

/** W3C blend-mode luminance. */
export function lum([r, g, b]: Rgb): number {
  return 0.3 * r + 0.59 * g + 0.11 * b;
}

function clipColor(c: Rgb): Rgb {
  const l = lum(c);
  const n = Math.min(...c);
  const x = Math.max(...c);
  let out = c;
  if (n < 0) out = out.map((v) => l + ((v - l) * l) / (l - n)) as unknown as Rgb;
  if (x > 255) out = out.map((v) => l + ((v - l) * (255 - l)) / (x - l)) as unknown as Rgb;
  return out;
}

/** What the material shows over wallpaper `w` (the measured model). */
export function materialBackdrop(w: Rgb, response: MaterialResponse): Rgb {
  const d = response.L0 + response.k * lum(w) - lum(w);
  return clipColor([w[0] + d, w[1] + d, w[2] + d]);
}

/** One translucent surface: its opaque theme colour and its own alpha. */
export interface MaterialLayer {
  readonly target: Rgb;
  readonly alpha: number;
}

export interface Compensation {
  /** The colour to paint each layer with, at its unchanged alpha. */
  readonly colors: Rgb[];
  /** Whether some layer could not cancel all the floor showing through it. */
  readonly clamped: boolean;
}

/**
 * The colours to paint `layers` (bottom-up) with so the floor the material
 * adds cancels. `wallpaperLum` is the reference wallpaper luminance: 0 cancels
 * exactly the floor over black, the conservative default.
 */
export function compensate(
  layers: readonly MaterialLayer[],
  response: MaterialResponse,
  wallpaperLum = 0,
): Compensation {
  // The neutral excess the stack so far shows over its target: the material's
  // own floor, then whatever each layer leaves of it.
  let excess = response.L0 - (1 - response.k) * wallpaperLum;
  let clamped = false;
  const colors = layers.map(({ target, alpha }) => {
    if (!(alpha > 0)) return target;
    const a = Math.min(1, alpha);
    const ideal = ((1 - a) * excess) / a;
    const offset = Math.min(Math.min(...target), Math.max(Math.max(...target) - 255, ideal));
    if (Math.abs(offset - ideal) > 1e-9) clamped = true;
    excess = (1 - a) * excess - a * offset;
    return target.map((v) => v - offset) as unknown as Rgb;
  });
  return { colors, clamped };
}

export interface CssColor {
  readonly rgb: Rgb;
  readonly alpha: number;
}

const NUMBER = String.raw`(-?[\d.]+(?:e-?\d+)?)(%?)`;
const RGB_FUNCTION = new RegExp(
  String.raw`^rgba?\(\s*${NUMBER}[\s,]+${NUMBER}[\s,]+${NUMBER}(?:\s*[,/]\s*${NUMBER})?\s*\)$`,
);
const SRGB_FUNCTION = new RegExp(
  String.raw`^color\(\s*srgb\s+${NUMBER}\s+${NUMBER}\s+${NUMBER}(?:\s*/\s*${NUMBER})?\s*\)$`,
);

/** A computed sRGB colour (`rgb()`, `rgba()` or `color(srgb …)`), or null. */
export function parseCssColor(value: string): CssColor | null {
  const text = value.trim();
  const rgbMatch = RGB_FUNCTION.exec(text);
  const srgbMatch = rgbMatch ? null : SRGB_FUNCTION.exec(text);
  const match = rgbMatch ?? srgbMatch;
  if (!match) return null;
  const channelScale = srgbMatch ? 255 : 1;
  const channel = (i: number): number => {
    const n = Number(match[i]);
    return match[i + 1] === "%" ? (n * 255) / 100 : n * channelScale;
  };
  const rgb: Rgb = [channel(1), channel(3), channel(5)];
  const alphaText = match[7];
  const alpha = alphaText === undefined ? 1 : match[8] === "%" ? Number(alphaText) / 100 : Number(alphaText);
  const values = [...rgb, alpha];
  if (values.some((v) => !Number.isFinite(v))) return null;
  if (rgb.some((v) => v < 0 || v > 255) || alpha < 0 || alpha > 1) return null;
  return { rgb, alpha };
}

/** Fixed decimals without float noise: 0.29592199999999996 -> "0.295922". */
const decimals = (n: number, places: number): string => String(Number(n.toFixed(places)));

export function formatCssColor({ rgb, alpha }: CssColor): string {
  return `rgb(${rgb.map((v) => decimals(v, 2)).join(" ")} / ${decimals(alpha, 6)})`;
}

/** The translucent surfaces a page paints over the material, as computed colours. */
export interface MaterialSurfaces {
  /** The window body, directly over the material. */
  readonly window: string;
  /** Content and structural islands, each over the window body. */
  readonly island?: string;
  readonly structural?: string;
}

export type CompensatedSurfaces = { -readonly [K in keyof MaterialSurfaces]?: string };

/**
 * Compensated colours for the page's surfaces under acrylic in `scheme`. A
 * surface whose colour (or whose body's colour) does not parse is left out,
 * so the page paints it uncompensated.
 *
 * Dark themes only (#1966 decision). Light acrylic lifts surfaces toward a
 * colour a light theme already has, and its theme colours are bright enough
 * that the offset is large: with the black reference (`wallpaperLum` 0) it
 * over-corrects bright wallpapers (light acrylic dims white) and costs text
 * contrast. Revisit with a measured wallpaper luminance.
 */
export function compensateAcrylicSurfaces(
  surfaces: MaterialSurfaces,
  scheme: "light" | "dark",
  wallpaperLum = 0,
): CompensatedSurfaces {
  if (scheme !== "dark") return {};
  const response = MATERIAL_RESPONSE.acrylic.dark;
  const body = parseCssColor(surfaces.window);
  if (!body) return {};
  const layer = ({ rgb, alpha }: CssColor): MaterialLayer => ({ target: rgb, alpha });
  const [bodyColor] = compensate([layer(body)], response, wallpaperLum).colors;
  const out: CompensatedSurfaces = { window: formatCssColor({ rgb: bodyColor, alpha: body.alpha }) };
  for (const key of ["island", "structural"] as const) {
    const parsed = parseCssColor(surfaces[key] ?? "");
    if (!parsed) continue;
    const [, color] = compensate([layer(body), layer(parsed)], response, wallpaperLum).colors;
    out[key] = formatCssColor({ rgb: color, alpha: parsed.alpha });
  }
  return out;
}
