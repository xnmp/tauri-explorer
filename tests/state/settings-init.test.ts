/**
 * settingsStore init/update contracts (#280).
 *
 * The subtle rule under test: on init(), a valid config FILE wins over
 * whatever localStorage holds (and is mirrored back into localStorage);
 * with no config file, localStorage survives and is migrated to the file.
 * update() must merge partially and persist.
 */
import { describe, it, expect, vi, beforeEach } from "vitest";
import { isConfigRead, queuedReadThrough } from "./config-read-through";
import { darkIslandAlpha } from "$lib/domain/vibrancy-opacity";
import { applyConfigChanges, type ConfigChanges } from "$lib/domain/config-changes";

const readConfigFileMock = vi.fn();
// Settings writes are per-key merges (#2093). This fake applies them to the
// file the store first read, as the platform writer would, refusing a file
// that is not a JSON object; `fileOnDisk` is the outcome.
const mergeConfigQueuedMock = vi.fn(async (..._args: unknown[]): Promise<string | null> => {
  const file = await fileOnDisk();
  return file === null ? null : JSON.stringify(file, null, 2);
});

/** settings.json after every merge so far, or null if it is not an object. */
async function fileOnDisk(): Promise<Record<string, unknown> | null> {
  let file: Record<string, unknown> = {};
  try {
    const first = (await readConfigFileMock.mock.results[0]?.value) as { ok: boolean; data?: string } | undefined;
    if (first?.ok && first.data) {
      const parsed: unknown = JSON.parse(first.data);
      if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) return null;
      file = parsed as Record<string, unknown>;
    }
  } catch (error) {
    if (error instanceof SyntaxError) return null;
  }
  for (const [name, changes] of mergeConfigQueuedMock.mock.calls) {
    if (name === "settings.json") file = applyConfigChanges(file, changes as ConfigChanges);
  }
  return file;
}

vi.mock("$lib/api/config", async (importOriginal) => {
  const original = await importOriginal<Record<string, unknown>>();
  return {
    ...original,
    readConfigFile: (...args: unknown[]) => readConfigFileMock(...args),
  };
});

vi.mock("$lib/state/persisted", async (importOriginal) => {
  const original = await importOriginal<Record<string, unknown>>();
  return {
    ...original,
    mergeConfigQueued: async (...args: unknown[]) =>
      isConfigRead(args[1] as ConfigChanges)
        ? queuedReadThrough((await readConfigFileMock(args[0])) ?? { ok: false })
        : mergeConfigQueuedMock(...(args as [])),
  };
});

async function freshStore() {
  vi.resetModules();
  const mod = await import("$lib/state/settings.svelte");
  return mod.settingsStore;
}

beforeEach(() => {
  vi.clearAllMocks();
  localStorage.clear();
});

