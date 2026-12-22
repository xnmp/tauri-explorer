/**
 * An open Windows window follows the Translucency setting (#1923). The native
 * window changes before the page restyles, so the two never disagree.
 */
import { afterEach, describe, expect, it, vi } from "vitest";

type Material = "vibrancy" | "acrylic" | "mica" | null;
const OPAQUE = [30, 30, 32, 255] as const;

async function openWindow(options: {
  available: Material;
  built: Material | undefined;
  setting: boolean;
  native?: (translucent: boolean) => Promise<void>;
}) {
  vi.resetModules();
  // After the reset: the module under test gets this same Svelte instance.
  const { flushSync } = await import("svelte");
  const { SvelteMap } = await import("svelte/reactivity");
  const values = new SvelteMap<string, unknown>([["translucency", options.setting]]);
  /** The page's material each time its background was read. */
  const backgrounds: Material[] = [];
  const native = vi.fn(options.native ?? (async () => {}));
  vi.stubGlobal("window", {
    location: { search: "" },
    __TRANSLUCENCY_MATERIAL__: options.available,
    __WINDOW_MATERIAL__: options.built,
  });
  vi.doMock("$lib/state/settings.svelte", () => ({
    settingsStore: { get translucency() { return values.get("translucency"); } },
  }));
  vi.doMock("$lib/state/opaque-background", () => ({ saveOpaqueBackground: () => { backgrounds.push(module.windowMaterial()); return OPAQUE; } }));
  vi.doMock("$lib/api/system", () => ({ setWindowTranslucent: native }));
  vi.doMock("$lib/api/frontend-log", () => ({ logFrontendDiagnostic: vi.fn() }));
  const module = await import("$lib/state/window-translucency.svelte");
  module.settleWindowMaterial();
  const stop = module.followMaterialSetting();
  flushSync();
  return {
    material: module.windowMaterial,
    native,
    backgrounds,
    stop,
    set(on: boolean) { values.set("translucency", on); flushSync(); },
  };
}

afterEach(() => {
  vi.unstubAllGlobals();
  vi.resetModules();
  for (const path of ["settings.svelte", "opaque-background"]) vi.doUnmock(`$lib/state/${path}`);
  vi.doUnmock("$lib/api/system");
  vi.doUnmock("$lib/api/frontend-log");
});

describe("an open Windows window", () => {
  it.each(["acrylic", "mica"] as const)("gains and loses %s with the setting", async (available) => {
    const w = await openWindow({ available, built: null, setting: false });
    expect(w.native).not.toHaveBeenCalled();
    w.set(true);
    await vi.waitFor(() => expect(w.material()).toBe(available));
    w.set(false);
    await vi.waitFor(() => expect(w.material()).toBeNull());
    await vi.waitFor(() => expect(w.native.mock.calls).toEqual([[true, null], [false, OPAQUE]]));
    // The colour sent back is read from the page once it is opaque again.
    expect(w.backgrounds).toEqual([null]);
    w.stop();
  });

  it("turns its page translucent only once the native window has changed", async () => {
    let finish = () => {};
    const w = await openWindow({
      available: "acrylic", built: null, setting: false,
      native: () => new Promise((resolve) => { finish = resolve; }),
    });
    w.set(true);
    await vi.waitFor(() => expect(w.native).toHaveBeenCalledOnce());
    expect(w.material()).toBeNull();
    finish();
    await vi.waitFor(() => expect(w.material()).toBe("acrylic"));
    w.stop();
  });

  it("ends on the last choice when toggled again during a change", async () => {
    const finish: (() => void)[] = [];
    const w = await openWindow({
      available: "acrylic", built: null, setting: false,
      native: () => new Promise((resolve) => { finish.push(resolve); }),
    });
    w.set(true);
    w.set(false);
    expect(finish).toHaveLength(1);
    finish[0]();
    await vi.waitFor(() => expect(finish).toHaveLength(2));
    finish[1]();
    await vi.waitFor(() => expect(w.material()).toBeNull());
    expect(w.native.mock.calls.map(([on]) => on)).toEqual([true, false]);
    w.stop();
  });

  it("keeps its page as it was when Windows refuses, and tries again on the next change", async () => {
    let refuse = true;
    const w = await openWindow({
      available: "acrylic", built: null, setting: false,
      native: async () => { if (refuse) throw new Error("refused"); },
    });
    w.set(true);
    await vi.waitFor(() => expect(w.native).toHaveBeenCalledOnce());
    await Promise.resolve();
    expect(w.material()).toBeNull();
    refuse = false;
    w.set(false);
    w.set(true);
    await vi.waitFor(() => expect(w.material()).toBe("acrylic"));
    w.stop();
  });

  it("catches up on boot when the setting changed after it was built", async () => {
    const w = await openWindow({ available: "acrylic", built: "acrylic", setting: false });
    await vi.waitFor(() => expect(w.material()).toBeNull());
    await vi.waitFor(() => expect(w.native.mock.calls).toEqual([[false, OPAQUE]]));
    w.stop();
  });

  it("starts opaque when its creator named no material, as the file picker's does not", async () => {
    let finish = () => {};
    const w = await openWindow({
      available: "acrylic", built: undefined, setting: true,
      native: () => new Promise((resolve) => { finish = resolve; }),
    });
    await vi.waitFor(() => expect(w.native).toHaveBeenCalledOnce());
    expect(w.material()).toBeNull();
    finish();
    await vi.waitFor(() => expect(w.material()).toBe("acrylic"));
    w.stop();
  });

  it("stops following when its session ends", async () => {
    const w = await openWindow({ available: "acrylic", built: null, setting: false });
    w.stop();
    w.set(true);
    await Promise.resolve();
    expect(w.native).not.toHaveBeenCalled();
  });
});

it.each([["vibrancy", "vibrancy"], [null, null]] as const)(
  "a window on a platform offering %s keeps what it was built with",
  async (available, built) => {
    const w = await openWindow({ available, built, setting: true });
    w.set(false);
    await Promise.resolve();
    expect(w.material()).toBe(built);
    expect(w.native).not.toHaveBeenCalled();
  },
);
