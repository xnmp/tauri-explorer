/**
 * Keybinding overrides live in keybindings.json, which the native shell reads
 * and writes too (#2176), and changed defaults reach new installs only
 * (#2104).
 *
 * The fake below is the platform merge contract (`mergeConfigText`): a merge
 * applies only the sent keys to the file as it is now, an empty merge is a
 * read, and a file that is not a JSON object is refused. `loadStore` is a
 * launch: a fresh module over the same disk and localStorage.
 */
import { describe, it, expect, beforeEach, afterEach, vi } from "vitest";
import { mergeConfigText, type ConfigChanges } from "$lib/domain/config-changes";
import { builtinDemoBootPlan } from "$lib/domain/demo-boot";
import { CURRENT_KEYBINDINGS_VERSION } from "$lib/domain/keybinding-migration";

const FILE = "keybindings.json";

/** File text per config filename; an absent entry is a missing file. */
const disk = new Map<string, string>();
let storage: Map<string, string>;
/** Refuse every merge that changes something (a full disk, a permission). */
let failWrites = false;

function onDisk(): Record<string, unknown> {
  return JSON.parse(disk.get(FILE)!) as Record<string, unknown>;
}

function put(value: unknown): void {
  disk.set(FILE, typeof value === "string" ? value : JSON.stringify(value, null, 2));
}

vi.mock("$lib/api/config", async (importOriginal) => ({
  ...(await importOriginal<Record<string, unknown>>()),
  mergeConfigFile: (file: string, changes: ConfigChanges) => {
    const writes = changes.remove.length > 0 || Object.keys(changes.set).length > 0 || Object.keys(changes.fill ?? {}).length > 0;
    if (failWrites && writes) return Promise.resolve({ ok: false, error: "disk full" });
    const result = mergeConfigText(disk.get(file) ?? null, changes);
    if (!result.ok) return Promise.resolve(result);
    if (result.text !== "") disk.set(file, result.text);
    return Promise.resolve({ ok: true, data: result.text });
  },
}));

const NEW_DEFAULTS = {
  "view.toggleSidebar": "Ctrl+B",
  "general.openTerminal": "Ctrl+`",
  "view.toggleMillerColumns": "Ctrl+Shift+E",
  "general.openKeybindings": "Ctrl+K Ctrl+S",
  "general.openQuickOpen": "Ctrl+P",
  "navigation.goUp": "Alt+Up",
  "edit.copy": "Ctrl+C",
};

async function loadStore(registered: Record<string, string> = NEW_DEFAULTS) {
  vi.resetModules();
  const persisted = await import("$lib/state/persisted");
  const { keybindingsStore } = await import("$lib/state/keybindings.svelte");
  const { toastStore } = await import("$lib/state/toast.svelte");
  for (const [id, shortcut] of Object.entries(registered)) keybindingsStore.registerDefault(id, shortcut);
  const loaded = await keybindingsStore.init();
  const settled = () => vi.waitFor(() => expect(persisted.configWriteActivity(FILE).pending).toBe(false));
  return { store: keybindingsStore, loaded, settled, toasts: () => toastStore.toasts.map((t) => t.message) };
}

beforeEach(() => {
  disk.clear();
  failWrites = false;
  storage = new Map();
  vi.stubGlobal("localStorage", {
    getItem: (key: string) => storage.get(key) ?? null,
    setItem: (key: string, value: string) => void storage.set(key, value),
    removeItem: (key: string) => void storage.delete(key),
  });
});

afterEach(() => vi.unstubAllGlobals());