describe("settingsStore.init precedence (#280)", () => {
  it("a valid config file overrides localStorage and is mirrored back to it", async () => {
    localStorage.setItem("explorer-settings", JSON.stringify({ showHidden: true, zoomLevel: 150 }));
    readConfigFileMock.mockResolvedValue({
      ok: true,
      data: JSON.stringify({ showHidden: false, zoomLevel: 120 }),
    });
    const store = await freshStore();

    await store.init();

    expect(store.showHidden).toBe(false);
    expect(store.zoomLevel).toBe(120);
    // Mirrored: localStorage now matches the file, not its stale pre-init value.
    const mirrored = JSON.parse(localStorage.getItem("explorer-settings")!);
    expect(mirrored.zoomLevel).toBe(120);
  });

  it("without a config file, localStorage values survive and migrate to the file", async () => {
    localStorage.setItem("explorer-settings", JSON.stringify({ showHidden: true }));
    // A missing file reads as "" (a failed read is not promoted over, #2130).
    readConfigFileMock.mockResolvedValue({ ok: true, data: "" });
    const store = await freshStore();

    await store.init();

    expect(store.showHidden).toBe(true);
    expect(await fileOnDisk()).toMatchObject({ showHidden: true });
  });

  it("a corrupt config file falls back to localStorage instead of throwing", async () => {
    localStorage.setItem("explorer-settings", JSON.stringify({ showHidden: true }));
    readConfigFileMock.mockResolvedValue({ ok: true, data: "{not json" });
    const store = await freshStore();

    await expect(store.init()).resolves.toBeUndefined();
    expect(store.showHidden).toBe(true);
  });

  it("a config file holding a JSON array falls back to localStorage, not to bare defaults", async () => {
    // Valid JSON but not a settings object. It parses, so a `typeof === "object"`
    // check alone lets it through and the merge yields pure defaults — silently
    // discarding the localStorage cache that still holds the user's settings.
    localStorage.setItem("explorer-settings", JSON.stringify({ showHidden: true }));
    readConfigFileMock.mockResolvedValue({ ok: true, data: "[1,2,3]" });
    const store = await freshStore();

    await store.init();

    expect(store.showHidden).toBe(true);
  });

  it("unknown keys in the config file don't clobber defaults for known ones", async () => {
    readConfigFileMock.mockResolvedValue({
      ok: true,
      data: JSON.stringify({ someFutureSetting: 42 }),
    });
    const store = await freshStore();

    await store.init();

    // Defaults intact for everything the file didn't set.
    expect(store.showSidebar).toBe(true);
    expect(store.layoutTheme).toBe("default");
  });

  it("preserves unknown config fields on a later settings write without exposing them live", async () => {
    readConfigFileMock.mockResolvedValue({
      ok: true,
      data: JSON.stringify({
        showHidden: true,
        settingsVersion: 999,
        futureSurface: { mode: "spatial", enabled: true },
      }),
    });
    const store = await freshStore();

    await store.init();
    expect((store.state as unknown as Record<string, unknown>).futureSurface).toBeUndefined();
    store.update({ showSidebar: false });

    const written = (await fileOnDisk())!;
    expect(written.futureSurface).toEqual({ mode: "spatial", enabled: true });
    expect(written.settingsVersion).toBe(999);
    expect(written.showSidebar).toBe(false);
  });

  it.each([null, [], "wrong", 42])("ignores malformed localStorage root %j", async (value) => {
    localStorage.setItem("explorer-settings", JSON.stringify(value));
    readConfigFileMock.mockResolvedValue({ ok: false, error: "not found" });
    const store = await freshStore();

    await expect(store.init()).resolves.toBeUndefined();
    expect(store.showSidebar).toBe(true);
    expect(store.zoomLevel).toBe(100);
  });

  it("keeps valid partial settings while defaulting malformed nested and scalar values", async () => {
    readConfigFileMock.mockResolvedValue({
      ok: true,
      data: JSON.stringify({
        showHidden: true,
        zoomLevel: "huge",
        backgroundOpacity: null,
        navBarButtons: { back: false, forward: "yes", up: true },
        columnVisibility: null,
        pluginsEnabled: { demo: false, broken: "yes" },
        terminalShortcuts: { home: "Ctrl+A", bad: false },
        viewMode: "unknown",
      }),
    });
    const store = await freshStore();

    await store.init();

    expect(store.showHidden).toBe(true);
    expect(store.zoomLevel).toBe(100);
    expect(store.backgroundOpacity).toBe(100);
    expect(store.navBarButtons).toEqual({ back: false, forward: true, up: true, refresh: false });
    expect(store.columnVisibility).toEqual({ prompt: true, date: true, type: true, size: true, length: true, resolution: true, opened: false });
    expect(store.pluginsEnabled).toEqual({ demo: false });
    expect(store.terminalShortcuts).toEqual({ home: "Ctrl+A" });
    expect(store.viewMode).toBe("details");
  });

  it("defaults finite numeric values outside their consumer bounds", async () => {
    readConfigFileMock.mockResolvedValue({
      ok: true,
      data: JSON.stringify({
        zoomLevel: -1e308,
        terminalPanelHeight: 1e308,
        backgroundOpacity: -1,
        millerLayers: 1e9,
      }),
    });
    const store = await freshStore();
    await store.init();
    expect(store.zoomLevel).toBe(100);
    expect(store.terminalPanelHeight).toBe(240);
    expect(store.backgroundOpacity).toBe(100);
    expect(store.millerLayers).toBe(0);
  });
});

