import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { startWindowSession } from "$lib/state/window-session";
import { createForegroundGate, type ForegroundGate } from "$lib/state/page-foreground";
import { fileViewRegistry } from "$lib/plugins/file-view-registry.svelte";

const f = vi.hoisted(() => ({
  settings: vi.fn<() => Promise<void>>(), initTabs: vi.fn(() => ({})), view: vi.fn(),
  commands: vi.fn(), spawn: vi.fn(async () => {}), plugins: vi.fn(async () => {}), disposePlugins: vi.fn(async () => {}),
  title: vi.fn(), stopTitle: vi.fn(), nativeClose: vi.fn(), stopNativeClose: vi.fn(),
  setupDrop: vi.fn(), cleanupDrop: vi.fn(), setupWatch: vi.fn(), cleanupWatch: vi.fn(),
  setupLifecycle: vi.fn(), cleanupLifecycle: vi.fn(), stopKeyboard: vi.fn(),
  config: vi.fn(), stopConfig: vi.fn(), transfer: vi.fn(), stopTransfer: vi.fn(),
  syncSize: vi.fn(), nativeSession: vi.fn(async () => "session"),
  recoveryStart: vi.fn(async () => {}), recoveryDispose: vi.fn(async () => {}),
  gate: null as unknown as ForegroundGate,
  activeExplorer: null as unknown as { currentPath: string; setViewMode: (mode: string) => void },
  mode: "off", warmEnabled: true, paneBlocked: false,
}));
vi.mock("$lib/state/file-recovery-session.svelte", () => ({ createFileRecoverySession: () => ({ start: f.recoveryStart, dispose: f.recoveryDispose }) }));
vi.mock("$lib/api/common", () => ({ isTauri: () => true }));
vi.mock("$lib/api/native-resource-session", () => ({
  getNativeResourceSession: f.nativeSession,
}));
vi.mock("$lib/api/e2e-hooks", () => ({ E2E_WARM_WINDOW_PRIMING_DISABLED: false, loadE2EHooks: () => null }));
vi.mock("$lib/state/theme.svelte", () => ({ themeStore: { initTheme: async () => {}, syncFromSettings() {} } }));
vi.mock("$lib/state/settings.svelte", () => ({ settingsStore: { init: f.settings, get warmWindow() { return f.warmEnabled; } } }));
vi.mock("$lib/plugins/registry.svelte", () => ({ pluginRegistry: { initPlugins: f.plugins, dispose: f.disposePlugins } }));
vi.mock("$lib/state/window-tabs.svelte", () => ({ windowTabsManager: { init: f.initTabs, observeNativeClose: f.nativeClose,
  activePaneId: "launch-pane", getActiveExplorer: () => f.activeExplorer } }));
vi.mock("$lib/state/window-title.svelte", () => ({ startWindowTitleSync: f.title }));
vi.mock("$lib/state/warm-window", () => ({ warmMode: () => f.mode, spawnWarmWindow: f.spawn,
  runWarmWindow: () => ({ ready: Promise.resolve(true), dispose() {} }) }));
// The page's one foreground notion; each test decides whether it starts open.
vi.mock("$lib/state/page-foreground", async (actual) => ({
  ...await actual<typeof import("$lib/state/page-foreground")>(), get pageForeground() { return f.gate; },
}));
vi.mock("$lib/state/bookmarks.svelte", () => ({ bookmarksStore: { init: async () => {} } }));
vi.mock("$lib/state/folder-views.svelte", () => ({ folderViewsStore: { init: async () => {} } }));
vi.mock("$lib/state/manual-hidden.svelte", () => ({ manualHiddenStore: { init: async () => {} } }));
vi.mock("$lib/state/git-status.svelte", () => ({ gitStatusStore: { initWatcherListener: async () => {} } }));
vi.mock("$lib/state/tab-transfer", () => ({ initTabTransferListener: f.transfer }));
vi.mock("$lib/state/config-watch", () => ({ startConfigWatch: f.config }));
vi.mock("$lib/state/command-definitions", () => ({ registerAllCommands: f.commands }));
vi.mock("$lib/state/window-keyboard", () => ({ startWindowKeyboard: () => f.stopKeyboard }));
vi.mock("$lib/state/keybindings.svelte", () => ({ keybindingsStore: { init: async () => true } }));
vi.mock("$lib/state/commands.svelte", () => ({ getCommand() {}, executeCommand() {}, refreshCommandHistory: async () => {} }));
vi.mock("$lib/state/dialogs.svelte", () => ({ dialogStore: { isPaneBlocked: () => f.paneBlocked } }));
vi.mock("$lib/state/terminal.svelte", () => ({ terminalPanelStore: {} }));
vi.mock("$lib/state/window-size.svelte", () => ({ windowSizeStore: { sync: f.syncSize } }));
vi.mock("$lib/state/startup-timing", () => ({ markStartup() {} }));
vi.mock("$lib/composables/use-native-drop-handler", () => ({ useNativeDropHandler: () => ({ setup: f.setupDrop, cleanup: f.cleanupDrop }) }));
vi.mock("$lib/composables/use-file-watchers", () => ({ useFileWatchers: () => ({ setup: f.setupWatch, cleanup: f.cleanupWatch }) }));
vi.mock("$lib/composables/use-window-lifecycle", () => ({ useWindowLifecycle: () => ({ setup: f.setupLifecycle, cleanup: f.cleanupLifecycle }) }));