describe("default shortcut changes (#2104)", () => {
  it("gives a fresh install the new defaults and stamps the file", async () => {
    const { store } = await loadStore();
    expect(store.getShortcut("view.toggleSidebar")).toBe("Ctrl+B");
    expect(store.getShortcut("general.openTerminal")).toBe("Ctrl+`");
    expect(store.getShortcut("general.openKeybindings")).toBe("Ctrl+K Ctrl+S");
    expect(onDisk()).toEqual({ $version: CURRENT_KEYBINDINGS_VERSION });
  });

  it("keeps an existing install on the keys it learned", async () => {
    storage.set("explorer-keybindings-sidebar-migration", "true");
    const { store } = await loadStore();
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
    const { store } = await loadStore();
    expect(store.getShortcut("view.toggleSidebar")).toBe("Ctrl+B");
  });

  it("survives a corrupt stored keybindings value", async () => {
    storage.set("explorer-keybindings", "null");
    const { store } = await loadStore();
    expect(store.getShortcut("view.toggleSidebar")).toBe("Alt+M B");
    expect(store.getShortcut("general.openQuickOpen")).toBe("Ctrl+P");
  });

  it("pins once: Reset to Default adopts the new default and survives a restart", async () => {
    storage.set("explorer-keybindings-sidebar-migration", "true");
    let { store, settled } = await loadStore();
    store.resetToDefault("view.toggleSidebar");
    expect(store.getShortcut("view.toggleSidebar")).toBe("Ctrl+B");
    await settled();
    ({ store } = await loadStore());
    expect(store.getShortcut("view.toggleSidebar")).toBe("Ctrl+B");
    expect(store.getShortcut("general.openTerminal")).toBe("Alt+M T");
  });

  it("a fresh install keeps the new defaults after a restart", async () => {
    await loadStore();
    const { store } = await loadStore();
    expect(store.getShortcut("view.toggleSidebar")).toBe("Ctrl+B");
  });

  it("pins previous defaults into a file written before the ledger, keeping its overrides", async () => {
    // A hand-written file, or one from a shell that predates the stamp.
    put({ "view.toggleSidebar": "F9" });
    const { store } = await loadStore();
    expect(store.getShortcut("view.toggleSidebar")).toBe("F9");
    expect(store.getShortcut("general.openTerminal")).toBe("Alt+M T");
    expect(onDisk()).toMatchObject({ $version: CURRENT_KEYBINDINGS_VERSION, "view.toggleSidebar": "F9", "general.openTerminal": "Alt+M T" });
  });

  it("shows the site demo the new defaults", async () => {
    const plan = builtinDemoBootPlan();
    put(JSON.parse(plan.storage["mock-config-files"])[FILE]);
    for (const [key, value] of Object.entries(plan.storage)) storage.set(key, value);
    const { store } = await loadStore();
    expect(store.getShortcut("view.toggleSidebar")).toBe("Ctrl+B");
  });
});

describe("one-time migration from localStorage (#2176)", () => {
  it("seeds a missing file with the stored overrides and stamp, then drops the old keys", async () => {
    storage.set("explorer-keybindings", JSON.stringify({ "navigation.goUp": "Ctrl+Shift+Y", "edit.copy": null }));
    storage.set("explorer-keybindings-version", JSON.stringify(CURRENT_KEYBINDINGS_VERSION));
    storage.set("explorer-keybindings-sidebar-migration", "true");
    const { store } = await loadStore();

    expect(store.getShortcut("navigation.goUp")).toBe("Ctrl+Shift+Y");
    expect(store.getShortcut("edit.copy")).toBeUndefined();
    expect(onDisk()).toEqual({ $version: CURRENT_KEYBINDINGS_VERSION, "navigation.goUp": "Ctrl+Shift+Y", "edit.copy": null });
    expect([...storage.keys()].filter((key) => key.startsWith("explorer-keybindings"))).toEqual([]);
  });

  it("applies the pre-ledger sidebar migration to a store that never ran it", async () => {
    storage.set("explorer-keybindings", JSON.stringify({ "view.focusFilesSidebar": "Alt+M T", "navigation.goUp": "F2" }));
    await loadStore();
    expect(onDisk()).not.toHaveProperty("view.focusFilesSidebar");
    expect(onDisk()["navigation.goUp"]).toBe("F2");
  });

  it("keeps the old keys when the seed write fails, and seeds on the next launch", async () => {
    storage.set("explorer-keybindings", JSON.stringify({ "navigation.goUp": "F2" }));
    failWrites = true;
    let { store } = await loadStore();
    // This launch still uses them.
    expect(store.getShortcut("navigation.goUp")).toBe("F2");
    expect(disk.has(FILE)).toBe(false);
    expect(storage.has("explorer-keybindings")).toBe(true);

    failWrites = false;
    ({ store } = await loadStore());
    expect(store.getShortcut("navigation.goUp")).toBe("F2");
    expect(onDisk()["navigation.goUp"]).toBe("F2");
    expect(storage.has("explorer-keybindings")).toBe(false);
  });

  it("merges the old keys into a file another shell created; the file wins per command", async () => {
    put({ $version: CURRENT_KEYBINDINGS_VERSION, "navigation.goUp": "F3" });
    storage.set("explorer-keybindings", JSON.stringify({ "navigation.goUp": "F2", "edit.copy": null }));
    const { store } = await loadStore();
    expect(store.getShortcut("navigation.goUp")).toBe("F3");
    expect(store.getShortcut("edit.copy")).toBeUndefined();
    expect(onDisk()).toEqual({ $version: CURRENT_KEYBINDINGS_VERSION, "navigation.goUp": "F3", "edit.copy": null });
    // Dropped once merged, so deleting the file later stays a reset.
    expect(storage.has("explorer-keybindings")).toBe(false);
  });

  it("a blank file is left alone; the first change seeds it and the next launch still merges the old keys", async () => {
    storage.set("explorer-keybindings", JSON.stringify({ "navigation.goUp": "F2" }));
    put("   ");
    let { store, loaded, settled } = await loadStore();
    expect(loaded).toBe(false);
    store.setShortcut("edit.copy", "F5");
    await settled();
    expect(onDisk()).toMatchObject({ "edit.copy": "F5" });
    expect(storage.has("explorer-keybindings")).toBe(true);

    ({ store } = await loadStore());
    expect(store.getShortcut("navigation.goUp")).toBe("F2");
    expect(store.getShortcut("edit.copy")).toBe("F5");
    expect(storage.has("explorer-keybindings")).toBe(false);
  });
});

