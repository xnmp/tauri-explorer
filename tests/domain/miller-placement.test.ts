import { describe, expect, it } from "vitest";
import { millerHoistedToIsland } from "$lib/domain/miller-placement";

describe("millerHoistedToIsland (#434, #1699, #2634)", () => {
  const base = { islands: true, multiPane: false };

  it("hoists a single pane's columns in island mode", () => {
    expect(millerHoistedToIsland(base)).toBe(true);
  });

  it("never hoists in a split tab, so pane focus cannot move the columns", () => {
    expect(millerHoistedToIsland({ ...base, multiPane: true })).toBe(false);
  });

  it("keeps columns inline outside the island arrangement", () => {
    expect(millerHoistedToIsland({ ...base, islands: false })).toBe(false);
    expect(millerHoistedToIsland({ islands: false, multiPane: true })).toBe(false);
  });
});
