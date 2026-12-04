/** A click on the video itself toggles fullscreen, as picture preview's click does (#1058). */
import { describe, expect, it } from "vitest";
import { videoClickAction, videoDoubleClickAction } from "$lib/domain/video-preview";

describe("videoClickAction", () => {
  it("toggles fullscreen when the click lands on the video surface", () => {
    expect(videoClickAction("surface")).toBe("fullscreen");
  });

  it("plays or pauses instead of exiting when the surface is clicked in fullscreen (#1926)", () => {
    expect(videoClickAction("surface", true)).toBe("toggle-play");
    expect(videoClickAction("surface", true)).not.toBe("fullscreen");
  });

  it("leaves the loading and error overlays and their buttons without an action", () => {
    expect(videoClickAction("message")).toBeNull();
    expect(videoClickAction("button")).toBeNull();
    expect(videoClickAction("message", true)).toBeNull();
    expect(videoClickAction("button", true)).toBeNull();
  });
});

describe("videoDoubleClickAction (#2010)", () => {
  it("leaves fullscreen when the double click began in fullscreen", () => {
    expect(videoDoubleClickAction("surface", true)).toBe("fullscreen");
  });

  it("does not undo the fullscreen its own first click entered from the docked pane", () => {
    expect(videoDoubleClickAction("surface", false)).toBeNull();
  });

  it("ignores double clicks on overlays and buttons", () => {
    expect(videoDoubleClickAction("button", true)).toBeNull();
    expect(videoDoubleClickAction("message", true)).toBeNull();
  });
});
