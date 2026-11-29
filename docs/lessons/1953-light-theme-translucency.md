# #1953: light user themes hid the window material

## Symptom

With Translucency on and Floating Islands, a user theme such as Flexoki Light
looked fully opaque on Windows. Built-in light themes did not.

## Cause

The light coverage values (`domain/vibrancy-opacity.ts`, island 0.983 at the
default) are not the whole story: they multiply the panel colour
`--islands-panel-l`, and every built-in light theme sets
`--vibrancy-island-card` to about 30% alpha. The layout fell back to
`--background-card` when a theme had no vibrancy card, and user themes have an
opaque card, so their islands hid ~99% of the material.

## Fix

The fallback is now the card at 30% alpha, matching the built-in themes
(`layouts/floating-islands.css`). The slider curve is unchanged.

## Gotchas

- The "coverage" numbers are only total coverage for an opaque panel. Measure
  the real island alpha (`islandAlpha` in `e2e/translucency-opacity.spec.ts`)
  before blaming the curve: the first diagnosis here did, wrongly.
- Evidence over a stand-in wallpaper: `body` is absolutely positioned, so the
  root box has no height. A root `background` gradient needs `fixed` or its
  tile is zero pixels tall and the page looks white.
