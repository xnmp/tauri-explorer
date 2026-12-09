/**
 * Changed default shortcuts reach new installs only (#2104): the keybindings
 * store, loaded over real persisted storage, pins the previous defaults for an
 * install that already ran the app and leaves a fresh one on the new defaults.
 */
import { describe, it, expect, beforeEach, afterEach, vi } from "vitest";
import { builtinDemoBootPlan } from "$lib/domain/demo-boot";

let storage: Map<string, string>;

async function loadStore(registered: Record<string, string>) {
  vi.resetModules();
  const { keybindingsStore } = await import("$lib/state/keybindings.svelte");
  for (const [id, shortcut] of Object.entries(registered)) keybindingsStore.registerDefault(id, shortcut);
  return keybindingsStore;
}

const NEW_DEFAULTS = {
  "view.toggleSidebar": "Ctrl+B",
  "general.openTerminal": "Ctrl+`",
  "view.toggleMillerColumns": "Ctrl+Shift+E",
  "general.openKeybindings": "Ctrl+K Ctrl+S",
  "general.openQuickOpen": "Ctrl+P",
};

beforeEach(() => {
  storage = new Map();
  vi.stubGlobal("localStorage", {
    getItem: (key: string) => storage.get(key) ?? null,
    setItem: (key: string, value: string) => void storage.set(key, value),
    removeItem: (key: string) => void storage.delete(key),
  });
});

afterEach(() => vi.unstubAllGlobals());

describe("default shortcut changes (#2104)", () => {
  it("gives a fresh install the new defaults", async () => {
    const store = await loadStore(NEW_DEFAULTS);
    expect(store.getShortcut("view.toggleSidebar")).toBe("Ctrl+B");
    expect(store.getShortcut("general.openTerminal")).toBe("Ctrl+`");
    expect(store.getShortcut("view.toggleMillerColumns")).toBe("Ctrl+Shift+E");
    expect(store.getShortcut("general.openKeybindings")).toBe("Ctrl+K Ctrl+S");
  });

  it("keeps an existing install on the keys it learned", async () => {
    storage.set("explorer-keybindings-sidebar-migration", "true");
    const store = await loadStore(NEW_DEFAULTS);
    expect(store.getShortcut("view.toggleSidebar")).toBe("Alt+M B");
    expect(store.getShortcut("general.openTerminal")).toBe("Alt+M T");
    expect(store.getShortcut("view.toggleMillerColumns")).toBe("Alt+M E");
    expect(store.getShortcut("general.openKeybindings")).toBeUndefined();
    // Unchanged defaults are untouched.
    expect(store.getShortcut("general.openQuickOpen")).toBe("Ctrl+P");
  });

  it("does not take a settings cache alone as an existing install", async () => {
    // Other stores can cache settings before this one loads on a fresh install.
    storage.set("explorer-settings", JSON.stringify({ enableTerminal: true }));
    const store = await loadStore(NEW_DEFAULTS);
    expect(store.getShortcut("view.toggleSidebar")).toBe("Ctrl+B");
  });

  it("survives a corrupt stored keybindings value", async () => {
    storage.set("explorer-keybindings", "null");
    const store = await loadStore(NEW_DEFAULTS);
    expect(store.getShortcut("view.toggleSidebar")).toBe("Alt+M B");
    expect(store.getShortcut("general.openQuickOpen")).toBe("Ctrl+P");
  });

  it("keeps an existing install's own customizations", async () => {
    storage.set("explorer-keybindings", JSON.stringify({ "view.toggleSidebar": "F9" }));
    const store = await loadStore(NEW_DEFAULTS);
    expect(store.getShortcut("view.toggleSidebar")).toBe("F9");
    expect(store.getShortcut("general.openTerminal")).toBe("Alt+M T");
  });

  it("pins once: Reset to Default adopts the new default and survives a restart", async () => {
    storage.set("explorer-keybindings-sidebar-migration", "true");
    let store = await loadStore(NEW_DEFAULTS);
    store.resetToDefault("view.toggleSidebar");
    expect(store.getShortcut("view.toggleSidebar")).toBe("Ctrl+B");
    store = await loadStore(NEW_DEFAULTS);
    expect(store.getShortcut("view.toggleSidebar")).toBe("Ctrl+B");
    expect(store.getShortcut("general.openTerminal")).toBe("Alt+M T");
  });

  it("a fresh install keeps the new defaults after a restart", async () => {
    await loadStore(NEW_DEFAULTS);
    const store = await loadStore(NEW_DEFAULTS);
    expect(store.getShortcut("view.toggleSidebar")).toBe("Ctrl+B");
  });

  it("shows the site demo the new defaults", async () => {
    for (const [key, value] of Object.entries(builtinDemoBootPlan().storage)) storage.set(key, value);
    const store = await loadStore(NEW_DEFAULTS);
    expect(store.getShortcut("view.toggleSidebar")).toBe("Ctrl+B");
  });
});