let resolveSettings: () => void;
let host: EventTarget;
const options = () => ({ picker: false, homePath: "/home/me", settingsReady: vi.fn(), commandsReady: vi.fn() });
beforeEach(() => {
  vi.useFakeTimers(); vi.clearAllMocks();
  f.mode = "off"; f.warmEnabled = true; f.paneBlocked = false; f.gate = createForegroundGate(true);
  f.activeExplorer = { currentPath: "/work", setViewMode: f.view };
  f.settings.mockImplementation(() => new Promise(resolve => { resolveSettings = resolve; }));
  f.title.mockReturnValue(f.stopTitle); f.nativeClose.mockReturnValue(f.stopNativeClose);
  f.config.mockReturnValue(f.stopConfig); f.transfer.mockReturnValue(f.stopTransfer);
  f.setupWatch.mockReset(); f.cleanupDrop.mockReset();
  f.nativeSession.mockResolvedValue("session");
  fileViewRegistry.clear();
  host = Object.assign(new EventTarget(), { location: { search: "?path=%2Fchild&viewMode=tiles" } });
  vi.stubGlobal("window", host);
});
afterEach(() => { vi.useRealTimers(); vi.unstubAllGlobals(); });

describe("page session ownership", () => {
  it("declares plugin discovery before initial tabs while settings are unresolved, and retires it immediately", () => {
    const answers: unknown[] = [];
    f.initTabs.mockImplementationOnce(() => {
      answers.push(fileViewRegistry.presentation("trace.view", "/child", 0));
      return {};
    });
    const session = startWindowSession(options());
    expect(answers).toEqual([{ kind: "hold" }]);
    expect(f.plugins).not.toHaveBeenCalled();
    session.dispose();
    expect(fileViewRegistry.presentation("trace.view", "/child", 0)).toEqual({ kind: "builtin" });
  });

  it("retires discovery even if plugin activation never settles", async () => {
    f.plugins.mockImplementationOnce(() => new Promise(() => {}));
    const session = startWindowSession(options());
    resolveSettings(); await Promise.resolve();
    expect(f.plugins).toHaveBeenCalledOnce();
    expect(f.plugins.mock.calls[0]).toEqual([expect.any(Function)]);
    expect(fileViewRegistry.presentation("trace.view", "/child", 0)).toEqual({ kind: "hold" });
    session.dispose();
    expect(fileViewRegistry.presentation("trace.view", "/child", 0)).toEqual({ kind: "builtin" });
  });

  it("releases discovery after successful startup without retiring the session", async () => {
    const session = startWindowSession(options());
    resolveSettings(); await vi.advanceTimersByTimeAsync(0);
    expect(fileViewRegistry.presentation("trace.view", "/child", 0)).toEqual({ kind: "builtin" });
    session.dispose();
  });

  it("does not steal launch focus from a pane dialog that opened before readiness", async () => {
    Object.assign(host, { location: { search: "?path=/child&focusAddressBar=1" } });
    const focus = vi.fn(); host.addEventListener("explorer:focus-address-bar", focus);
    const session = startWindowSession(options());
    f.paneBlocked = true; session.markCoreReady();
    await vi.advanceTimersByTimeAsync(0);
    expect(focus).not.toHaveBeenCalled(); session.dispose();
  });
  it("retains the new-window address request until readiness, then delivers it once", async () => {
    Object.assign(host, { location: { search: "?path=/child&focusAddressBar=1" } });
    const focus = vi.fn();
    const session = startWindowSession(options());
    await vi.advanceTimersByTimeAsync(5000);
    // Settings may remount the navigation bar before initial loading finishes.
    host.addEventListener("explorer:focus-address-bar", focus);
    expect(focus).not.toHaveBeenCalled();
    session.markCoreReady();
    await vi.advanceTimersByTimeAsync(0);
    expect(focus).toHaveBeenCalledOnce();
    session.markCoreReady();
    await vi.advanceTimersByTimeAsync(5000);
    expect(focus).toHaveBeenCalledOnce();
    session.dispose();
  });

  it.each(["?path=/child", "?path=/child&focusAddressBar=1&rendererRecovery=1"])(
    "does not request launch focus for %s", async (search) => {
      Object.assign(host, { location: { search } });
      const focus = vi.fn();
      host.addEventListener("explorer:focus-address-bar", focus);
      const session = startWindowSession(options());
      session.markCoreReady();
      await vi.advanceTimersByTimeAsync(0);
      expect(focus).not.toHaveBeenCalled();
      session.dispose();
    },
  );

  it("retires an undelivered address request with the page session", async () => {
    Object.assign(host, { location: { search: "?path=/child&focusAddressBar=1" } });
    const focus = vi.fn();
    host.addEventListener("explorer:focus-address-bar", focus);
    const session = startWindowSession(options());
    session.markCoreReady();
    session.dispose();
    await vi.advanceTimersByTimeAsync(0);
    expect(focus).not.toHaveBeenCalled();
  });

  it.each(["keydown", "pointerdown", "blur"])("cancels launch focus after a newer %s interaction", async (event) => {
    Object.assign(host, { location: { search: "?path=/child&focusAddressBar=1" } });
    const focus = vi.fn();
    host.addEventListener("explorer:focus-address-bar", focus);
    const session = startWindowSession(options());
    host.dispatchEvent(new Event(event));
    session.markCoreReady();
    await vi.advanceTimersByTimeAsync(0);
    expect(focus).not.toHaveBeenCalled();
    session.dispose();
  });

  it("does not redirect launch focus to another explorer before delivery", async () => {
    Object.assign(host, { location: { search: "?path=/child&focusAddressBar=1" } });
    const focus = vi.fn();
    host.addEventListener("explorer:focus-address-bar", focus);
    const session = startWindowSession(options());
    session.markCoreReady();
    f.activeExplorer = { currentPath: "/other", setViewMode: f.view };
    await vi.advanceTimersByTimeAsync(0);
    expect(focus).not.toHaveBeenCalled();
    session.dispose();
  });

  it("starts requested navigation synchronously without waiting for settings or plugins", async () => {
    const callbacks = options();
    const session = startWindowSession(callbacks);
    expect(f.setupWatch.mock.invocationCallOrder[0]).toBeLessThan(
      f.initTabs.mock.invocationCallOrder[0],
    );
    expect(f.initTabs).toHaveBeenCalledWith("/child", true, undefined);
    expect(f.view).toHaveBeenCalledWith("tiles");
    expect(callbacks.settingsReady).not.toHaveBeenCalled();
    expect(f.plugins).not.toHaveBeenCalled();
    await Promise.resolve();
    expect(callbacks.commandsReady).toHaveBeenCalledOnce();
    session.dispose();
    resolveSettings();
    await Promise.resolve();
    expect(f.plugins).not.toHaveBeenCalled();
  });

  it("retires queued command registration and readiness publication on teardown", async () => {
    const callbacks = options();
    const session = startWindowSession(callbacks);
    session.dispose();
    await Promise.resolve();
    expect(f.commands).not.toHaveBeenCalled();
    expect(callbacks.commandsReady).not.toHaveBeenCalled();
  });

  it("observes the initial listing and retires that observer with the session", () => {
    const observed: string[] = [];
    let receiveListing: ((path: string) => void) | undefined;
    f.initTabs.mockImplementationOnce(() => { receiveListing?.("/requested"); return {}; });
    const session = startWindowSession({ ...options(), beforeInitialListing(signal) {
      receiveListing = (path) => observed.push(path);
      signal.addEventListener("abort", () => { receiveListing = undefined; }, { once: true });
    } });
    expect(observed).toEqual(["/requested"]);
    session.dispose();
    receiveListing?.("/retired");
    expect(observed).toEqual(["/requested"]);
  });

  it("does not prime optional windows before the foreground reports core readiness", async () => {
    const session = startWindowSession(options());
    await vi.advanceTimersByTimeAsync(5000);
    expect(f.spawn).not.toHaveBeenCalled();
    expect(f.nativeSession).not.toHaveBeenCalled();
    resolveSettings();
    await Promise.resolve();
    session.markCoreReady();
    session.markCoreReady();
    await Promise.resolve();
    expect(f.nativeSession).toHaveBeenCalledOnce();
    await vi.advanceTimersByTimeAsync(1500);
    expect(f.spawn).toHaveBeenCalledOnce();
    session.dispose();
  });

  it("cancels a pending warm prime and every acquired page listener", async () => {
    const session = startWindowSession(options());
    session.markCoreReady();
    session.dispose(); session.dispose(); session.markCoreReady();
    host.dispatchEvent(new Event("resize"));
    await vi.advanceTimersByTimeAsync(5000);
    expect(f.spawn).not.toHaveBeenCalled();
    expect(f.syncSize).toHaveBeenCalledOnce();
    for (const stop of [f.stopTitle, f.stopNativeClose, f.cleanupDrop, f.cleanupWatch,
      f.cleanupLifecycle, f.stopKeyboard, f.stopTransfer, f.stopConfig]) expect(stop).toHaveBeenCalledOnce();
  });

  it("rolls back earlier services when a later setup fails, even if cleanup also fails", async () => {
    f.setupWatch.mockImplementation(() => { throw new Error("watch setup"); });
    f.cleanupDrop.mockImplementation(() => { throw new Error("drop cleanup"); });
    const logged = vi.spyOn(console, "error").mockImplementation(() => {});
    expect(() => startWindowSession(options())).toThrow("watch setup");
    expect(f.cleanupWatch).toHaveBeenCalledOnce();
    expect(f.initTabs).not.toHaveBeenCalled();
    expect(f.stopTitle).not.toHaveBeenCalled();
    expect(f.stopNativeClose).toHaveBeenCalledOnce();
    resolveSettings();
    await vi.advanceTimersByTimeAsync(5000);
    expect(f.plugins).not.toHaveBeenCalled();
    expect(f.spawn).not.toHaveBeenCalled();
    logged.mockRestore();
  });

  it.each(["park", "measure", "disabled"])("never primes another window for %s sessions", async (mode) => {
    f.mode = mode === "disabled" ? "off" : mode;
    f.warmEnabled = mode !== "disabled";
    const session = startWindowSession(options());
    resolveSettings(); await Promise.resolve();
    session.markCoreReady();
    await vi.advanceTimersByTimeAsync(5000);
    expect(f.spawn).not.toHaveBeenCalled();
    session.dispose();
  });

  it("keeps picker sessions free of explorer services and plugin activation", async () => {
    const session = startWindowSession({ ...options(), picker: true });
    resolveSettings(); await Promise.resolve();
    session.markCoreReady();
    await vi.advanceTimersByTimeAsync(5000);
    expect(f.initTabs).not.toHaveBeenCalled();
    expect(f.setupWatch).not.toHaveBeenCalled();
    expect(f.commands).not.toHaveBeenCalled();
    expect(f.plugins).not.toHaveBeenCalled();
    expect(f.spawn).not.toHaveBeenCalled();
    expect(f.nativeSession).not.toHaveBeenCalled();
    expect(f.recoveryStart).not.toHaveBeenCalled();
    session.dispose();
  });
});


