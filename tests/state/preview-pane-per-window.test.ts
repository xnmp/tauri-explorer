/**
 * Preview pane visibility is per-window (#2110).
 *
 * Every window shares settings.json, and each one adopts the file when the
 * config watcher reports another window's write. Toggling the preview pane in
 * one window must not open or close it in the others; a new window still
 * starts from the last value written.
 */
import { describe, it, expect, vi, beforeEach } from "vitest";
import { CURRENT_SETTINGS_VERSION } from "$lib/domain/settings-migration";
import { isConfigRead, readThrough } from "./config-read-through";
import { applyConfigChanges, type ConfigChanges } from "$lib/domain/config-changes";

const readConfigFileMock = vi.fn();
// Settings saves are per-key merges (#2093). The merge leaf is faked over an
// in-memory file so the queue's pending/last-written bookkeeping stays real.
let disk: Record<string, unknown> = {};
const mergeConfigFileMock = vi.fn(async (_filename: string, changes: ConfigChanges) => {
  disk = applyConfigChanges(disk, changes);
  return { ok: true, data: JSON.stringify(disk, null, 2) };
});

vi.mock("$lib/api/config", async (importOriginal) => {
  const original = await importOriginal<Record<string, unknown>>();
  return {
    ...original,
    readConfigFile: (...args: unknown[]) => readConfigFileMock(...args),
    mergeConfigFile: async (filename: string, changes: ConfigChanges) =>
      isConfigRead(changes) ? readThrough(await readConfigFileMock(filename)) : mergeConfigFileMock(filename, changes),
  };
});

async function freshSettings() {
  vi.resetModules();
  return (await import("$lib/state/settings.svelte")).settingsStore;
}

// Stamped as this version writes it: reloads adopt the file as written (#2130).
const blob = (settings: Record<string, unknown>) => ({
  ok: true,
  data: JSON.stringify({ settingsVersion: CURRENT_SETTINGS_VERSION, ...settings }, null, 2),
});

beforeEach(() => {
  vi.clearAllMocks();
  localStorage.clear();
  readConfigFileMock.mockResolvedValue({ ok: false, error: "not found" });
  disk = {};
});

describe("preview pane visibility across windows (#2110)", () => {
  it("ignores another window opening the preview pane", async () => {
    const settingsStore = await freshSettings();
    await settingsStore.init();
    expect(settingsStore.showPreviewPane).toBe(false);

    readConfigFileMock.mockResolvedValue(blob({ showPreviewPane: true }));
    expect(await settingsStore.reloadFromDisk()).toBe("unchanged");
    expect(settingsStore.showPreviewPane).toBe(false);
  });

  it("ignores another window closing the preview pane but adopts its other changes", async () => {
    readConfigFileMock.mockResolvedValue(blob({ showPreviewPane: true }));
    const settingsStore = await freshSettings();
    await settingsStore.init();
    expect(settingsStore.showPreviewPane).toBe(true);

    readConfigFileMock.mockResolvedValue(blob({ showPreviewPane: false, theme: "nord" }));
    expect(await settingsStore.reloadFromDisk()).toBe("external-change");
    expect(settingsStore.theme).toBe("nord");
    expect(settingsStore.showPreviewPane).toBe(true);
  });

  it("starts a new window from the last value written", async () => {
    readConfigFileMock.mockResolvedValue(blob({ showPreviewPane: true }));
    const settingsStore = await freshSettings();
    await settingsStore.init();
    expect(settingsStore.showPreviewPane).toBe(true);
  });
});
