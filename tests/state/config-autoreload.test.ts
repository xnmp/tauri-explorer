/**
 * Config autoreload wiring (#599).
 *
 * `decideConfigReload` is unit-tested on its own; this suite pins the two
 * things above it that a pure function can't:
 *
 *  - `settingsStore.reloadFromDisk` really re-reads the file, adopts external
 *    edits, and refuses our own writes (the loop/revert hazard);
 *  - `handleConfigFileChanged` routes settings.json to the settings reload and
 *    themes/*.css to the theme re-injection, and only touches the theme when
 *    the reload actually changed something.
 *
 * The end-to-end path (a real editor writing the file, the Rust watcher
 * noticing, the window repainting) is verified against the real binary — a
 * browser E2E here would only prove the mock agrees with itself.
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
    // persisted.mergeConfigQueued is exercised for real so its
    // pending/last-written bookkeeping is under test too; only the IPC leaf
    // is faked.
    mergeConfigFile: async (filename: string, changes: ConfigChanges) =>
      isConfigRead(changes) ? readThrough(await readConfigFileMock(filename)) : mergeConfigFileMock(filename, changes),
  };
});

async function freshSettings() {
  vi.resetModules();
  const persisted = await import("$lib/state/persisted");
  const settings = await import("$lib/state/settings.svelte");
  return {
    ...settings,
    /** Wait until no config write is outstanding, so a later reload is not
     *  rejected as racing one. `writeConfigFile` being *called* is not enough
     *  — the queue clears a microtask after it resolves. */
    settleWrites: () =>
      vi.waitFor(() =>
        expect(persisted.configWriteActivity("settings.json").pending).toBe(false),
      ),
  };
}

/** settings.json as this version writes it: stamped (reloads adopt the file
 *  as written and never migrate, #2130). */
function blob(settings: Record<string, unknown>): string {
  return JSON.stringify({ settingsVersion: CURRENT_SETTINGS_VERSION, ...settings }, null, 2);
}

beforeEach(() => {
  vi.clearAllMocks();
  localStorage.clear();
  readConfigFileMock.mockResolvedValue({ ok: false, error: "not found" });
  disk = {};
});

describe("settingsStore.reloadFromDisk", () => {
  it("adopts a theme changed in settings.json outside the app", async () => {
    const { settingsStore } = await freshSettings();
    await settingsStore.init();
    expect(settingsStore.theme).toBe("light");

    readConfigFileMock.mockResolvedValue({ ok: true, data: blob({ theme: "nord" }) });
    expect(await settingsStore.reloadFromDisk()).toBe("external-change");
    expect(settingsStore.theme).toBe("nord");
  });

  it("adopts non-theme settings too", async () => {
    const { settingsStore } = await freshSettings();
    await settingsStore.init();
    expect(settingsStore.showHidden).toBe(false);

    readConfigFileMock.mockResolvedValue({
      ok: true,
      data: blob({ showHidden: true, showSidebar: false }),
    });
    expect(await settingsStore.reloadFromDisk()).toBe("external-change");
    expect(settingsStore.showHidden).toBe(true);
    expect(settingsStore.showSidebar).toBe(false);
  });

  it("keeps missing keys at their defaults rather than dropping them", async () => {
    const { settingsStore } = await freshSettings();
    await settingsStore.init();

    readConfigFileMock.mockResolvedValue({ ok: true, data: blob({ theme: "nord" }) });
    await settingsStore.reloadFromDisk();
    expect(settingsStore.zoomLevel).toBe(100);
    expect(settingsStore.showSidebar).toBe(true);
  });

  it("ignores the app's own save coming back through the watcher", async () => {
    const { settingsStore, settleWrites } = await freshSettings();
    await settingsStore.init();
    settingsStore.setTheme("nord");
    // Let the queued write land so it is recorded as ours.
    await settleWrites();
    const written = (await mergeConfigFileMock.mock.results.at(-1)!.value).data as string;

    readConfigFileMock.mockResolvedValue({ ok: true, data: written });
    // Read in queue order after our write, it matches memory (#2130).
    expect(await settingsStore.reloadFromDisk()).toBe("unchanged");
    expect(settingsStore.theme).toBe("nord");
  });

  it("does not revert a change made while an older write is still in flight", async () => {
    // The revert hazard: the watcher reports write N after memory moved to
    // N+1. Reads are queued behind this window's writes (#2130), so the read
    // sees the file after the write instead of before it.
    const { settingsStore } = await freshSettings();
    await settingsStore.init();

    let releaseWrite: () => void = () => {};
    mergeConfigFileMock.mockImplementationOnce(
      (_filename, changes) => new Promise((resolve) => {
        releaseWrite = () => {
          disk = applyConfigChanges(disk, changes);
          resolve({ ok: true, data: JSON.stringify(disk, null, 2) });
        };
      }),
    );
    readConfigFileMock.mockImplementation(async () => ({ ok: true, data: blob(disk) }));
    settingsStore.setTheme("nord");

    const reloading = settingsStore.reloadFromDisk();
    expect(settingsStore.theme).toBe("nord");
    releaseWrite();
    await reloading;
    expect(settingsStore.theme).toBe("nord");
  });

  it("keeps the current settings when the file is unreadable or corrupt", async () => {
    const { settingsStore, settleWrites } = await freshSettings();
    await settingsStore.init();
    settingsStore.setTheme("nord");

    // Let the setTheme write settle so it cannot be mistaken for a race.
    await settleWrites();

    readConfigFileMock.mockResolvedValue({ ok: false, error: "EACCES" });
    expect(await settingsStore.reloadFromDisk()).toBe("unusable");
    expect(settingsStore.theme).toBe("nord");

    for (const data of ["", "{ truncated", "null", "[1,2,3]"]) {
      readConfigFileMock.mockResolvedValue({ ok: true, data });
      expect(await settingsStore.reloadFromDisk()).toBe("unusable");
      expect(settingsStore.theme).toBe("nord");
    }
  });

  it("reports no change when the file matches what is already in memory", async () => {
    const { settingsStore } = await freshSettings();
    await settingsStore.init();

    readConfigFileMock.mockResolvedValue({ ok: true, data: blob({ theme: "light" }) });
    expect(await settingsStore.reloadFromDisk()).toBe("unchanged");
  });
});

