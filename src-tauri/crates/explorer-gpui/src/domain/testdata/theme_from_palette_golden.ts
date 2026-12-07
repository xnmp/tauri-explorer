// Regenerates theme_from_palette_golden.json from the WebView's own
// `buildTheme` (domain::theme_from_palette golden test, batch L2):
//   bun run theme_from_palette_golden.ts > theme_from_palette_golden.json
import { buildTheme } from "../../../../../../src/lib/domain/theme-from-palette.ts";
const palettes: [string, string[]][] = [
  ["night", ["#1a2233", "#5de5d5", "#31425c", "#d98500", "#88a0c8", "#223044"]],
  ["beach", ["#f4e9d8", "#e0c9a6", "#3a7ca5", "#d9a05b", "#ffffff", "#81c3d7"]],
  ["forest", ["#0b2412", "#2e5e3a", "#86a873", "#d6e2c4", "#5b3a29"]],
  ["mono-grey", ["#808080", "#7a7a7a", "#858585"]],
  ["neon", ["#ff00ff", "#00ffff", "#111111", "#ffff00"]],
  ["one", ["#334455"]],
];
const out: Record<string, unknown> = {};
for (const [name, p] of palettes) out[name] = buildTheme(p, `img-${name}`, name);
console.log(JSON.stringify(out, null, 1));
