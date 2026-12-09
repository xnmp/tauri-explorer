/** Ephemeral picker session & persistent entry filter (#2087). */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createWindowTabsManager } from "$lib/state/window-tabs.svelte";
import { settingsStore } from "$lib/state/settings.svelte";
import { matchesPickerExtensions } from "$lib/domain/file-picker";

let manager: ReturnType<typeof createWindowTabsManager>;

beforeEach(() => {
  localStorage.clear();
  settingsStore.reset();
  manager = createWindowTabsManager();
});

afterEach(async () => {
  await manager.dispose();
});

describe("Ephemeral picker session (#2087)", () => {
  it("never reads or overwrites persisted explorer-tabs", async () => {
    const saved = JSON.stringify({
      version: 3,
      tabs: [{ id: "keep-me", kind: "explorer", layout: { type: "leaf", id: "p1" }, panes: { p1: { path: "/home/user/Pictures" } }, activePaneId: "p1" }],
      activeTabId: "keep-me",
    });
    localStorage.setItem("explorer-tabs", saved);

    const session = manager.initEphemeral("/home/user", {
      isFileListingSurface: () => false,
      configure: (exp) => {
        exp.setMillerLayers(1);
        exp.setFileView(null);
      },
    });
    const explorer = manager.getExplorer(session.paneId)!;
    await vi.waitFor(() => expect(explorer.awaitingFirstListing).toBe(false));

    expect(explorer.currentPath).toBe("/home/user");
    expect(explorer.millerLayers).toBe(1);
    expect(settingsStore.millerLayers).toBe(0);

    await explorer.navigateTo("/home/user/Documents");
    manager.save();
    expect(localStorage.getItem("explorer-tabs")).toBe(saved);

    session.clear();
    expect(manager.tabs).toHaveLength(0);
    expect(localStorage.getItem("explorer-tabs")).toBe(saved);
  });

  it("setEntryFilter persists across navigation and composes with Ctrl+F filter", async () => {
    const session = manager.initEphemeral("/home/user", {
      isFileListingSurface: () => false,
      configure: (exp) => {
        exp.setEntryFilter((entry) => matchesPickerExtensions(entry, ["md"]));
      },
    });
    const explorer = manager.getExplorer(session.paneId)!;
    await vi.waitFor(() => expect(explorer.awaitingFirstListing).toBe(false));

    const names = () => explorer.displayEntries.map((entry) => entry.name);
    expect(names()).toContain("notes.md");
    expect(names()).toContain("Documents");
    expect(names()).not.toContain("readme.txt");

    // Ctrl+F layers on top of entryFilter.
    explorer.setFilter("notes");
    expect(names()).toEqual(["notes.md"]);
    explorer.closeFilter();
    expect(names()).not.toContain("readme.txt");

    // Navigating keeps entryFilter active while clearing Ctrl+F.
    await explorer.navigateTo("/home/user/Documents");
    expect(names()).toContain("notes.md");
    expect(names().every((n) => !n.endsWith(".txt"))).toBe(true);
  });
});
