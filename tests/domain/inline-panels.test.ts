import { describe, expect, it } from "vitest";
import { inlinePanelFloors, MILLER_WIDTH, SCM_PANEL_WIDTH } from "$lib/domain/inline-panels";

describe("inline panel floors (#2005)", () => {
  it("reserves nothing when no panel is shown", () => {
    expect(inlinePanelFloors({ miller: false, scm: false })).toEqual({ minimum: 0, millerShare: 0, scmShare: 0 });
  });
  it("gives a lone panel the whole share and its own minimum", () => {
    expect(inlinePanelFloors({ miller: false, scm: true })).toEqual({ minimum: SCM_PANEL_WIDTH.min, millerShare: 0, scmShare: 1 });
    expect(inlinePanelFloors({ miller: true, scm: false })).toEqual({ minimum: MILLER_WIDTH.min, millerShare: 1, scmShare: 0 });
  });
  it("splits a too-narrow pane between both panels in proportion to their minimums", () => {
    const floors = inlinePanelFloors({ miller: true, scm: true });
    expect(floors.minimum).toBe(MILLER_WIDTH.min + SCM_PANEL_WIDTH.min);
    expect(floors.millerShare + floors.scmShare).toBeCloseTo(1);
    expect(floors.scmShare / floors.millerShare).toBeCloseTo(SCM_PANEL_WIDTH.min / MILLER_WIDTH.min);
  });
  it("keeps every preference inside its own bounds", () => {
    for (const width of [MILLER_WIDTH, SCM_PANEL_WIDTH]) {
      expect(width.min).toBeLessThanOrEqual(width.default);
      expect(width.default).toBeLessThanOrEqual(width.max);
    }
  });
});