describe("settingsStore.layoutTheme migration (#1306)", () => {
  it.each([
    [{ floatingIslands: true }, "floating-islands"],
    [{ macOsVibrancy: true }, "floating-islands"],
    [{ windowsBackdrop: "acrylic" }, "floating-islands"],
    [{ floatingIslands: false, windowsBackdrop: "off" }, "default"],
  ])("migrates a pre-layout settings.json %j to %s once, and writes it back", async (legacy, expected) => {
    readConfigFileMock.mockResolvedValue({ ok: true, data: JSON.stringify({ ...legacy, settingsVersion: 1 }) });
    const store = await freshStore();

    await store.init();

    expect(store.layoutTheme).toBe(expected);
    const written = (await fileOnDisk())!;
    expect(written.layoutTheme).toBe(expected);
  });

  it("never re-derives a layout the user chose after migrating", async () => {
    readConfigFileMock.mockResolvedValue({
      ok: true,
      data: JSON.stringify({ floatingIslands: true, layoutTheme: "default", settingsVersion: 1 }),
    });
    const store = await freshStore();

    await store.init();

    expect(store.layoutTheme).toBe("default");
  });

  it("derives the layout from a legacy localStorage cache before settings.json loads", async () => {
    localStorage.setItem("explorer-settings", JSON.stringify({ floatingIslands: true }));
    readConfigFileMock.mockReturnValue(new Promise(() => {}));
    const store = await freshStore();

    expect(store.layoutTheme).toBe("floating-islands");
  });

  it("keeps island and native-backdrop preferences independent after migration", async () => {
    readConfigFileMock.mockResolvedValue({ ok: false, error: "not found" });
    const store = await freshStore();

    store.update({ layoutTheme: "hairline-ledger", translucency: true });

    expect(store.layoutTheme).toBe("hairline-ledger");
    expect(store.translucency).toBe(true);
  });
});

