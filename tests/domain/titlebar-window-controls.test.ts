/**
 * #504: the tab strip must stay visible with a single tab while the native
 * window controls are enabled.
 *
 * The window controls already hold the title bar row open, so hiding the lone
 * tab saves no vertical space — it just leaves the folder the user is looking
 * at unlabelled. This clause was fixed once inline in WindowTabBar.svelte
 * (5ca49d76) and lost when #140 extracted the rules into domain/titlebar.ts;
 * these cases pin each clause independently so the next extraction cannot drop
 * one silently.
 */
import { describe, it, expect } from "vitest";
import { showTabStrip, showWindowTabBar } from "$lib/domain/titlebar";

describe("showTabStrip", () => {
  it("shows a single tab when window controls are enabled", () => {
    expect(showTabStrip(1, true)).toBe(true);
  });

  it("hides a single tab when window controls are disabled", () => {
    // The chrome-less layout (tiling WMs) is unchanged: no row, no strip.
    expect(showTabStrip(1, false)).toBe(false);
  });

  it("keeps multiple tabs visible regardless of the window-controls setting", () => {
    expect(showTabStrip(2, true)).toBe(true);
    expect(showTabStrip(2, false)).toBe(true);
  });

  it("agrees with the strip's intrinsic rule whenever controls are off", () => {
    for (const tabCount of [0, 1, 2, 5]) {
      expect(showTabStrip(tabCount, false)).toBe(showWindowTabBar(tabCount));
      expect(showTabStrip(tabCount, true)).toBe(true);
    }
  });
});
