/** Page-session composition. Window stores retain their own data lifetimes;
 * this owner acquires and retires the page's subscriptions and delayed work. */
import { isTauri } from "$lib/api/common";
import { tick } from "svelte";
import { getNativeResourceSession } from "$lib/api/native-resource-session";
import { E2E_WARM_WINDOW_PRIMING_DISABLED, loadE2EHooks } from "$lib/api/e2e-hooks";
import { launchRequest, planWindowLaunch } from "$lib/domain/window-launch-plan";
import { useNativeDropHandler } from "$lib/composables/use-native-drop-handler";
import { useFileWatchers } from "$lib/composables/use-file-watchers";
import { useWindowLifecycle } from "$lib/composables/use-window-lifecycle";
import { themeStore } from "./theme.svelte";
import { layoutStore } from "./layout.svelte";
import { settingsStore } from "./settings.svelte";
import { pluginRegistry } from "$lib/plugins/registry.svelte";
import { startWindowStartup } from "./window-startup";
import { windowTabsManager } from "./window-tabs.svelte";
import { startWindowTitleSync } from "./window-title.svelte";
import { followMaterialSetting, settleWindowMaterial } from "./window-translucency.svelte";
import { warmMode, runWarmWindow, spawnWarmWindow } from "./warm-window";
import { pageForeground } from "./page-foreground";
import { bookmarksStore } from "./bookmarks.svelte";
import { folderViewsStore } from "./folder-views.svelte";
import { manualHiddenStore } from "./manual-hidden.svelte";
import { gitStatusStore } from "./git-status.svelte";
import { initTabTransferListener } from "./tab-transfer";
import { startConfigWatch } from "./config-watch";
import { registerAllCommands } from "./command-definitions";
import { startWindowKeyboard } from "./window-keyboard";
import { keybindingsStore } from "./keybindings.svelte";
import { getCommand, executeCommand, refreshCommandHistory } from "./commands.svelte";
import { dialogStore } from "./dialogs.svelte";
import { windowSizeStore } from "./window-size.svelte";
import { createFileRecoverySession } from "./file-recovery-session.svelte";
import { markStartup } from "./startup-timing";
import { startNativeLaunchReceiver } from "./native-launch";
import { createDeferredFocusRequest } from "./deferred-focus";
import { fileViewRegistry } from "$lib/plugins/file-view-registry.svelte";

export interface WindowSessionOptions {
  picker: boolean;
  homePath?: string;
  settingsReady(): void;
  commandsReady(): void;
  /** Optional observer installed before the first listing, with this session's lifetime. */
  beforeInitialListing?(signal: AbortSignal): void;
}

