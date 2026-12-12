/**
 * folder-views.json and manual-hidden.json are written per folder (#2130).
 *
 * Both files map a folder path to that folder's entry and have other writers:
 * another window, the native shell (which merges them per folder), a sync
 * tool. A save used to write this window's whole map, so a folder another
 * writer changed since this window last read the file was reverted, and a
 * folder it removed came back. The fake below is the platform merge contract
 * (`mergeConfigText`): a merge applies only the sent keys to the file as it is
 * now, an empty merge is a read, and a file that is not a JSON object is
 * refused. The file is the truth: deleting it is a reset.
 */
import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { mergeConfigText, type ConfigChanges } from "$lib/domain/config-changes";

const FOLDER_VIEWS = "folder-views.json";
const MANUAL_HIDDEN = "manual-hidden.json";

/** File text per config filename; an absent entry is a missing file. */
const disk = new Map<string, string>();
const held: Array<() => void> = [];
let holdMerges = false;

function onDisk(file: string): Record<string, unknown> {
  return JSON.parse(disk.get(file)!) as Record<string, unknown>;
}

function put(file: string, value: unknown): void {
  disk.set(file, JSON.stringify(value, null, 2));
}

/** Another writer changes folders without this window noticing; an
 *  `undefined` value removes the folder. */
function editOutside(file: string, patch: Record<string, unknown>): void {
  const next = { ...onDisk(file), ...patch };
  for (const [key, value] of Object.entries(patch)) if (value === undefined) delete next[key];
  put(file, next);
}

function merge(file: string, changes: ConfigChanges) {
  const result = mergeConfigText(disk.get(file) ?? null, changes);
  if (!result.ok) return result;
  if (result.text !== "") disk.set(file, result.text);
  return { ok: true, data: result.text };
}

vi.mock("$lib/api/config", async (importOriginal) => ({
  ...(await importOriginal<Record<string, unknown>>()),
  mergeConfigFile: (file: string, changes: ConfigChanges) =>
    holdMerges
      ? new Promise((resolve) => held.push(() => resolve(merge(file, changes))))
      : Promise.resolve(merge(file, changes)),
}));

async function fresh() {
  vi.resetModules();
  const persisted = await import("$lib/state/persisted");
  const { folderViewsStore } = await import("$lib/state/folder-views.svelte");
  const { manualHiddenStore } = await import("$lib/state/manual-hidden.svelte");
  const settled = (file: string) =>
    vi.waitFor(() => expect(persisted.configWriteActivity(file).pending).toBe(false));
  return { folderViewsStore, manualHiddenStore, settled };
}

beforeEach(() => {
  localStorage.clear();
  disk.clear();
  held.length = 0;
  holdMerges = false;
});

afterEach(() => {
  vi.useRealTimers();
});

