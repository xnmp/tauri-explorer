import { describe, expect, it } from "vitest";
import { SETTINGS_ROWS, SETTINGS_SECTIONS, matchingSettingsSections, settingsGroups, type SettingsPlatform } from "$lib/domain/settings-rows";

const linux = { isMac: false, isWindows: false };
const mac = { isMac: true, isWindows: false };
const windows = { isMac: false, isWindows: true };

/** Every row a section shows, across its cards. */
const sectionRows = (platform: SettingsPlatform) => {
  const groups = settingsGroups(platform);
  return {
    appearance: Object.values(groups.appearance).flat(),
    navBar: Object.values(groups.navBar).flat(),
    behavior: Object.values(groups.behavior).flat(),
    terminal: Object.values(groups.terminal).flat(),
  };
};
/** Plain substring matching, so these cover sections rather than fuzzy search. */
const matching = (query: string, platform: SettingsPlatform = linux) =>
  matchingSettingsSections(settingsGroups(platform), ["AI", "LLM"], (...terms) => terms.join(" ").toLowerCase().includes(query.trim().toLowerCase()));

describe("SETTINGS_ROWS", () => {
  it("gives every row a non-empty label and description", () => {
    for (const [key, terms] of Object.entries(SETTINGS_ROWS)) {
      expect(terms.length, key).toBeGreaterThanOrEqual(2);
      for (const term of terms) expect(term.trim(), key).not.toBe("");
    }
  });
});

describe("settingsGroups", () => {
  it("shows macOS-only appearance rows only on macOS", () => {
    expect(sectionRows(mac).appearance).toContain(SETTINGS_ROWS.integratedTitleBar);
    expect(sectionRows(linux).appearance).not.toContain(SETTINGS_ROWS.integratedTitleBar);
    expect(sectionRows(windows).appearance).not.toContain(SETTINGS_ROWS.integratedTitleBar);
  });

  it("shows one Translucency row wherever the platform has a material (#1757)", () => {
    const row = SETTINGS_ROWS.translucency;
    for (const platform of [mac, windows]) {
      expect(sectionRows({ ...platform, translucencyAvailable: true }).appearance).toContain(row);
    }
    expect(sectionRows({ ...windows, translucencyAvailable: false }).appearance).not.toContain(row);
    expect(sectionRows(linux).appearance).not.toContain(row);
  });

  it("shows Translucency Opacity only while Translucency is on and available", () => {
    const row = SETTINGS_ROWS.translucencyOpacity;
    const on = { translucencyAvailable: true, translucencyOn: true };
    expect(sectionRows({ ...mac, ...on }).appearance).toContain(row);
    expect(sectionRows({ ...windows, ...on }).appearance).toContain(row);
    expect(sectionRows({ ...mac, translucencyAvailable: true, translucencyOn: false }).appearance).not.toContain(row);
    expect(sectionRows({ ...linux, translucencyAvailable: false, translucencyOn: true }).appearance).not.toContain(row);
  });

  it("finds the Translucency row by each platform's material name", () => {
    for (const word of ["vibrancy", "acrylic", "mica", "blur"]) {
      expect(SETTINGS_ROWS.translucency.join(" ").toLowerCase()).toContain(word);
    }
  });

  it("keeps platform-independent sections identical across platforms", () => {
    const [l, m, w] = [linux, mac, windows].map(sectionRows);
    for (const key of ["navBar", "behavior", "terminal"] as const) {
      expect(m[key]).toEqual(l[key]);
      expect(w[key]).toEqual(l[key]);
    }
  });

  it("lists every row on exactly one card, except the shortcuts link", () => {
    const on = { translucencyAvailable: true, translucencyOn: true };
    const listed = (platform: SettingsPlatform) =>
      Object.values(settingsGroups(platform)).flatMap((section) => Object.values(section).flat());
    for (const platform of [linux, mac, windows]) {
      const rows = listed({ ...platform, ...on });
      expect(new Set(rows).size).toBe(rows.length);
    }
    const anywhere = new Set([...listed({ ...mac, ...on }), ...listed({ ...windows, ...on })]);
    const missing = Object.entries(SETTINGS_ROWS).filter(([, terms]) => !anywhere.has(terms)).map(([key]) => key);
    expect(missing).toEqual(["keyboardShortcuts"]);
  });
});

describe("matchingSettingsSections", () => {
  it("lists every section, in sidebar order, on an empty or blank query", () => {
    const all = SETTINGS_SECTIONS.map((section) => section.id);
    expect(matching("")).toEqual(all);
    expect(matching("   ")).toEqual(all);
  });

  it("matches sections by row description text", () => {
    expect(matching("color theme for the app")).toEqual(["appearance"]);
  });

  it("matches the AI section by its own terms", () => {
    expect(matching("LLM")).toContain("ai");
    expect(matching("color theme for the app")).not.toContain("ai");
  });

  it("matches nothing for an unknown or very long query", () => {
    expect(matching("zqxj")).toEqual([]);
    expect(matching("z".repeat(10_000))).toEqual([]);
  });

  it("ignores rows the platform does not show", () => {
    expect(matching("integrated title bar", mac)).toContain("appearance");
    expect(matching("integrated title bar", linux)).not.toContain("appearance");
  });
});

describe("Show Window Controls row (#1756)", () => {
  const terms = SETTINGS_ROWS.windowControls;
  it("is listed on Linux and Windows", () => {
    expect(sectionRows(linux).appearance).toContain(terms);
    expect(sectionRows(windows).appearance).toContain(terms);
  });
  it("is absent on macOS, which always has native traffic lights", () => {
    expect(sectionRows(mac).appearance).not.toContain(terms);
  });
});
