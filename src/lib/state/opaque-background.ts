/** The opaque theme background, as cached for windows that have yet to boot. */

import { EXPLORER_BG_RGBA_KEY, savePersisted, savePersistedRaw } from "./persisted";

export type Rgba = readonly [number, number, number, number];

/** Cache the page's background for the next opaque window to paint before it
 *  boots, and return it. Call only while the page is opaque: a translucent
 *  body is transparent (#1757). */
export function saveOpaqueBackground(): Rgba | null {
  const raw = getComputedStyle(document.body).backgroundColor || "";
  // Raw CSS color string, not JSON — app.html's pre-paint script reads
  // this key directly, so the exact format must be preserved.
  if (raw) savePersistedRaw("explorer-bg", raw);
  const match = raw.match(/[\d.]+/g);
  if (match && match.length >= 3) {
    const vals = match.map(Number);
    const isFloat = vals[0] <= 1 && vals[1] <= 1 && vals[2] <= 1 && raw.includes("color(");
    const r = isFloat ? Math.round(vals[0] * 255) : vals[0];
    const g = isFloat ? Math.round(vals[1] * 255) : vals[1];
    const b = isFloat ? Math.round(vals[2] * 255) : vals[2];
    const a = vals[3] !== undefined
      ? Math.round((isFloat || vals[3] <= 1 ? vals[3] : vals[3] / 255) * 255)
      : 255;
    const rgba: Rgba = [r, g, b, a];
    savePersisted(EXPLORER_BG_RGBA_KEY, rgba);
    return rgba;
  }
  return null;
}
