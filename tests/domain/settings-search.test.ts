import { describe, expect, it } from "vitest";
import { SETTINGS_ROWS } from "$lib/domain/settings-rows";
import { matchesSettingsQuery } from "$lib/domain/settings-search";

const found = (query: string) =>
  Object.entries(SETTINGS_ROWS).filter(([, terms]) => matchesSettingsQuery(query, ...terms)).map(([key]) => key);

describe("matchesSettingsQuery", () => {
  it("lists only rows that contain every search word (#2273)", () => {
    expect(found("git status")).toEqual(["gitStatus"]);
    expect(found("sidebar")).toEqual(["showSidebar", "recentItems", "recycleBin"]);
    expect(found("trash")).toEqual(["confirmDelete"]);
  });

  it("does not match letters inside an unrelated word", () => {
    expect(matchesSettingsQuery("ai", "Folder contains tiles")).toBe(false);
    expect(matchesSettingsQuery("ai", "AI", "LLM")).toBe(true);
  });

  it("matches while a word is still being typed, in any order and case", () => {
    expect(found("STAT gi")).toEqual(["gitStatus"]);
    expect(matchesSettingsQuery("key", "monkey", "API key")).toBe(true);
  });

  it("matches words after punctuation and tokens that contain it", () => {
    expect(found("ctrl+h")).toEqual(["showHidden"]);
    expect(found("(ctrl+h)")).toEqual(["showHidden"]);
    expect(found("fast-forward")).toEqual(["f5SyncsLocalBranches"]);
    expect(matchesSettingsQuery("über", "Das Über-Plugin")).toBe(true);
  });

  it.each([["themes", "theme"], ["dark mode", "theme"], ["fonts", "previewFontSize"], ["icons", "iconTheme"]])(
    "finds a row by the everyday words for it: %s", (query, row) => expect(found(query)).toContain(row));

  it("matches everything on a blank query and nothing on an unknown or huge one", () => {
    expect(found("  ")).toHaveLength(Object.keys(SETTINGS_ROWS).length);
    expect(found("zqxj")).toEqual([]);
    expect(found("a".repeat(100_000))).toEqual([]);
    expect(matchesSettingsQuery("a")).toBe(false);
  });
});
