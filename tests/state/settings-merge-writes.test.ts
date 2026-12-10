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
import { applyConfigChanges, type ConfigChanges } from "$lib/domain/config-changes";

/** settings.json's text on the fake disk. */
let disk = "";
const held: Array<() => void> = [];
let holdMerges = false;

function onDisk(): Record<string, unknown> {
  return JSON.parse(disk) as Record<string, unknown>;
}

/** Another writer changes settings.json without this window noticing. */
function editOutside(patch: Record<string, unknown>): void {
  disk = JSON.stringify({ ...onDisk(), ...patch }, null, 2);
}

function merge(changes: ConfigChanges) {
  let file: unknown = {};
  if (disk.trim() !== "") {
    try {
      file = JSON.parse(disk);
    } catch {
      file = null;
    }
  }
  if (typeof file !== "object" || file === null || Array.isArray(file)) {
    return { ok: false, error: "the file is not a JSON object; not overwriting it" };
  }
  disk = JSON.stringify(applyConfigChanges(file as Record<string, unknown>, changes), null, 2);
  return { ok: true, data: disk };
}

vi.mock("$lib/api/config", async (importOriginal) => ({
  ...(await importOriginal<Record<string, unknown>>()),
  readConfigFile: async () => ({ ok: true, data: disk }),
  writeConfigFile: async (_filename: string, data: string) => {
    disk = data;
    return { ok: true, data: undefined };
  },
  mergeConfigFile: (_filename: string, changes: ConfigChanges) =>
    holdMerges
      ? new Promise((resolve) => held.push(() => resolve(merge(changes))))
      : Promise.resolve(merge(changes)),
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

    disk = "{ \"theme\": \"light\",";
    settingsStore.setTheme("nord");
    await settled();
    // Refused: the user's broken text is not replaced, and memory keeps the change.
    expect(disk).toBe("{ \"theme\": \"light\",");
    expect(settingsStore.theme).toBe("nord");

    disk = JSON.stringify({ theme: "light", showHidden: true, settingsVersion: 999 });
    expect(await settingsStore.reloadFromDisk()).toBe("external-change");
    await settled();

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
});