describe("folder-views.json saves merge per folder (#2130)", () => {
  it("keeps a folder another writer changed while this window saves another folder", async () => {
    put(FOLDER_VIEWS, { "/a": { thumbnailSize: "small" } });
    const { folderViewsStore, settled } = await fresh();
    await folderViewsStore.init();

    editOutside(FOLDER_VIEWS, { "/a": { thumbnailSize: "xlarge" } });
    folderViewsStore.set("/b", { thumbnailSize: "large" });
    await settled(FOLDER_VIEWS);

    expect(onDisk(FOLDER_VIEWS)).toEqual({
      "/a": { thumbnailSize: "xlarge" },
      "/b": { thumbnailSize: "large" },
    });
    // The merged file comes back and is adopted.
    expect(folderViewsStore.get("/a")).toEqual({ thumbnailSize: "xlarge" });
  });

  it("does not bring back a folder another writer removed", async () => {
    put(FOLDER_VIEWS, { "/a": { thumbnailSize: "small" }, "/x": { thumbnailSize: "large" } });
    const { folderViewsStore, settled } = await fresh();
    await folderViewsStore.init();

    editOutside(FOLDER_VIEWS, { "/x": undefined });
    folderViewsStore.set("/b", { thumbnailSize: "large" });
    await settled(FOLDER_VIEWS);

    expect(Object.keys(onDisk(FOLDER_VIEWS)).sort()).toEqual(["/a", "/b"]);
    expect(folderViewsStore.get("/x")).toBeUndefined();
  });

  it("removing a folder removes only that folder", async () => {
    put(FOLDER_VIEWS, { "/a": { thumbnailSize: "small" }, "/b": { thumbnailSize: "large" } });
    const { folderViewsStore, settled } = await fresh();
    await folderViewsStore.init();

    editOutside(FOLDER_VIEWS, { "/c": { thumbnailSize: "medium" } });
    folderViewsStore.remove("/a");
    await settled(FOLDER_VIEWS);

    expect(onDisk(FOLDER_VIEWS)).toEqual({
      "/b": { thumbnailSize: "large" },
      "/c": { thumbnailSize: "medium" },
    });
  });

  it("deleting the file is a reset: no folders, and the next save writes only its folder", async () => {
    put(FOLDER_VIEWS, { "/a": { thumbnailSize: "small" }, "/b": { thumbnailSize: "large" } });
    const { folderViewsStore, settled } = await fresh();
    await folderViewsStore.init();

    disk.delete(FOLDER_VIEWS);
    // Saved before this window noticed: the stale map is not written back.
    folderViewsStore.set("/c", { thumbnailSize: "medium" });
    await settled(FOLDER_VIEWS);
    expect(onDisk(FOLDER_VIEWS)).toEqual({ "/c": { thumbnailSize: "medium" } });
    expect(folderViewsStore.get("/a")).toBeUndefined();

    disk.delete(FOLDER_VIEWS);
    await folderViewsStore.reloadFromDisk();
    expect(folderViewsStore.get("/c")).toBeUndefined();
  });

  it("leaves a corrupt file alone, keeps the change, and writes it once the file is fixed", async () => {
    put(FOLDER_VIEWS, { "/a": { thumbnailSize: "small" } });
    const { folderViewsStore, settled } = await fresh();
    await folderViewsStore.init();
    vi.useFakeTimers();

    disk.set(FOLDER_VIEWS, "{ \"/a\": ");
    folderViewsStore.set("/b", { thumbnailSize: "large" });
    await settled(FOLDER_VIEWS);
    expect(disk.get(FOLDER_VIEWS)).toBe("{ \"/a\": ");
    expect(folderViewsStore.get("/b")).toEqual({ thumbnailSize: "large" });

    // The fix is adopted with the unsaved folder kept, and the retry lands it.
    put(FOLDER_VIEWS, { "/a": { thumbnailSize: "xlarge" } });
    await folderViewsStore.reloadFromDisk();
    expect(folderViewsStore.get("/a")).toEqual({ thumbnailSize: "xlarge" });
    expect(folderViewsStore.get("/b")).toEqual({ thumbnailSize: "large" });
    await vi.advanceTimersByTimeAsync(2_000);
    await settled(FOLDER_VIEWS);

    expect(onDisk(FOLDER_VIEWS)).toEqual({
      "/a": { thumbnailSize: "xlarge" },
      "/b": { thumbnailSize: "large" },
    });
  });

  it("a reload while a write is in flight keeps the newer edit and the outside change", async () => {
    put(FOLDER_VIEWS, { "/a": { thumbnailSize: "small" } });
    const { folderViewsStore, settled } = await fresh();
    await folderViewsStore.init();
    holdMerges = true;

    folderViewsStore.set("/a", { thumbnailSize: "large" });
    await vi.waitFor(() => expect(held).toHaveLength(1));
    editOutside(FOLDER_VIEWS, { "/c": { thumbnailSize: "medium" } });
    const reloading = folderViewsStore.reloadFromDisk();
    expect(folderViewsStore.get("/a")).toEqual({ thumbnailSize: "large" });

    holdMerges = false;
    held.shift()!();
    await reloading;
    await settled(FOLDER_VIEWS);
    expect(folderViewsStore.get("/a")).toEqual({ thumbnailSize: "large" });
    expect(folderViewsStore.get("/c")).toEqual({ thumbnailSize: "medium" });
    expect(onDisk(FOLDER_VIEWS)["/a"]).toEqual({ thumbnailSize: "large" });
  });

  it("an older write's result does not revert a newer change to the same folder", async () => {
    put(FOLDER_VIEWS, { "/a": { thumbnailSize: "small" } });
    const { folderViewsStore, settled } = await fresh();
    await folderViewsStore.init();
    holdMerges = true;

    folderViewsStore.set("/a", { thumbnailSize: "large" });
    await vi.waitFor(() => expect(held).toHaveLength(1));
    folderViewsStore.set("/a", { thumbnailSize: "xlarge" });
    held.shift()!();
    // The first merge's text holds "large"; adopting it must keep "xlarge".
    await vi.waitFor(() => expect(held).toHaveLength(1));
    expect(folderViewsStore.get("/a")).toEqual({ thumbnailSize: "xlarge" });

    held.shift()!();
    await settled(FOLDER_VIEWS);
    expect(folderViewsStore.get("/a")).toEqual({ thumbnailSize: "xlarge" });
    expect(onDisk(FOLDER_VIEWS)["/a"]).toEqual({ thumbnailSize: "xlarge" });
  });

  it("a watcher reload adopts an outside change to a folder once this window's write has landed", async () => {
    put(FOLDER_VIEWS, { "/a": { thumbnailSize: "small" } });
    const { folderViewsStore, settled } = await fresh();
    await folderViewsStore.init();

    folderViewsStore.set("/a", { thumbnailSize: "large" });
    await settled(FOLDER_VIEWS);
    editOutside(FOLDER_VIEWS, { "/a": { thumbnailSize: "medium" } });

    await folderViewsStore.reloadFromDisk();
    expect(folderViewsStore.get("/a")).toEqual({ thumbnailSize: "medium" });
  });

  it("first launch with no file writes nothing until a folder is set", async () => {
    const { folderViewsStore, settled } = await fresh();
    await folderViewsStore.init();
    await settled(FOLDER_VIEWS);
    expect(disk.has(FOLDER_VIEWS)).toBe(false);

    folderViewsStore.set("/a", { thumbnailSize: "large" });
    await settled(FOLDER_VIEWS);

    expect(onDisk(FOLDER_VIEWS)).toEqual({ "/a": { thumbnailSize: "large" } });
  });

  it("leaves a corrupt file alone at startup and keeps the cache in memory", async () => {
    localStorage.setItem("explorer-folder-views", JSON.stringify({ "/a": { thumbnailSize: "large" } }));
    disk.set(FOLDER_VIEWS, "[1, 2");
    const { folderViewsStore, settled } = await fresh();

    await folderViewsStore.init();
    await settled(FOLDER_VIEWS);

    expect(disk.get(FOLDER_VIEWS)).toBe("[1, 2");
    expect(folderViewsStore.get("/a")).toEqual({ thumbnailSize: "large" });
  });
});

