/**
 * Settings saves are per-key merges (#2093).
 *
 * settings.json has other writers (another shell, the user's editor, a sync
 * tool). A save used to write this window's whole settings object, so a key
 * another writer changed since this window last adopted the file was
 * reverted by the next save of any key. The fake below is the platform
 * writer's contract: a merge applies only the sent keys to the file as it is
 * now and refuses a file that is not a JSON object; a whole write replaces
 * the file. A store that wrote whole objects again would fail here.
 */
import { describe, it, expect, vi, beforeEach } from "vitest";
import { mergeConfigText, type ConfigChanges } from "$lib/domain/config-changes";
import { isConfigRead } from "./config-read-through";

/** settings.json's text on the fake disk. */
let disk = "";
const held: Array<() => void> = [];
/** Runs once right after the next read: another writer acting in the gap. */
let afterRead: (() => void) | null = null;
let holdMerges = false;

function onDisk(): Record<string, unknown> {
  return JSON.parse(disk) as Record<string, unknown>;
}

/** Another writer changes settings.json without this window noticing. */
function editOutside(patch: Record<string, unknown>): void {
  disk = JSON.stringify({ ...onDisk(), ...patch }, null, 2);
}

/** The platform merge contract; an empty `disk` is a missing file, as
 *  `read_config_file` reports one. */
function merge(changes: ConfigChanges) {
  const result = mergeConfigText(disk === "" ? null : disk, changes);
  if (!result.ok) return result;
  disk = result.text;
  return { ok: true, data: result.text };
}

vi.mock("$lib/api/config", async (importOriginal) => ({
  ...(await importOriginal<Record<string, unknown>>()),
  readConfigFile: async () => ({ ok: true, data: disk }),
  writeConfigFile: async (_filename: string, data: string) => {
    disk = data;
    return { ok: true, data: undefined };
  },
  mergeConfigFile: (_filename: string, changes: ConfigChanges) => {
    // Stores read through empty merges (#2130); `afterRead` acts right after one.
    const run = () => {
      const result = merge(changes);
      if (isConfigRead(changes)) {
        afterRead?.();
        afterRead = null;
      }
      return result;
    };
    return holdMerges ? new Promise((resolve) => held.push(() => resolve(run()))) : Promise.resolve(run());
  },
}));

async function freshSettings() {
  vi.resetModules();
  const persisted = await import("$lib/state/persisted");
  const { settingsStore } = await import("$lib/state/settings.svelte");
  const settled = () =>
    vi.waitFor(() => expect(persisted.configWriteActivity("settings.json").pending).toBe(false));
  return { settingsStore, settled };
}

beforeEach(() => {
  localStorage.clear();
  disk = JSON.stringify({ theme: "light", showHidden: false, settingsVersion: 999 }, null, 2);
  held.length = 0;
  holdMerges = false;
  afterRead = null;
});