describe("settingsStore.translucency migration (#1757)", () => {
  it.each([
    [{ macOsVibrancy: true, vibrancyBlur: true }, true],
    [{ macOsVibrancy: true, vibrancyBlur: false }, true],
    [{ windowsBackdrop: "mica" }, true],
    [{ windowsBackdrop: "acrylic" }, true],
    [{ windowsBackdrop: "off", macOsVibrancy: false }, false],
  ])("migrates %j to Translucency %s once, and writes it back", async (legacy, expected) => {
    readConfigFileMock.mockResolvedValue({ ok: true, data: JSON.stringify({ ...legacy, settingsVersion: 2 }) });
    const store = await freshStore();

    await store.init();

    expect(store.translucency).toBe(expected);
    const written = (await fileOnDisk())!;
    expect(written.translucency).toBe(expected);
    expect(written.settingsVersion).toBe(3);
  });

  /** The slider value whose dark island alpha is nearest `alpha`: a neighbour is never closer. */
  const expectNearestIslandAlpha = (percent: number, alpha: number) => {
    const miss = (p: number) => Math.abs(darkIslandAlpha(p) - alpha);
    expect(miss(percent)).toBeLessThanOrEqual(miss(percent - 1));
    expect(miss(percent)).toBeLessThanOrEqual(miss(percent + 1));
    expect(miss(percent)).toBeLessThan(0.02);
  };

  it("keeps a macOS Translucency Opacity and carries a Windows Backdrop Opacity over by island alpha", async () => {
    readConfigFileMock.mockResolvedValue({
      ok: true,
      data: JSON.stringify({ windowsBackdrop: "acrylic", windowsBackdropOpacity: 65, settingsVersion: 2 }),
    });
    const windows = await freshStore();
    await windows.init();
    // The slider value whose dark island shows the same 65% alpha (domain/vibrancy-opacity).
    expectNearestIslandAlpha(windows.translucencyOpacity, 0.65);

    readConfigFileMock.mockResolvedValue({
      ok: true,
      data: JSON.stringify({ macOsVibrancy: true, translucencyOpacity: 30, settingsVersion: 2 }),
    });
    const mac = await freshStore();
    await mac.init();
    expect(mac.translucencyOpacity).toBe(30);
  });

  it("carries a Windows Backdrop Opacity over a translucencyOpacity some earlier save wrote by default", async () => {
    // The slider was macOS-only before #1757, so a Windows blob's value is the
    // default that a whole-object save (or the localStorage promotion) wrote.
    readConfigFileMock.mockResolvedValue({
      ok: true,
      data: JSON.stringify({
        windowsBackdrop: "mica", windowsBackdropOpacity: 65, translucencyOpacity: 55, settingsVersion: 0,
      }),
    });
    const store = await freshStore();
    await store.init();
    expect(store.translucencyOpacity).not.toBe(55);
    expectNearestIslandAlpha(store.translucencyOpacity, 0.65);
  });

  it("never re-derives Translucency the user turned off after migrating", async () => {
    readConfigFileMock.mockResolvedValue({
      ok: true,
      data: JSON.stringify({ macOsVibrancy: true, translucency: false, settingsVersion: 3 }),
    });
    const store = await freshStore();

    await store.init();

    expect(store.translucency).toBe(false);
  });

  it("derives Translucency from a legacy localStorage cache before settings.json loads", async () => {
    localStorage.setItem("explorer-settings", JSON.stringify({ windowsBackdrop: "mica" }));
    readConfigFileMock.mockReturnValue(new Promise(() => {}));
    const store = await freshStore();

    expect(store.translucency).toBe(true);
  });
});

describe("settingsStore preview pane position (#460)", () => {
  it("defaults to 'right'", async () => {
    readConfigFileMock.mockResolvedValue({ ok: false, error: "not found" });
    const store = await freshStore();
    expect(store.previewPanePosition).toBe("right");
  });

  it("setPreviewPanePosition validates and coerces unknown values to 'right'", async () => {
    readConfigFileMock.mockResolvedValue({ ok: false, error: "not found" });
    const store = await freshStore();

    store.setPreviewPanePosition("bottom");
    expect(store.previewPanePosition).toBe("bottom");

    store.setPreviewPanePosition("nonsense");
    expect(store.previewPanePosition).toBe("right");
  });

  it("cyclePreviewPanePosition steps right -> bottom -> top -> auto -> right (#467 adds auto)", async () => {
    readConfigFileMock.mockResolvedValue({ ok: false, error: "not found" });
    const store = await freshStore();

    store.cyclePreviewPanePosition();
    expect(store.previewPanePosition).toBe("bottom");
    store.cyclePreviewPanePosition();
    expect(store.previewPanePosition).toBe("top");
    store.cyclePreviewPanePosition();
    expect(store.previewPanePosition).toBe("auto");
    store.cyclePreviewPanePosition();
    expect(store.previewPanePosition).toBe("right");
  });

  it("reading the getter repairs a malformed persisted value without a write", async () => {
    localStorage.setItem("explorer-settings", JSON.stringify({ previewPanePosition: "sideways" }));
    readConfigFileMock.mockResolvedValue({ ok: false, error: "not found" });
    const store = await freshStore();
    expect(store.previewPanePosition).toBe("right");
  });
});

