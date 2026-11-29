/** New tabs and panes keep the source pane's Miller columns (#1964). */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createWindowTabsManager } from "$lib/state/window-tabs.svelte";
import { settingsStore } from "$lib/state/settings.svelte";

const DIR = "/home/user/Documents";
let manager: ReturnType<typeof createWindowTabsManager>;

beforeEach(async () => {
  localStorage.clear();
  settingsStore.reset();
  manager = createWindowTabsManager();
  manager.init(DIR, true);
  await vi.waitFor(() => expect(manager.getActiveExplorer()?.awaitingFirstListing).toBe(false));
});

afterEach(async () => { await manager.dispose(); });

const active = () => manager.getActiveExplorer()!;

describe("Miller columns in new tabs and panes (#1964)", () => {
  it("a new tab keeps the columns the source pane turned on", () => {
    expect(settingsStore.millerLayers).toBe(0);
    active().setMillerLayers(2);
    manager.createTab();
    expect(active().millerLayers).toBe(2);
  });

  it("a new split pane keeps the columns the source pane turned on", () => {
    active().toggleMillerColumns();
    const layers = active().millerLayers;
    expect(layers).toBeGreaterThan(0);
    const source = active();
    manager.splitPane("right");
    expect(active()).not.toBe(source);
    expect(active().millerLayers).toBe(layers);
  });

  it("a new tab keeps columns the source pane turned off while Settings shows them", () => {
    settingsStore.setMillerLayers(3);
    active().setMillerLayers(0);
    manager.createTab();
    expect(active().millerLayers).toBe(0);
  });

  it("a pane that follows Settings passes that on, so the new tab tracks later Settings changes", () => {
    manager.createTab();
    expect(active().millerLayersChoice).toBeNull();
    settingsStore.setMillerLayers(1);
    expect(active().millerLayers).toBe(1);
  });
});