describe("settings saves merge per key (#2093)", () => {
  it("keeps a key another writer changed since this window loaded the file", async () => {
    const { settingsStore, settled } = await freshSettings();
    await settingsStore.init();

    editOutside({ showHidden: true, pluginOnly: "kept" });
    settingsStore.setTheme("nord");
    await settled();

    expect(onDisk()).toMatchObject({ theme: "nord", showHidden: true, pluginOnly: "kept" });
  });

  it("adopts the other writer's key from its own save and reports it", async () => {
    const { settingsStore, settled } = await freshSettings();
    await settingsStore.init();
    const adopted = vi.fn();
    settingsStore.onExternalChange(adopted);

    editOutside({ showHidden: true });
    settingsStore.setTheme("nord");
    await settled();

    await vi.waitFor(() => expect(settingsStore.showHidden).toBe(true));
    expect(settingsStore.theme).toBe("nord");
    expect(adopted).toHaveBeenCalledOnce();
  });

  it("does not let an older write's result revert a newer change", async () => {
    const { settingsStore, settled } = await freshSettings();
    await settingsStore.init();
    holdMerges = true;

    settingsStore.setTheme("nord");
    await vi.waitFor(() => expect(held).toHaveLength(1));
    settingsStore.setTheme("dark");
    held.shift()!();
    // The first merge's text holds "nord"; adopting it must keep "dark".
    await vi.waitFor(() => expect(held).toHaveLength(1));
    expect(settingsStore.theme).toBe("dark");

    held.shift()!();
    await settled();
    expect(settingsStore.theme).toBe("dark");
    expect(onDisk().theme).toBe("dark");
  });

  it("keeps a change pending while the file is corrupt, then writes it once the file is fixed", async () => {
    const { settingsStore, settled } = await freshSettings();
    await settingsStore.init();
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });

    disk = "{ \"theme\": \"light\",";
    settingsStore.setTheme("nord");
    await settled();
    // Refused: the user's broken text is not replaced, and memory keeps the change.
    expect(disk).toBe("{ \"theme\": \"light\",");
    expect(settingsStore.theme).toBe("nord");

    disk = JSON.stringify({ theme: "light", showHidden: true, settingsVersion: 999 });
    expect(await settingsStore.reloadFromDisk()).toBe("external-change");
    expect(settingsStore.theme).toBe("nord");
    // The backoff retry lands the kept change.
    await vi.advanceTimersByTimeAsync(2_000);
    await settled();
    vi.useRealTimers();

    expect(settingsStore.showHidden).toBe(true);
    expect(settingsStore.theme).toBe("nord");
    expect(onDisk()).toMatchObject({ theme: "nord", showHidden: true });
  });

  it("a watcher reload adopts an outside value once this window's write has landed", async () => {
    const { settingsStore, settled } = await freshSettings();
    await settingsStore.init();
    holdMerges = true;

    settingsStore.setTheme("nord");
    await vi.waitFor(() => expect(held).toHaveLength(1));
    held.shift()!();
    await settled();
    holdMerges = false;

    editOutside({ showHidden: true, theme: "light" });
    expect(await settingsStore.reloadFromDisk()).toBe("external-change");
    // The outside theme wins now: this window's write had landed.
    expect(settingsStore.theme).toBe("light");
    expect(settingsStore.showHidden).toBe(true);
  });

  it("never writes the whole settings object", async () => {
    const { settingsStore, settled } = await freshSettings();
    await settingsStore.init();
    const before = onDisk();

    settingsStore.toggleSidebar();
    await settled();

    const keysWritten = Object.keys(onDisk()).filter((key) => !(key in before));
    expect(keysWritten).toEqual(["showSidebar"]);
  });

  it("reset writes every default, including a key another writer changed unseen", async () => {
    const { settingsStore, settled } = await freshSettings();
    await settingsStore.init();

    editOutside({ showHidden: true });
    settingsStore.reset();
    await settled();

    expect(onDisk().showHidden).toBe(false);
  });

  it("promoting the cache never overwrites a settings.json another writer just created", async () => {
    localStorage.setItem("explorer-settings", JSON.stringify({ theme: "nord", zoomLevel: 130 }));
    disk = "";
    afterRead = () => { disk = JSON.stringify({ theme: "light" }); };
    const { settingsStore, settled } = await freshSettings();

    await settingsStore.init();
    await settled();

    expect(onDisk()).toMatchObject({ theme: "light", zoomLevel: 130 });
    // The merged file comes back and is adopted.
    await vi.waitFor(() => expect(settingsStore.theme).toBe("light"));
  });

  it("adopting the promoted cache's write does not run the migration it defers to the next launch", async () => {
    // A legacy cache (no stamp) is promoted with stamp 0 so the NEXT launch
    // migrates it; the merge's returned text must not apply v1's reset of
    // tabTitleGitRoot in memory now (e2e/tab-title-git-root.spec.ts).
    localStorage.setItem("explorer-settings", JSON.stringify({ tabTitleGitRoot: false }));
    disk = "";
    const { settingsStore, settled } = await freshSettings();

    await settingsStore.init();
    await settled();
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(onDisk()).toMatchObject({ tabTitleGitRoot: false, settingsVersion: 0 });
    expect(settingsStore.tabTitleGitRoot).toBe(false);
    // Nor does the watcher's echo of that write: reloads never migrate (#2130).
    await settingsStore.reloadFromDisk();
    expect(settingsStore.tabTitleGitRoot).toBe(false);
  });

  it("leaves a corrupt settings.json alone at startup and keeps the cache in memory", async () => {
    localStorage.setItem("explorer-settings", JSON.stringify({ theme: "nord" }));
    disk = "{ \"theme\": ";
    const { settingsStore, settled } = await freshSettings();

    await settingsStore.init();
    await settled();

    expect(disk).toBe("{ \"theme\": ");
    expect(settingsStore.theme).toBe("nord");
  });

  it("reads a settings.json saved with a UTF-8 BOM", async () => {
    disk = "\uFEFF" + JSON.stringify({ theme: "nord", settingsVersion: 999 });
    const { settingsStore } = await freshSettings();

    await settingsStore.init();

    expect(settingsStore.theme).toBe("nord");
  });

  // #2122 review: per-key writes left a fresh install without its migration
  // stamp, so the next launch re-ran every migration over the user's choices.
  it("a first-launch choice survives a relaunch", async () => {
    disk = "";
    const first = await freshSettings();
    await first.settingsStore.init();
    first.settingsStore.update({ tabTitleGitRoot: false });
    await first.settled();

    const second = await freshSettings();
    await second.settingsStore.init();
    await second.settled();

    expect(second.settingsStore.tabTitleGitRoot).toBe(false);
  });

  it("a settings.json deleted while running comes back whole on the next change", async () => {
    disk = JSON.stringify({ theme: "nord", showHidden: true, zoomLevel: 130, settingsVersion: 999 });
    const { settingsStore, settled } = await freshSettings();
    await settingsStore.init();
    const adopted = vi.fn();
    settingsStore.onExternalChange(adopted);

    disk = "";
    expect(await settingsStore.reloadFromDisk()).toBe("unusable");
    settingsStore.toggleSidebar();
    await settled();

    expect(onDisk()).toMatchObject({ theme: "nord", showHidden: true, zoomLevel: 130, showSidebar: false });
    expect(settingsStore.theme).toBe("nord");
    expect(settingsStore.zoomLevel).toBe(130);
    expect(adopted).not.toHaveBeenCalled();
  });

  it("retries a failed write without waiting for another change", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    try {
      const { settingsStore } = await freshSettings();
      await settingsStore.init();
      const good = disk;
      disk = "{ broken";
      settingsStore.setTheme("nord");
      await vi.advanceTimersByTimeAsync(10);
      expect(disk).toBe("{ broken");

      // Fixed by something that raises no watcher event this window sees.
      disk = good;
      await vi.advanceTimersByTimeAsync(60_000);
      expect(onDisk().theme).toBe("nord");
    } finally {
      vi.useRealTimers();
    }
  });

  it("a migration writes the migrated keys and fills defaults without overwriting", async () => {
    // A stamp-1 file from before layout themes: the v2 migration derives the
    // layout; keys the file lacks are filled, never set over a concurrent edit.
    disk = JSON.stringify({ floatingIslands: true, settingsVersion: 1 });
    afterRead = () => { disk = JSON.stringify({ floatingIslands: true, settingsVersion: 1, zoomLevel: 140 }); };
    const { settingsStore, settled } = await freshSettings();

    await settingsStore.init();
    await settled();

    expect(onDisk()).toMatchObject({ layoutTheme: "floating-islands", zoomLevel: 140 });
    expect(onDisk().settingsVersion).toBeGreaterThan(1);
  });
});