describe("settingsStore auto dock mode (#467)", () => {
  it("setPreviewPanePosition accepts 'auto' and stores it as the raw mode", async () => {
    readConfigFileMock.mockResolvedValue({ ok: false, error: "not found" });
    const store = await freshStore();

    store.setPreviewPanePosition("auto");
    expect(store.previewPanePosition).toBe("auto");
  });

  it("resolvedPreviewPanePosition resolves 'auto' to a concrete edge instead of leaking 'auto' to layout", async () => {
    readConfigFileMock.mockResolvedValue({ ok: false, error: "not found" });
    const store = await freshStore();

    store.setPreviewPanePosition("auto");
    // No `window` global in this suite (node test environment) — the window
    // geometry inputs are degenerate (0x0), so resolution falls back to the
    // same safe default as malformed input, and — critically — the result is
    // always one of the three concrete edges, never "auto" itself.
    expect(store.resolvedPreviewPanePosition).toBe("right");
    expect(["right", "bottom", "top"]).toContain(store.resolvedPreviewPanePosition);
  });

  it("resolvedPreviewPanePosition passes concrete positions through unchanged", async () => {
    readConfigFileMock.mockResolvedValue({ ok: false, error: "not found" });
    const store = await freshStore();

    store.setPreviewPanePosition("bottom");
    expect(store.resolvedPreviewPanePosition).toBe("bottom");
    expect(store.previewPanePosition).toBe("bottom");
  });
});

describe("settingsStore preview pane size", () => {
  it("setPreviewPaneHeight clamps to 0..600", async () => {
    readConfigFileMock.mockResolvedValue({ ok: false, error: "not found" });
    const store = await freshStore();

    store.setPreviewPaneHeight(-50);
    expect(store.previewPaneHeight).toBe(0);
    store.setPreviewPaneHeight(999);
    expect(store.previewPaneHeight).toBe(600);
    store.setPreviewPaneHeight(300);
    expect(store.previewPaneHeight).toBe(300);
  });
});

describe("settingsStore.update (#280)", () => {
  it("merges partially and persists to localStorage", async () => {
    readConfigFileMock.mockResolvedValue({ ok: false, error: "not found" });
    const store = await freshStore();

    store.update({ showHidden: true });

    expect(store.showHidden).toBe(true);
    expect(store.showSidebar).toBe(true); // untouched key keeps its value
    const persisted = JSON.parse(localStorage.getItem("explorer-settings")!);
    expect(persisted.showHidden).toBe(true);
  });
});

describe("numeric settings consumer contracts", () => {
  it("rejects fractional counts and dimensions between zero and the panel minimum", async () => {
    const { normalizeSettingsInput } = await import("$lib/state/settings.svelte");
    expect(normalizeSettingsInput({
      listViewColumns: 2.5, recentItemsCount: 3.5, millerLayers: 1.5,
      millerLayersPreferred: 2.5, settingsVersion: 1.5,
      previewPaneWidth: 1, previewPaneHeight: 1,
    })).toEqual({});
    expect(normalizeSettingsInput({
      listViewColumns: 6, previewPaneWidth: 0, previewPaneHeight: 120,
      backgroundOpacity: 0.5, zoomLevel: 100.5, previewFontSize: 27.5,
    })).toEqual({
      listViewColumns: 6, previewPaneWidth: 0, previewPaneHeight: 120,
      backgroundOpacity: 0.5, zoomLevel: 100.5, previewFontSize: 27.5,
    });
  });

  it("preserves the four-column command and clamps setters to usable panel and count values", async () => {
    const store = await freshStore();
    store.setListViewColumns(4);
    expect(store.listViewColumns).toBe(4);
    store.setPreviewPaneWidth(1);
    store.setPreviewPaneHeight(1);
    expect(store.previewPaneWidth).toBe(160);
    expect(store.previewPaneHeight).toBe(120);
    store.setMillerLayers(1.4);
    expect(store.millerLayers).toBe(1);
    expect(store.state.millerLayersPreferred).toBe(1);
    store.setRecentItemsCount(2.4);
    expect(store.recentItemsCount).toBe(2);
    store.setPreviewPaneWidth(0);
    expect(store.previewPaneWidth).toBe(0);
  });

  it("generic updates and non-finite setters cannot bypass the persisted contract", async () => {
    const store = await freshStore();
    store.update({ zoomLevel: 125 });
    store.update({ zoomLevel: Number.NaN, listViewColumns: 2.5, previewPaneWidth: 1 });
    store.setMillerLayers(Number.NaN);
    store.setListViewColumns(Number.POSITIVE_INFINITY);
    expect(store.zoomLevel).toBe(125);
    expect(store.listViewColumns).toBe(0);
    expect(store.previewPaneWidth).toBe(0);
    expect(Number.isInteger(store.millerLayers)).toBe(true);
    const saved = JSON.parse(localStorage.getItem("explorer-settings")!);
    expect(saved.zoomLevel).toBe(125);
    expect(saved.listViewColumns).toBe(0);
  });
});

