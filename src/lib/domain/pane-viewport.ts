import type { LeafRect, PaneNode } from "./pane-layout";

export interface PaneSize { width: number; height: number }
const MIN_PANE_SIZE: Readonly<PaneSize> = { width: 240, height: 200 };
/** `firstMin`/`secondMin` are the children's effective minima along the split
 * axis in CSS pixels: their soft minima, scaled down to fit when the split is
 * too small for both (#2005). `min`/`max` bound the ratio a divider can set. */
export interface SplitGeometry { rect: LeafRect; ratio: number; min: number; max: number; firstMin: number; secondMin: number }
export interface PaneGeometry extends PaneSize {
  /** Leaf rectangles in workspace CSS pixels, also used by directional focus. */
  panes: ReadonlyMap<string, LeafRect>;
  splits: ReadonlyMap<string, SplitGeometry>;
  divider: number;
}

/** The gap between split children, in CSS pixels: wider in island mode, where
 * panes float apart. PaneContainer sets `--pane-divider-size` from this and
 * the minima use it in the same render, so the two never disagree (#1061). */
export function paneDividerSize(islandMode: boolean): number {
  return islandMode ? 8 : 6;
}

const nonnegative = (value: number) => Number.isFinite(value) ? Math.max(0, value) : 0;
const clamp = (value: number, min: number, max: number) => Math.max(min, Math.min(max, value));

/** Every node's subtree minimum, keyed by node id, bottom-up in one linear pass.
 * Minima are soft (#2005): they bound split ratios and dividers while the
 * workspace has room, and shrink proportionally when it does not, so panes
 * always fit the window and the workspace never scrolls. */
export function paneMinima(root: PaneNode, divider = 6, inlineWidths: ReadonlyMap<string, number> = new Map()): ReadonlyMap<string, PaneSize> {
  const gap = nonnegative(divider);
  const minima = new Map<string, PaneSize>();
  function measure(node: PaneNode): PaneSize {
    if (node.type === "leaf") {
      // A lone pane always fills the viewport height, so its address bar never
      // scrolls out of view in a short window; the minimum only guards splits.
      const height = root.type === "leaf" ? 0 : MIN_PANE_SIZE.height;
      const minimum = { width: MIN_PANE_SIZE.width + nonnegative(inlineWidths.get(node.id) ?? 0), height };
      minima.set(node.id, minimum);
      return minimum;
    }
    const a = measure(node.first), b = measure(node.second);
    const size = node.direction === "row"
      ? { width: a.width + gap + b.width, height: Math.max(a.height, b.height) }
      : { width: Math.max(a.width, b.width), height: a.height + gap + b.height };
    minima.set(node.id, size);
    return size;
  }
  measure(root);
  return minima;
}

/** The saved preference a split renders before descendant minima constrain it. */
export function preferredSplitRatio(ratio: number): number {
  return Number.isFinite(ratio) ? clamp(ratio, 0, 1) : 0.5;
}

/** Fit preferences to descendant constraints without changing the saved tree.
 * Two linear passes; minima add along splits rather than expanding inversely
 * with ratios, so a deeply unbalanced tree cannot require exponential space.
 * The canvas is the viewport: panes shrink to fit like terminal splits, never
 * overflow it (#2005). Each split clamps its preference so both children keep
 * their minima; when the split is too small for both, it scales both minima by
 * the same factor first. That factor is 1 at the threshold, so a shrinking
 * window moves every pane continuously. With the effective minima as CSS
 * `min-width`, this is exactly what flex resolution gives for grow factors
 * ratio : 1 - ratio. */
export function paneGeometry(root: PaneNode, viewport: PaneSize, divider = 6, inlineWidths: ReadonlyMap<string, number> = new Map()): PaneGeometry {
  const gap = nonnegative(divider);
  const minima = paneMinima(root, gap, inlineWidths);
  return paneGeometryFromMinima(root, viewport, gap, minima);
}

/** Each node's total divider extent on each axis: along a split its children's
 * plus its own, across it the larger child's. Never more than its minimum. */
