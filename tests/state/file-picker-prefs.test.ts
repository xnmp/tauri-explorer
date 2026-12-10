/** Persistent panel preferences for the portal file picker (#2103). */
import { beforeEach, describe, expect, it } from "vitest";
import {
  DEFAULT_FILE_PICKER_PREFS,
  FILE_PICKER_PREFS_KEY,
  loadFilePickerPrefs,
  saveFilePickerPrefs,
} from "$lib/state/file-picker-prefs";

beforeEach(() => {
  localStorage.clear();
});

describe("file picker panel preferences (#2103)", () => {
  it("returns defaults when nothing is saved", () => {
    expect(loadFilePickerPrefs()).toEqual(DEFAULT_FILE_PICKER_PREFS);
  });

  it("persists and restores sidebar and Miller column states", () => {
    saveFilePickerPrefs({ showSidebar: false, showMiller: true });
    expect(loadFilePickerPrefs()).toEqual({ showSidebar: false, showMiller: true });
  });

  it("recovers safely from malformed or partial localStorage values", () => {
    localStorage.setItem(FILE_PICKER_PREFS_KEY, "not-json");
    expect(loadFilePickerPrefs()).toEqual(DEFAULT_FILE_PICKER_PREFS);

    localStorage.setItem(FILE_PICKER_PREFS_KEY, "null");
    expect(loadFilePickerPrefs()).toEqual(DEFAULT_FILE_PICKER_PREFS);

    localStorage.setItem(FILE_PICKER_PREFS_KEY, JSON.stringify({ showMiller: true, showSidebar: "yes" }));
    expect(loadFilePickerPrefs()).toEqual({ showSidebar: true, showMiller: true });
  });
});