describe('icon theme settings contract', () => {
  it.each(['material', 'classic', 'minimal', 'catppuccin', 'default'] as const)('persists and restores %s independently of the color theme', async (iconTheme) => {
    readConfigFileMock.mockResolvedValue({ ok: false, error: 'not found' });
    const store = await freshStore();
    store.update({ iconTheme, theme: 'light' });
    const restored = await freshStore();
    expect(restored.iconTheme).toBe(iconTheme);
    expect(restored.theme).toBe('light');
  });

  it.each([null, 4, 'missing-pack', {}, ['material']])('rejects malformed icon choice %j', async (iconTheme) => {
    const { normalizeSettingsInput } = await import('$lib/state/settings.svelte');
    expect(normalizeSettingsInput({ iconTheme })).toEqual({});
  });
});

describe("settings writes before settings.json loads (#1986)", () => {
  function deferredRead() {
    let resolve!: (value: unknown) => void;
    readConfigFileMock.mockReturnValue(new Promise((r) => { resolve = r; }));
    return (value: unknown) => resolve(value);
  }
  const userFile = { theme: "my-theme", zoomLevel: 150, showHidden: true };
  async function lastWrite(): Promise<Record<string, unknown>> {
    return (await fileOnDisk())!;
  }

  it("an early write with empty webview storage never overwrites the user's settings.json", async () => {
    // A reinstall cleared localStorage but kept the config dir.
    const finishRead = deferredRead();
    const store = await freshStore();
    const init = store.init();

    store.update({ showSidebar: false });
    expect(mergeConfigQueuedMock).not.toHaveBeenCalled();

    finishRead({ ok: true, data: JSON.stringify(userFile) });
    await init;

    expect(store.theme).toBe("my-theme");
    expect(store.zoomLevel).toBe(150);
    expect(store.showHidden).toBe(true);
    // The pre-load write fills a key the file lacked and is persisted on top of it.
    expect(store.showSidebar).toBe(false);
    expect(await lastWrite()).toMatchObject({ ...userFile, showSidebar: false });
  });

  it("the file wins for keys it holds over writes computed against defaults", async () => {
    const finishRead = deferredRead();
    const store = await freshStore();
    const init = store.init();

    store.setTheme("light");
    store.update({ zoomLevel: 100 });
    finishRead({ ok: true, data: JSON.stringify(userFile) });
    await init;

    expect(store.theme).toBe("my-theme");
    expect(store.zoomLevel).toBe(150);
    // Only the post-load migration stamp may write, and the file keeps its values.
    expect(await lastWrite()).toMatchObject({ theme: "my-theme", zoomLevel: 150 });
  });

  it("with no settings.json the pre-load write is persisted", async () => {
    const finishRead = deferredRead();
    const store = await freshStore();
    const init = store.init();

    store.update({ showHidden: true });
    finishRead({ ok: false, error: "not found" });
    await init;

    expect(store.showHidden).toBe(true);
    expect(await lastWrite()).toMatchObject({ showHidden: true });
  });

  it("a failed load still lets later writes reach settings.json", async () => {
    readConfigFileMock.mockRejectedValue(new Error("ipc down"));
    const store = await freshStore();

    await expect(store.init()).rejects.toThrow("ipc down");
    store.update({ showHidden: true });

    expect(await lastWrite()).toMatchObject({ showHidden: true });
  });
});
