import { describe, expect, it } from "vitest";
import { leaf, paneInDirection, type PaneNode } from "$lib/domain/pane-layout";
import { paneGeometry, paneMinima, preferredSplitRatio, splitRatioFromKey, type PaneGeometry, type PaneSize } from "$lib/domain/pane-viewport";
import { panePresentation } from "$lib/domain/pane-presentation";

const paneMinimum = (root: PaneNode, divider?: number, inline?: ReadonlyMap<string, number>): PaneSize =>
  paneMinima(root, divider, inline).get(root.id)!;

function split(first: PaneNode, second: PaneNode, ratio = 0.5, direction: "row" | "column" = "row"): PaneNode {
  return { type: "split", id: `${first.id}-${second.id}`, first, second, ratio, direction };
}

/** Every pane lies inside the canvas, and siblings never overlap. */
function expectFitted(geometry: PaneGeometry, viewport: PaneSize): void {
  expect({ width: geometry.width, height: geometry.height }).toEqual(viewport);
  const rects = [...geometry.panes.values()];
  for (const rect of rects) {
    for (const value of [rect.x, rect.y, rect.w, rect.h]) expect(Number.isFinite(value)).toBe(true);
    expect(rect.w).toBeGreaterThanOrEqual(0);
    expect(rect.h).toBeGreaterThanOrEqual(0);
    expect(rect.x + rect.w).toBeLessThanOrEqual(viewport.width + 1e-9);
    expect(rect.y + rect.h).toBeLessThanOrEqual(viewport.height + 1e-9);
  }
  for (const [i, a] of rects.entries()) for (const b of rects.slice(i + 1)) {
    const overlapX = Math.min(a.x + a.w, b.x + b.w) - Math.max(a.x, b.x);
    const overlapY = Math.min(a.y + a.h, b.y + b.h) - Math.max(a.y, b.y);
    expect(overlapX <= 1e-9 || overlapY <= 1e-9).toBe(true);
  }
}

describe("pane workspace geometry", () => {
  it("shrinks dense panes to fit a viewport below their minima, never overflowing it (#2005)", () => {
    const root = split(leaf("a"), split(leaf("b"), leaf("c")), 0.9);
    const geometry = paneGeometry(root, { width: 300, height: 100 }, 8);
    expectFitted(geometry, { width: 300, height: 100 });
    // Equal minima shrink by the same factor: equal widths, gaps kept.
    for (const [index, rect] of [...geometry.panes.values()].entries()) {
      expect(rect.x).toBeCloseTo(index * (284 / 3 + 8));
      expect(rect.w).toBeCloseTo(284 / 3);
      expect(rect.h).toBe(100);
    }
  });

  it("keeps a pane with inline panels proportionally wider when it shrinks", () => {
    const geometry = paneGeometry(split(leaf("a"), leaf("b")), { width: 488, height: 300 }, 8, new Map([["a", 240]]));
    expect(geometry.panes.get("a")!.w).toBeCloseTo(2 * geometry.panes.get("b")!.w);
  });

  it("moves every pane continuously as the window crosses the minimum", () => {
    const root = split(split(leaf("a"), leaf("b"), 0.2), split(leaf("c"), leaf("d"), 0.7, "column"), 0.3);
    const threshold = paneMinimum(root, 8).width;
    let previous = paneGeometry(root, { width: threshold + 40, height: 600 }, 8);
    for (let width = threshold + 39; width >= threshold - 40; width--) {
      const next = paneGeometry(root, { width, height: 600 }, 8);
      for (const [id, rect] of next.panes) {
        const before = previous.panes.get(id)!;
        expect(Math.abs(rect.x - before.x) + Math.abs(rect.w - before.w)).toBeLessThanOrEqual(1 + 1e-9);
      }
      previous = next;
    }
  });

  it("constrains only presentation, recovering saved preferences when space returns", () => {
    const root = split(leaf("a"), leaf("b"), 0.1);
    const saved = structuredClone(root);
    const constrained = paneGeometry(root, { width: 1000, height: 400 });
    expect(constrained.panes.get("a")!.w).toBe(240);
    const squeezed = paneGeometry(root, { width: 306, height: 400 });
    expect(squeezed.panes.get("a")!.w).toBeCloseTo(150);
    const wide = paneGeometry(root, { width: 3000, height: 400 });
    expect(wide.panes.get("a")!.w).toBeCloseTo(299.4);
    expect(root).toEqual(saved);
    expect(constrained.splits.get(root.id)!.min).toBeCloseTo(240 / 994);
    expect(constrained.splits.get(root.id)!.max).toBeCloseTo(1 - 240 / 994);
  });

  it("pins a split too short for both minima at their proportion", () => {
    const root = split(leaf("a"), leaf("b"), 0.9);
    const split_ = paneGeometry(root, { width: 406, height: 400 }, 6).splits.get(root.id)!;
    expect(split_).toMatchObject({ ratio: 0.5, min: 0.5, max: 0.5, firstMin: 200, secondMin: 200 });
    expect(splitRatioFromKey("row", "ArrowRight", split_)).toBe(0.5);
    expect(splitRatioFromKey("row", "Home", split_)).toBe(0.5);
  });

  it("shares exact rectangles with directional focus including stacked subtree constraints", () => {
    const root = split(split(leaf("a"), leaf("b"), 0.1, "column"), split(leaf("c"), leaf("d"), 0.9, "column"));
    const geometry = paneGeometry(root, { width: 800, height: 300 });
    expectFitted(geometry, { width: 800, height: 300 });
    expect(paneInDirection(geometry.panes, "b", "right")).toBe("d");
    expect(paneInDirection(geometry.panes, "c", "left")).toBe("a");
    expect(paneInDirection(geometry.panes, "a", "up")).toBeNull();
    for (const rect of geometry.panes.values()) expect(rect.h).toBeCloseTo(147);
  });

  it("fits a deeply unbalanced layout with extreme saved ratios, even with no room at all", () => {
    let root: PaneNode = leaf("0");
    for (let i = 1; i < 256; i++) root = split(root, leaf(String(i)), 0.1);
    for (const viewport of [{ width: 0, height: 0 }, { width: 800, height: 600 }]) {
      const geometry = paneGeometry(root, viewport);
      expect(geometry.panes.size).toBe(256);
      for (const rect of geometry.panes.values()) {
        expect(Number.isFinite(rect.x) && Number.isFinite(rect.w)).toBe(true);
        expect(rect.w).toBeGreaterThanOrEqual(0);
      }
    }
  });

  it("normalizes unavailable viewport measurements without invalid rectangles", () => {
    for (const value of [0, -1, NaN, Infinity]) {
      const geometry = paneGeometry(leaf("only"), { width: value, height: value });
      expect(geometry.panes.get("only")).toEqual({ x: 0, y: 0, w: 0, h: 0 });
    }
  });

  it("fills a short viewport with a lone pane", () => {
    const geometry = paneGeometry(leaf("only"), { width: 200, height: 120 });
    expect(geometry.panes.get("only")).toEqual({ x: 0, y: 0, w: 200, h: 120 });
  });

  it("shrinks stacked split panes to a short viewport", () => {
    const root = split(leaf("a"), leaf("b"), 0.5, "column");
    const geometry = paneGeometry(root, { width: 800, height: 120 });
    expectFitted(geometry, { width: 800, height: 120 });
    expect(geometry.panes.get("b")!.h).toBeCloseTo(57);
  });
});

