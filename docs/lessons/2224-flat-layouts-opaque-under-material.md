# #2224, #2225: Soft Cards and Hairline Ledger hid the window material

## Symptom

On Windows 11 with Translucency on, only Floating Islands looked translucent.
Soft Cards showed opaque cards over a bare acrylic backdrop ("the islands are
opaque while the outer container is translucent"), and Hairline Ledger was
fully opaque.

## Cause

Not a Windows code path: nothing in the layout CSS or the translucency state is
gated on the platform beyond which material is named.
The material surface contract (#1789) lives in `layouts/window-surfaces.css`
and `routes/+page.svelte`, scoped to `[data-layout-base="default"]` and
`[data-layout-base="floating-islands"]`. The two lazily loaded built-ins have
their own base ids and set an opaque `--layout-surface` (a card gradient over
`--background-solid`) with no material branch. Components paint
`var(--layout-surface, <material surface>)`, so the layout's opaque value always
won. Soft Cards also cleared its backdrop under `[data-native-backdrop]` (pane
1.0, gap 0.0); the Ledger's paper on `[data-region="app"]` covered everything
(1.0 everywhere).

## Fix

Each layout fades its own colours under `[data-material]`, reusing the flat
layouts' `--material-surface-coverage` and the #1789 compositing formula
(shared as `--material-card-opaque` / `--material-card-secondary-opaque`):

- The Ledger is gapless, so it uses Default's model: body bare, each surface
  its opaque colour at the coverage, chrome on the pane transparent.
- Soft Cards has a backdrop under its cards. Fading both to the coverage would
  compound (cards ~0.97), so the backdrop is the page tint and each card uses
  Floating Islands' alpha `1 - (1 - surface) / (1 - tint)` (dark 0.6, light 0.79
  at the default), which hides 0.82 in total.

## Gotchas

- Default was already translucent on Windows (0.82 in the simulation, the same
  as macOS). If a Windows user still calls Default "opaque", the cause is the
  coverage curve over acrylic's grey floor, not a missing rule. Diagnose that on
  hardware before changing `SURFACE` in `domain/vibrancy-opacity.ts`.
- The lazy layout sheet is injected after first paint: wait for
  `style[data-layout-sheet]` before measuring.
- Probe with `e2e/material-pixels.ts`, not computed styles. The Win32
  simulation has no rows (paths become backslashes), which suits surface
  probes.
- The Ledger's address field stays opaque `--background-solid`, which is part
  of its design.