function dividerExtents(root: PaneNode, gap: number): ReadonlyMap<string, PaneSize> {
  const result = new Map<string, PaneSize>();
  function measure(node: PaneNode): PaneSize {
    if (node.type === "leaf") return { width: 0, height: 0 };
    const a = measure(node.first), b = measure(node.second);
    const size = node.direction === "row"
      ? { width: a.width + gap + b.width, height: Math.max(a.height, b.height) }
      : { width: Math.max(a.width, b.width), height: a.height + gap + b.height };
    result.set(node.id, size);
    return size;
  }
  measure(root);
  return result;
}

/** Presentation can reuse the already-derived minima. The absolutely placed
 * panes never size their canvas, so synchronous ResizeObserver measurements
 * cannot feed back into its CSS size (#1703). */
export function paneGeometryFromMinima(root: PaneNode, viewport: PaneSize, divider: number, minima: ReadonlyMap<string, PaneSize>): PaneGeometry {
  const gap = nonnegative(divider);
  const width = nonnegative(viewport.width);
  const height = nonnegative(viewport.height);
  const panes = new Map<string, LeafRect>();
  const splits = new Map<string, SplitGeometry>();
  const gaps = dividerExtents(root, gap);
  /** A child's soft minimum along `axis`, and the part of it that is dividers. */
  function span(node: PaneNode, axis: keyof PaneSize): { soft: number; dividers: number } {
    const soft = (minima.get(node.id) ?? MIN_PANE_SIZE)[axis];
    return { soft, dividers: Math.min(soft, gaps.get(node.id)?.[axis] ?? 0) };
  }
  /** Both children's minima, shrunk to fit `extent` if they need more. Only
   * the panes shrink: dividers keep their size, so nested panes shrink exactly
   * like their siblings. */
  function fit(a: { soft: number; dividers: number }, b: { soft: number; dividers: number }, extent: number): [number, number] {
    if (a.soft + b.soft <= extent) return [a.soft, b.soft];
    const dividers = a.dividers + b.dividers;
    const panes = a.soft + b.soft - dividers;
    if (extent < dividers || panes <= 0) {
      // Not even the dividers fit (a tiny window, hundreds of panes).
      const first = dividers > 0 ? extent * a.dividers / dividers : extent / 2;
      return [first, extent - first];
    }
    const scale = (extent - dividers) / panes;
    return [a.dividers + (a.soft - a.dividers) * scale, b.dividers + (b.soft - b.dividers) * scale];
  }
  function place(node: PaneNode, rect: LeafRect): void {
    if (node.type === "leaf") { panes.set(node.id, rect); return; }
    const axis: keyof PaneSize = node.direction === "row" ? "width" : "height";
    const horizontal = axis === "width";
    const extent = Math.max(0, (horizontal ? rect.w : rect.h) - gap);
    const [firstMin, secondMin] = fit(span(node.first, axis), span(node.second, axis), extent);
    const min = extent > 0 ? firstMin / extent : 0;
    const max = extent > 0 ? 1 - secondMin / extent : 1;
    const ratio = clamp(preferredSplitRatio(node.ratio), min, max);
    splits.set(node.id, { rect, ratio, min: clamp(0.1, min, max), max: clamp(0.9, min, max), firstMin, secondMin });
    const first = extent * ratio;
    if (horizontal) {
      place(node.first, { ...rect, w: first });
      place(node.second, { ...rect, x: rect.x + first + gap, w: extent - first });
    } else {
      place(node.first, { ...rect, h: first });
      place(node.second, { ...rect, y: rect.y + first + gap, h: extent - first });
    }
  }
  place(root, { x: 0, y: 0, w: width, h: height });
  return { width, height, panes, splits, divider: gap };
}

/** Keyboard movement begins at the rendered value, even when a saved ratio
 * cannot currently fit. Modifiers/DOM event ownership belong to the adapter. */
export function splitRatioFromKey(direction: "row" | "column", key: string, geometry: SplitGeometry): number | undefined {
  const backward = direction === "row" ? "ArrowLeft" : "ArrowUp";
  const forward = direction === "row" ? "ArrowRight" : "ArrowDown";
  const value = key === "Home" ? geometry.min : key === "End" ? geometry.max
    : key === backward ? geometry.ratio - 0.05 : key === forward ? geometry.ratio + 0.05 : undefined;
  return value === undefined ? undefined : clamp(value, geometry.min, geometry.max);
}