describe("handleConfigFileChanged", () => {
  async function wired(options: { reloadResult: string }) {
    vi.resetModules();
    const syncFromSettings = vi.fn();
    const initTheme = vi.fn(async () => {});
    const reloadFromDisk = vi.fn(async () => options.reloadResult);
    const showToast = vi.fn();

    vi.doMock("$lib/state/settings.svelte", () => ({
      settingsStore: { reloadFromDisk },
    }));
    vi.doMock("$lib/state/theme.svelte", () => ({
      themeStore: { syncFromSettings, initTheme },
    }));
    vi.doMock("$lib/state/toast.svelte", () => ({
      toastStore: { show: showToast },
    }));

    const { handleConfigFileChanged } = await import("$lib/state/config-watch");
    return { handleConfigFileChanged, reloadFromDisk, syncFromSettings, initTheme, showToast };
  }

  it("re-applies the theme after settings.json really changed", async () => {
    const w = await wired({ reloadResult: "external-change" });
    await w.handleConfigFileChanged("settings.json");
    expect(w.reloadFromDisk).toHaveBeenCalledOnce();
    expect(w.syncFromSettings).toHaveBeenCalledOnce();
    expect(w.initTheme).not.toHaveBeenCalled();
  });

  it("does not repaint the theme when the reload was a no-op", async () => {
    for (const reason of ["own-write-echo", "self-write-overlap", "unchanged"]) {
      const w = await wired({ reloadResult: reason });
      await w.handleConfigFileChanged("settings.json");
      expect(w.reloadFromDisk).toHaveBeenCalledOnce();
      expect(w.syncFromSettings).not.toHaveBeenCalled();
      expect(w.showToast).not.toHaveBeenCalled();
    }
  });

  it("tells the user when their hand-edited settings.json cannot be read", async () => {
    // Silence here reads as "autoreload is broken" rather than "your JSON has
    // a typo", while the visible settings are no longer the ones they wrote.
    const w = await wired({ reloadResult: "unusable" });
    await w.handleConfigFileChanged("settings.json");
    expect(w.syncFromSettings).not.toHaveBeenCalled();
    expect(w.showToast).toHaveBeenCalledOnce();
    expect(w.showToast.mock.calls[0][0]).toMatch(/settings\.json/);
    expect(w.showToast.mock.calls[0][1]).toBe("error");
  });

  it("re-injects user theme CSS when a themes/*.css file changes", async () => {
    const w = await wired({ reloadResult: "unchanged" });
    await w.handleConfigFileChanged("themes/midnight.css");
    expect(w.initTheme).toHaveBeenCalledOnce();
    expect(w.reloadFromDisk).not.toHaveBeenCalled();
  });

  it("ignores config files nothing reacts to", async () => {
    const w = await wired({ reloadResult: "external-change" });
    await w.handleConfigFileChanged("bookmarks.json");
    expect(w.reloadFromDisk).not.toHaveBeenCalled();
    expect(w.initTheme).not.toHaveBeenCalled();
    expect(w.syncFromSettings).not.toHaveBeenCalled();
  });
});
