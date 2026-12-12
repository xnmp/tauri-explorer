/**
 * Plugin storage saves are per-key merges (#2093).
 *
 * `plugin.<id>.json` is shared by every window, and the user or another shell
 * can edit it. `set` takes the plugin's whole document but must write only
 * the keys that differ from what this storage last read or wrote, so a key
 * another writer added meanwhile survives. Runs against the mock backend's
 * `merge_config_file`, which mirrors the platform writer.
 */
import { describe, it, expect, vi } from "vitest";
import { createPluginStorage } from "$lib/plugins/plugin-storage";
import { readConfigFile, writeConfigFile } from "$lib/api/config";

let sequence = 0;
function freshPlugin(initial?: Record<string, unknown>) {
  const id = `merge-test-${++sequence}`;
  const file = `plugin.${id}.json`;
  return {
    storage: createPluginStorage(id),
    seed: () => (initial ? writeConfigFile(file, JSON.stringify(initial)) : Promise.resolve()),
    editOutside: async (patch: Record<string, unknown>) => {
      const result = await readConfigFile(file);
      const current = result.ok && result.data ? JSON.parse(result.data) : {};
      await writeConfigFile(file, JSON.stringify({ ...current, ...patch }));
    },
    onDisk: async () => {
      const result = await readConfigFile(file);
      return result.ok && result.data ? (JSON.parse(result.data) as Record<string, unknown>) : null;
    },
    corrupt: () => writeConfigFile(file, "{ broken"),
    file,
  };
}

describe("plugin storage merges per key (#2093)", () => {
  it("keeps a key another writer added after this storage read the file", async () => {
    const plugin = freshPlugin({ apiKey: "a" });
    await plugin.seed();
    const stored = await plugin.storage.get();

    await plugin.editOutside({ model: "from-another-window" });
    await plugin.storage.set({ ...stored, apiKey: "b" });

    expect(await plugin.onDisk()).toEqual({ apiKey: "b", model: "from-another-window" });
  });

  it("removes a key the plugin dropped, and only that key", async () => {
    const plugin = freshPlugin({ apiKey: "a", legacy: true });
    await plugin.seed();
    const { legacy: _dropped, ...rest } = await plugin.storage.get();

    await plugin.editOutside({ model: "m" });
    await plugin.storage.set(rest);

    expect(await plugin.onDisk()).toEqual({ apiKey: "a", model: "m" });
  });

  it("a set without a prior get writes its keys and removes nothing", async () => {
    const plugin = freshPlugin({ outside: 1 });
    await plugin.seed();

    await plugin.storage.set({ apiKey: "k" });

    expect(await plugin.onDisk()).toEqual({ outside: 1, apiKey: "k" });
  });

  it("does not replace a corrupt file, and sends the change again after it is fixed", async () => {
    const plugin = freshPlugin({ apiKey: "a" });
    await plugin.seed();
    const stored = await plugin.storage.get();
    await plugin.corrupt();

    await expect(plugin.storage.setChecked!({ ...stored, apiKey: "b" })).rejects.toThrow(/not a JSON object/);
    const raw = await readConfigFile(plugin.file);
    expect(raw.ok && raw.data).toBe("{ broken");

    await writeConfigFile(plugin.file, JSON.stringify({ apiKey: "a", model: "m" }));
    await plugin.storage.set({ ...stored, apiKey: "b", theme: "x" });
    expect(await plugin.onDisk()).toEqual({ apiKey: "b", model: "m", theme: "x" });
  });

  it("notifies subscribers with the merged document", async () => {
    const plugin = freshPlugin({ apiKey: "a" });
    await plugin.seed();
    const stored = await plugin.storage.get();
    const listener = vi.fn();
    plugin.storage.subscribe!(listener);

    await plugin.editOutside({ model: "m" });
    await plugin.storage.set({ ...stored, apiKey: "b" });

    expect(listener).toHaveBeenLastCalledWith({ apiKey: "b", model: "m" });
  });

  // #2122 review: `known` held the plugin's own document, so a document taken
  // from the subscriber (the merged file) looked like an edit of the outside key.
  it("a document taken from the subscriber does not revert a newer outside edit", async () => {
    const plugin = freshPlugin({ a: 1 });
    await plugin.seed();
    const stored = await plugin.storage.get();
    let latest: Record<string, unknown> = {};
    plugin.storage.subscribe!((doc) => { latest = doc; });

    await plugin.editOutside({ model: "m1" });
    await plugin.storage.set({ ...stored, a: 2 });
    expect(latest).toEqual({ a: 2, model: "m1" });

    await plugin.editOutside({ model: "m2" });
    await plugin.storage.set({ ...latest, x: 1 });

    expect(await plugin.onDisk()).toEqual({ a: 2, model: "m2", x: 1 });
  });

  it("recreates a deleted storage file whole", async () => {
    const plugin = freshPlugin({ apiKey: "a", model: "m" });
    await plugin.seed();
    const stored = await plugin.storage.get();
    await writeConfigFile(plugin.file, "");

    await plugin.storage.set({ ...stored, apiKey: "b" });

    expect(await plugin.onDisk()).toEqual({ apiKey: "b", model: "m" });
  });
});