describe("manual-hidden.json saves merge per folder (#2130)", () => {
  it("keeps a folder another writer changed while this window hides in another folder", async () => {
    put(MANUAL_HIDDEN, { "/a": ["one"] });
    const { manualHiddenStore, settled } = await fresh();
    await manualHiddenStore.init();

    editOutside(MANUAL_HIDDEN, { "/a": ["one", "two"] });
    manualHiddenStore.hide("/b", ["three"]);
    await settled(MANUAL_HIDDEN);

    expect(onDisk(MANUAL_HIDDEN)).toEqual({ "/a": ["one", "two"], "/b": ["three"] });
    expect(manualHiddenStore.isHidden("/a", "two")).toBe(true);
  });

  it("does not bring back a folder another writer unhid", async () => {
    put(MANUAL_HIDDEN, { "/a": ["one"], "/x": ["gone"] });
    const { manualHiddenStore, settled } = await fresh();
    await manualHiddenStore.init();

    editOutside(MANUAL_HIDDEN, { "/x": undefined });
    manualHiddenStore.unhide("/a", ["one"]);
    await settled(MANUAL_HIDDEN);

    expect(onDisk(MANUAL_HIDDEN)).toEqual({});
    expect(manualHiddenStore.isHidden("/x", "gone")).toBe(false);
  });

  it("a watcher reload adopts another window's hide and keeps this window's unsaved one", async () => {
    put(MANUAL_HIDDEN, { "/a": ["one"] });
    const { manualHiddenStore, settled } = await fresh();
    await manualHiddenStore.init();
    vi.useFakeTimers();

    disk.set(MANUAL_HIDDEN, "not json");
    manualHiddenStore.hide("/b", ["mine"]);
    await settled(MANUAL_HIDDEN);
    expect(disk.get(MANUAL_HIDDEN)).toBe("not json");

    put(MANUAL_HIDDEN, { "/a": ["one", "two"] });
    await manualHiddenStore.reloadFromDisk();
    expect(manualHiddenStore.isHidden("/a", "two")).toBe(true);
    expect(manualHiddenStore.isHidden("/b", "mine")).toBe(true);

    await vi.advanceTimersByTimeAsync(2_000);
    await settled(MANUAL_HIDDEN);
    expect(onDisk(MANUAL_HIDDEN)).toEqual({ "/a": ["one", "two"], "/b": ["mine"] });
  });

  it("first launch with no file writes the first hidden entry", async () => {
    const { manualHiddenStore, settled } = await fresh();
    await manualHiddenStore.init();
    expect(disk.has(MANUAL_HIDDEN)).toBe(false);

    manualHiddenStore.hide("C:\\work", ["a.txt"]);
    await settled(MANUAL_HIDDEN);

    expect(onDisk(MANUAL_HIDDEN)).toEqual({ "C:/work": ["a.txt"] });
  });
});