it("starts recovery only on foreground readiness and retires it with the session", async () => {
  const session = startWindowSession(options());
  await vi.advanceTimersByTimeAsync(5000);
  expect(f.recoveryStart).not.toHaveBeenCalled();
  session.markCoreReady();
  expect(f.recoveryStart).toHaveBeenCalledOnce();
  session.dispose();
  expect(f.recoveryDispose).toHaveBeenCalledOnce();
  session.markBackgroundReady();
  expect(f.recoveryStart).toHaveBeenCalledOnce();
});

it("permits recovery after an initial listing error without priming a warm window", async () => {
  const session = startWindowSession(options());
  session.markBackgroundReady();
  expect(f.recoveryStart).toHaveBeenCalledOnce();
  await vi.advanceTimersByTimeAsync(5000);
  expect(f.spawn).not.toHaveBeenCalled();
  session.dispose();
});

it.each(["park", "measure"])("waits for the %s page to enter the foreground before recovery", async (mode) => {
  f.mode = mode;
  f.gate = createForegroundGate(false);
  const session = startWindowSession(options());
  session.markCoreReady();
  expect(f.recoveryStart).not.toHaveBeenCalled();
  await f.gate.enterForeground();
  expect(f.recoveryStart).toHaveBeenCalledOnce();
  session.dispose();
});

it("never starts recovery for a parked session disposed before activation", async () => {
  f.mode = "park";
  f.gate = createForegroundGate(false);
  const session = startWindowSession(options());
  session.markCoreReady();
  session.dispose();
  await f.gate.enterForeground();
  expect(f.recoveryStart).not.toHaveBeenCalled();
});