// Presentation positions each divider with CSS flex over the split's children
// (grow ratio : 1 - ratio, min-width the effective minimum). It must agree
// with the pane rectangles the domain places.
describe("split presentation", () => {
  const root = split(leaf("a"), split(leaf("b"), leaf("c"), 0.3, "column"), 0.95);
  for (const width of [200, 500, 600, 1200, 3000]) {
    it(`gives split children minima that fit their split, so flex places the divider where the panes are: ${width}px`, () => {
      const geometry = paneGeometry(root, { width, height: 500 }, 8);
      const { splits } = panePresentation(root, { width, height: 500 }, 8);
      for (const item of splits) {
        const placed = geometry.splits.get(item.node.id)!;
        const horizontal = item.node.direction === "row";
        const extent = (horizontal ? placed.rect.w : placed.rect.h) - 8;
        expect(item.firstMinimum + item.secondMinimum).toBeLessThanOrEqual(extent + 1e-9);
        const ratio = preferredSplitRatio(item.node.ratio);
        // Flex: each child takes its grow share, unless that is below its minimum.
        const css = Math.min(extent - item.secondMinimum, Math.max(item.firstMinimum, extent * ratio));
        expect(css).toBeCloseTo(extent * placed.ratio);
      }
    });
  }
});

// Soft minima: what each subtree keeps while the workspace has room.
describe("pane workspace minimum", () => {
  // Divider 8; inline panels widen "a" by 120 and "only" by 200.
  const inline = new Map([["a", 120], ["only", 200]]);
  const cases: { name: string; root: PaneNode; minimum: PaneSize }[] = [
    { name: "lone pane", root: leaf("only"), minimum: { width: 440, height: 0 } },
    // a (360) | 8 | b over c (240 wide, 200 + 8 + 200 tall)
    { name: "nested row and column splits", root: split(leaf("a"), split(leaf("b"), leaf("c"), 0.3, "column"), 0.9),
      minimum: { width: 608, height: 408 } },
    // a (360) | 8 | b (240) above c | 8 | d; the wider row sets the width
    { name: "column of rows", root: split(split(leaf("a"), leaf("b")), split(leaf("c"), leaf("d")), 0.5, "column"),
      minimum: { width: 608, height: 408 } },
  ];
  for (const { name, root, minimum } of cases) {
    it(`is the subtree minimum, and the canvas is always the viewport: ${name}`, () => {
      expect(paneMinimum(root, 8, inline)).toEqual(minimum);
      for (const viewport of [{ width: 300, height: 100 }, { width: 4000, height: 3000 }]) {
        expectFitted(paneGeometry(root, viewport, 8, inline), viewport);
      }
    });
  }

  it("lets a lone pane shrink to any height but keeps its width usable with inline panels", () => {
    expect(paneMinimum(leaf("only"))).toEqual({ width: 240, height: 0 });
    expect(paneMinimum(leaf("only"), 6, new Map([["only", 480]]))).toEqual({ width: 720, height: 0 });
  });

  it("adds every nested divider along a split and the larger branch across it", () => {
    const root = split(leaf("a"), split(leaf("b"), leaf("c"), 0.5, "column"));
    expect(paneMinimum(root, 8)).toEqual({ width: 240 + 8 + 240, height: 200 + 8 + 200 });
  });

  it("ignores saved ratios, so constrained presentation never feeds back into it", () => {
    expect(paneMinimum(split(leaf("a"), leaf("b"), 0.01))).toEqual(paneMinimum(split(leaf("a"), leaf("b"), 0.99)));
    expect(paneMinimum(split(leaf("a"), leaf("b"), NaN))).toEqual({ width: 486, height: 200 });
  });

  it("treats malformed dividers and inline widths as zero", () => {
    const root = split(leaf("a"), leaf("b"));
    for (const divider of [-4, NaN, Infinity]) expect(paneMinimum(root, divider)).toEqual({ width: 480, height: 200 });
    for (const width of [-50, NaN, Infinity]) expect(paneMinimum(root, 6, new Map([["a", width]])).width).toBe(486);
  });

  it("gives every split child the minimum that its rendered extent must keep", () => {
    const root = split(leaf("a"), split(leaf("b"), leaf("c"), 0.3, "column"), 0.9);
    const minima = paneMinima(root, 6, new Map([["c", 300]]));
    expect(minima.get("a")).toEqual({ width: 240, height: 200 });
    expect(minima.get("b-c")).toEqual({ width: 540, height: 406 });
    // CSS resolves the saved ratio against these minima. That equals the
    // measured clamp: whenever a minimum binds, the child is exactly at it.
    for (const width of [786, 900, 1600]) {
      const geometry = paneGeometry(root, { width, height: 600 }, 6, new Map([["c", 300]]));
      const second = geometry.panes.get("b")!;
      expect(second.w).toBeGreaterThanOrEqual(540 - 1e-9);
      const extent = geometry.width - 6;
      const css = Math.max(240, Math.min(extent - 540, extent * preferredSplitRatio(root.type === "split" ? root.ratio : 0)));
      expect(geometry.panes.get("a")!.w).toBeCloseTo(css);
    }
  });

  it("renders saved preferences within 0..1 and falls back to an even split", () => {
    expect(preferredSplitRatio(0.3)).toBe(0.3);
    expect(preferredSplitRatio(-1)).toBe(0);
    expect(preferredSplitRatio(7)).toBe(1);
    for (const value of [NaN, Infinity, -Infinity]) expect(preferredSplitRatio(value)).toBe(0.5);
  });

  it("stays linear for a deeply unbalanced layout", () => {
    let root: PaneNode = leaf("0");
    for (let i = 1; i < 4096; i++) root = split(root, leaf(String(i)), 0.1);
    expect(paneMinimum(root)).toEqual({ width: 4096 * 240 + 4095 * 6, height: 200 });
  });
});

it("keyboard resizing starts at the constrained divider and honors its orientation and bounds", () => {
  const root = split(leaf("a"), leaf("b"), 0.1);
  const geometry = paneGeometry(root, { width: 1000, height: 400 }).splits.get(root.id)!;
  expect(splitRatioFromKey("row", "ArrowRight", geometry)).toBeCloseTo(240 / 994 + 0.05);
  expect(splitRatioFromKey("row", "ArrowLeft", geometry)).toBe(geometry.min);
  expect(splitRatioFromKey("row", "Home", geometry)).toBe(geometry.min);
  expect(splitRatioFromKey("row", "End", geometry)).toBe(geometry.max);
  expect(splitRatioFromKey("row", "ArrowUp", geometry)).toBeUndefined();
  expect(splitRatioFromKey("column", "ArrowRight", geometry)).toBeUndefined();
  expect(splitRatioFromKey("column", "ArrowDown", geometry)).toBeCloseTo(geometry.ratio + 0.05);
});
