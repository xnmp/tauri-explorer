/**
 * Preview pane visibility is per-window (#2110).
 *
 * Every window shares settings.json, and each one adopts the file when the
 * config watcher reports another window's write. Toggling the preview pane in
 * one window must not open or close it in the others; a new window still
 * starts from the last value written.
 */
import { describe, it, expect, vi, beforeEach } from "vitest";

const readConfigFileMock = vi.fn();
const writeConfigFileMock = vi.fn();

vi.mock("$lib/api/config", async (importOriginal) => {
  const original = await importOriginal<Record<string, unknown>>();
  return {
    ...original,
    readConfigFile: (...args: unknown[]) => readConfigFileMock(...args),
    writeConfigFile: (...args: unknown[]) => writeConfigFileMock(...args),
  };
});

async function freshSettings() {
  vi.resetModules();
  return (await import("$lib/state/settings.svelte")).settingsStore;
}

const blob = (settings: Record<string, unknown>) => ({ ok: true, data: JSON.stringify(settings, null, 2) });

beforeEach(() => {
  vi.clearAllMocks();
  localStorage.clear();
  readConfigFileMock.mockResolvedValue({ ok: false, error: "not found" });
  writeConfigFileMock.mockResolvedValue({ ok: true, data: undefined });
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
