/** Clicks on the video surface: fullscreen vs play/pause (#1058, #1926, #2010, #2194). */
import { describe, expect, it } from "vitest";
import { videoClickAction, videoDoubleClickAction } from "$lib/domain/video-preview";

const docked = { fullscreen: false, started: false, sequence: 1 };

describe("videoClickAction", () => {
  it("enters fullscreen when a docked video that has not started is clicked", () => {
    expect(videoClickAction("surface", docked)).toBe("fullscreen");
  });

  it("plays or pauses instead of exiting when the surface is clicked in fullscreen (#1926)", () => {
    expect(videoClickAction("surface", { ...docked, fullscreen: true })).toBe("toggle-play");
    expect(videoClickAction("surface", { ...docked, fullscreen: true, started: true })).toBe("toggle-play");
  });

  it("plays or pauses a docked video once playback has started, instead of entering fullscreen (#2194)", () => {
    expect(videoClickAction("surface", { ...docked, started: true })).toBe("toggle-play");
  });

  it("toggles playback on a double click's second click even though the first entered fullscreen (#2194)", () => {
    expect(videoClickAction("surface", { ...docked, sequence: 2 })).toBe("toggle-play");
    expect(videoClickAction("surface", { ...docked, sequence: 3 })).toBe("toggle-play");
  });

  it("treats a click without a sequence count (keyboard or synthetic, detail 0) as a first click", () => {
    expect(videoClickAction("surface", { ...docked, sequence: 0 })).toBe("fullscreen");
  });

  it("leaves the loading and error overlays and their buttons without an action", () => {
    for (const state of [docked, { ...docked, fullscreen: true }, { ...docked, started: true }]) {
      expect(videoClickAction("message", state)).toBeNull();
      expect(videoClickAction("button", state)).toBeNull();
    }
  });
});

describe("videoDoubleClickAction", () => {
  it("toggles fullscreen when the first click toggled playback: leaving fullscreen (#2010) or entering it from a playing docked video (#2194)", () => {
    expect(videoDoubleClickAction("surface", "toggle-play")).toBe("fullscreen");
  });

  it("does not undo the fullscreen its own first click entered from the docked pane (#2010)", () => {
    expect(videoDoubleClickAction("surface", "fullscreen")).toBeNull();
  });

  it("does nothing when the first click had no action", () => {
    expect(videoDoubleClickAction("surface", null)).toBeNull();
  });

  it("ignores double clicks on overlays and buttons", () => {
    expect(videoDoubleClickAction("button", "toggle-play")).toBeNull();
    expect(videoDoubleClickAction("message", "toggle-play")).toBeNull();
  });
});