describe("keybindings.json round trip (#2176)", () => {
  it("writes overrides, unbinds and resets per command, and a restart reads them back", async () => {
    let { store, settled } = await loadStore();
    store.setShortcut("navigation.goUp", "Alt+M M");
    store.setShortcut("edit.copy", null);
    store.setShortcut("general.openQuickOpen", "F4");
    store.resetToDefault("general.openQuickOpen");
    await settled();
    expect(onDisk()).toEqual({ $version: CURRENT_KEYBINDINGS_VERSION, "navigation.goUp": "Alt+M M", "edit.copy": null });
    expect(store.document).toEqual(onDisk());

    ({ store } = await loadStore());
    expect(store.getShortcut("navigation.goUp")).toBe("Alt+M M");
    expect(store.getShortcut("edit.copy")).toBeUndefined();
    expect(store.getShortcut("general.openQuickOpen")).toBe("Ctrl+P");
  });

  it("keeps a command another shell changed while this window saves another", async () => {
    const { store, settled } = await loadStore();
    put({ ...onDisk(), "edit.copy": "Ctrl+Alt+C" });
    store.setShortcut("navigation.goUp", "F2");
    await settled();
    expect(onDisk()).toMatchObject({ "edit.copy": "Ctrl+Alt+C", "navigation.goUp": "F2" });
    // The merged file comes back and is adopted.
    expect(store.getShortcut("edit.copy")).toBe("Ctrl+Alt+C");
  });

  it("Reset All removes only the overrides, never the stamp", async () => {
    const { store, settled } = await loadStore();
    store.setShortcuts({ "navigation.goUp": "F2", "edit.copy": null });
    await settled();
    store.resetAllToDefaults();
    await settled();
    expect(onDisk()).toEqual({ $version: CURRENT_KEYBINDINGS_VERSION });
  });
});

describe("external changes (#2176)", () => {
  it("adopts an edit made by another shell or the user", async () => {
    const { store } = await loadStore();
    put({ $version: CURRENT_KEYBINDINGS_VERSION, "navigation.goUp": "Ctrl+Alt+U", "edit.copy": null, junk: 7 });
    expect(await store.reloadFromDisk()).toBe(true);
    expect(store.getShortcut("navigation.goUp")).toBe("Ctrl+Alt+U");
    expect(store.getShortcut("edit.copy")).toBeUndefined();
    expect(store.hasCustomShortcut("junk")).toBe(false);
  });

  it("a deleted file resets to the defaults", async () => {
    put({ $version: CURRENT_KEYBINDINGS_VERSION, "navigation.goUp": "F2" });
    const { store } = await loadStore();
    disk.delete(FILE);
    await store.reloadFromDisk();
    expect(store.getShortcut("navigation.goUp")).toBe("Alt+Up");
  });

  it("a malformed edit keeps the current shortcuts, reports it, and is never written over", async () => {
    put({ $version: CURRENT_KEYBINDINGS_VERSION, "navigation.goUp": "F2" });
    const { store, toasts } = await loadStore();
    put("{ not json");
    expect(await store.reloadFromDisk()).toBe(false);
    expect(store.getShortcut("navigation.goUp")).toBe("F2");
    expect(toasts()).toContain("keybindings.json could not be read — keeping the current shortcuts");

    store.setShortcut("edit.copy", "F5");
    await Promise.resolve();
    expect(disk.get(FILE)).toBe("{ not json");
  });
});

describe("a malformed file at startup (#2176)", () => {
  it.each([["{ not json"], ["[1, 2]"], ["\"text\""]])("%s keeps the defaults, reports it and stays untouched", async (text) => {
    put(text);
    storage.set("explorer-keybindings", JSON.stringify({ "navigation.goUp": "F2" }));
    const { store, loaded, toasts } = await loadStore();
    expect(loaded).toBe(false);
    expect(store.getShortcut("navigation.goUp")).toBe("Alt+Up");
    expect(toasts()).toContain("keybindings.json could not be read — keeping the current shortcuts");
    expect(disk.get(FILE)).toBe(text);
  });
});
