/**
 * Acrylic grey compensation (#1966): paints the translucent surfaces of an
 * acrylic window with colours that cancel the luminance floor Windows adds
 * (maths in `domain/material-compensation.ts`).
 *
 * The page's surface colours are resolved, not read from a theme list, so user
 * themes and layouts are compensated too: a probe is painted with the same
 * uncompensated variables the page paints with (`--material-window-fill` in
 * `routes/+page.svelte`, `--islands-fill` and `--islands-structural-fill` in
 * `layouts/floating-islands.css`), and its computed colour gives each
 * surface's colour and alpha. The results go inline on the root as
 * `--acrylic-*-fill`, which only the `[data-material="acrylic"]` rules read,
 * and never under `prefers-reduced-transparency`.
 */

import { compensateAcrylicSurfaces, type MaterialSurfaces } from "$lib/domain/material-compensation";

const OUTPUT = {
  window: "--acrylic-window-fill",
  island: "--acrylic-islands-fill",
  structural: "--acrylic-islands-structural-fill",
} as const satisfies Record<keyof MaterialSurfaces, string>;

const SOURCE: Record<keyof MaterialSurfaces, string> = {
  window: "--material-window-fill",
  island: "--islands-fill",
  structural: "--islands-structural-fill",
};

/** Remove the compensated colours: surfaces paint their theme colours. */
export function clearAcrylicCompensation(root: HTMLElement): void {
  for (const name of Object.values(OUTPUT)) root.style.removeProperty(name);
}

/** Resolve the surfaces under `root` and set their compensated colours. */
export function applyAcrylicCompensation(root: HTMLElement): void {
  clearAcrylicCompensation(root);
  const probe = document.createElement("div");
  probe.style.display = "none";
  root.appendChild(probe);
  const resolve = (variable: string): string => {
    probe.style.backgroundColor = `var(${variable}, transparent)`;
    return getComputedStyle(probe).backgroundColor;
  };
  try {
    const surfaces: MaterialSurfaces = {
      window: resolve(SOURCE.window),
      island: resolve(SOURCE.island),
      structural: resolve(SOURCE.structural),
    };
    // The native material follows the same answer (`setWindowTheme`, theme.svelte.ts).
    const scheme = getComputedStyle(root).colorScheme === "light" ? "light" : "dark";
    const fills = compensateAcrylicSurfaces(surfaces, scheme);
    for (const [key, name] of Object.entries(OUTPUT) as [keyof MaterialSurfaces, string][]) {
      const value = fills[key];
      if (value) root.style.setProperty(name, value);
    }
  } finally {
    probe.remove();
  }
}
