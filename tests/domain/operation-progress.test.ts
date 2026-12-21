import { describe, expect, it } from "vitest";
import { estimateRemainingMs, itemCountLabel, remainingLabel } from "$lib/domain/operation-progress";

describe("operation progress presentation (#2256)", () => {
  it("projects remaining time from the average rate so far", () => {
    // 25% in 10 s → 30 s to go.
    expect(estimateRemainingMs(0, 25, 10_000)).toBe(30_000);
    expect(remainingLabel(0, 25, 10_000)).toBe("about 30s left");
    expect(remainingLabel(0, 10, 10_000)).toBe("about 1m 30s left");
  });

  it("shows no estimate without progress, history or anything left", () => {
    expect(estimateRemainingMs(0, 0, 10_000)).toBeNull();
    expect(estimateRemainingMs(0, 50, 500)).toBeNull();
    expect(estimateRemainingMs(0, 100, 10_000)).toBeNull();
    expect(remainingLabel(0, Number.NaN, 10_000)).toBeNull();
  });

  it("never claims zero seconds left while still running", () => {
    expect(remainingLabel(0, 99.99, 10_000)).toBe("about 1s left");
  });

  it("counts finished items only for multi-item operations", () => {
    expect(itemCountLabel(3, 10)).toBe("3 of 10 items");
    expect(itemCountLabel(0, 1)).toBeNull();
    expect(itemCountLabel(undefined, 5)).toBeNull();
    expect(itemCountLabel(12, 10)).toBe("10 of 10 items");
  });
});