export function startWindowSession(options: WindowSessionOptions) {
  const lifetime = new AbortController();
  const stops: Array<() => void> = [];
  const recovery = options.picker ? null : createFileRecoverySession();
  let warmPrimeTimer: ReturnType<typeof setTimeout> | undefined;
  const reportError = (error: unknown) => console.error("Window session failed:", error);
  const dispose = () => {
    if (lifetime.signal.aborted) return;
    lifetime.abort();
    clearTimeout(warmPrimeTimer);
    for (const stop of stops.reverse()) {
      try { stop(); } catch (error) { reportError(error); }
    }
    stops.length = 0;
  };

  try {
    markStartup("mount");
    void themeStore.initTheme().catch(reportError);
    stops.push(layoutStore.start());
    // Own discovery before settings IO and tab initialization. A restored
    // plugin choice may reach first paint before initPlugins even starts.
    const finishPluginDiscovery = !options.picker && isTauri()
      ? fileViewRegistry.beginLoading() : () => {};
    stops.push(finishPluginDiscovery);
    const startup = startWindowStartup({
      loadSettings: () => settingsStore.init(),
      synchronizeTheme: () => themeStore.syncFromSettings(),
      publishSettingsReady: () => {
        // The native window was built with these settings (#1757). An
        // open Windows window then keeps up with them (#1923).
        settleWindowMaterial();
        stops.push(followMaterialSetting());
        markStartup("settings-ready");
        options.settingsReady();
      },
      initializePlugins: () => options.picker ? Promise.resolve() : pluginRegistry.initPlugins(finishPluginDiscovery),
      disposePlugins: () => options.picker ? Promise.resolve() : pluginRegistry.dispose(),
    });
    stops.push(() => { void startup.dispose().catch(reportError); });
    void startup.ready.finally(finishPluginDiscovery).catch(reportError);
    if (options.picker) {
      void bookmarksStore.init().catch(reportError);
      void manualHiddenStore.init().catch(reportError);
      void keybindingsStore.init().catch(reportError);
      return { dispose, recovery, markCoreReady() {}, markBackgroundReady() {} };
    }
    stops.push(() => { void recovery?.dispose().catch(reportError); });

    if (isTauri()) stops.push(windowTabsManager.observeNativeClose());
    const mode = warmMode();
    let backgroundReady = false;
    const startRecovery = () => {
      if (backgroundReady && pageForeground.isForeground && !lifetime.signal.aborted) void recovery?.start();
    };
    const markBackgroundReady = () => { backgroundReady = true; startRecovery(); };
    stops.push(pageForeground.whenForeground(startRecovery));
    const warmWindow = mode !== "off" ? runWarmWindow(mode === "measure") : null;
    if (warmWindow) stops.push(() => warmWindow.dispose());

    const plan = planWindowLaunch(window.location.search,
      (window as Window & { __LAUNCH_DATA__?: unknown }).__LAUNCH_DATA__, options.homePath);
    const watchers = useFileWatchers({ getAllExplorers: () => windowTabsManager.getAllExplorers() });
    stops.push(() => watchers.cleanup());
    watchers.setup();
    options.beforeInitialListing?.(lifetime.signal);
    const tab = windowTabsManager.init(plan.initialPath, plan.skipRestore, plan.overridePath);
    const initialExplorer = windowTabsManager.getActiveExplorer();
    const launchFocus = launchRequest(window.location.search, "focusAddressBar") === "1"
      ? createDeferredFocusRequest(window, () => !dialogStore.isPaneBlocked(windowTabsManager.activePaneId)
        && windowTabsManager.getActiveExplorer() === initialExplorer)
      : null;
    if (launchFocus) stops.push(launchFocus.cancel);
    stops.push(startWindowTitleSync(() => windowTabsManager.getActiveExplorer()?.currentPath, plan.homePath));
    if (plan.viewMode && tab) {
      // A requested built-in mode also leaves any plugin file view.
      const explorer = windowTabsManager.getActiveExplorer();
      explorer?.setViewMode(plan.viewMode);
      explorer?.setFileView?.(null);
    }

    void bookmarksStore.init().catch(reportError);
    void folderViewsStore.init().catch(reportError);
    void manualHiddenStore.init().catch(reportError);
    void keybindingsStore.init().catch(reportError);
    // Ranked before the palette's first open (#2178); failures stay optional.
    void refreshCommandHistory();
    void gitStatusStore.initWatcherListener().catch(reportError);
    stops.push(initTabTransferListener());
    stops.push(startNativeLaunchReceiver());
    stops.push(startConfigWatch());

    // Null in builds without hooks. A retired session cannot install late hooks.
    void loadE2EHooks()?.then(({ startWindowSessionProbe }) => {
      startWindowSessionProbe(lifetime.signal, warmWindow?.ready);
    }).catch(reportError);

    queueMicrotask(() => {
      if (lifetime.signal.aborted) return;
      registerAllCommands();
      markStartup("commands-ready");
      options.commandsReady();
    });
    let coreReady = false;
    const markCoreReady = () => {
      if (coreReady || lifetime.signal.aborted) return;
      coreReady = true;
      markBackgroundReady();
      // Settings can remount the pane while initial navigation is loading.
      // Retain the launch request here until the page reports both ready;
      // tab remounts never read or replay the window's launch URL.
      if (launchFocus) {
        void tick().then(() => {
          if (!lifetime.signal.aborted && launchFocus.consume()) {
            window.dispatchEvent(new Event("explorer:focus-address-bar"));
          }
        });
      }
      // Ordinary directory panes already acknowledged this session. Virtual-
      // only windows also participate in shared history, without adding work
      // to the configured foreground-readiness path or acquiring a watcher.
      if (isTauri()) void getNativeResourceSession().catch(reportError);
      // The page reports configured commands + a loaded listing after its
      // paint opportunity. Optional warming cannot compete with that work.
      if (mode === "off" && !E2E_WARM_WINDOW_PRIMING_DISABLED) {
        warmPrimeTimer = setTimeout(() => {
          if (settingsStore.warmWindow) void spawnWarmWindow().catch(reportError);
        }, 1500);
      }
    };

    const getActiveExplorer = () => windowTabsManager.getActiveExplorer();
    const nativeDrop = useNativeDropHandler({ getActiveExplorer, refreshAllPanes: () => windowTabsManager.refreshAllPanes() });
    const lifecycle = useWindowLifecycle({ getActiveExplorer, saveTabs: () => windowTabsManager.save() });
    for (const service of [nativeDrop, lifecycle]) {
      stops.push(() => service.cleanup());
      service.setup();
    }
    stops.push(startWindowKeyboard(window, {
      bindings: keybindingsStore, getCommand, executeCommand, dialogs: dialogStore,
      toggleDualPane: () => windowTabsManager.toggleDualPane(), getActiveExplorer,
      getActivePaneId: () => windowTabsManager.activePaneId,
    }));
    windowSizeStore.sync();
    window.addEventListener("resize", windowSizeStore.sync, { signal: lifetime.signal });
    return { dispose, recovery, markCoreReady, markBackgroundReady };
  } catch (error) {
    dispose();
    throw error;
  }
}
