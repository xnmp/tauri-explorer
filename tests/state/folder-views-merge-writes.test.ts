/**
 * folder-views.json and manual-hidden.json saves are per-folder merges (#2130).
 *
 * Both files map a folder path to that folder's entry, and have other writers:
 * another window, the native shell (which merges them per folder), a sync
 * tool. A save used to write this window's whole map, so a folder another
 * writer changed since this window last read the file was reverted (or a
 * folder it removed was brought back) by the next save of any folder. The
 * fake below is the platform writer's contract (`mergeConfigText`): a merge
 * applies only the sent keys to the file as it is now, takes the seed only
 * for a missing or blank file, and refuses a file that is not a JSON object;
 * a whole write replaces the file. A store that wrote whole maps again fails
 * here.
 */
import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { mergeConfigText, type ConfigChanges } from "$lib/domain/config-changes";

const FOLDER_VIEWS = "folder-views.json";
const MANUAL_HIDDEN = "manual-hidden.json";

/** File text per config filename; an absent entry is a missing file. */
const disk = new Map<string, string>();
const held: Array<() => void> = [];
let holdMerges = false;
/** Runs once right after the next read: another writer acting in the gap. */
let afterRead: (() => void) | null = null;
/** When set, a read takes the file's text at once but returns it only when released. */
let holdReads = false;
const heldReads: Array<() => void> = [];

function onDisk(file: string): Record<string, unknown> {
  return JSON.parse(disk.get(file)!) as Record<string, unknown>;
}

function put(file: string, value: unknown): void {
  disk.set(file, JSON.stringify(value, null, 2));
}

/** Another writer changes one folder without this window noticing. */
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
  readConfigFile: async (file: string) => {
    const data = disk.get(file) ?? "";
    afterRead?.();
    afterRead = null;
    if (holdReads) await new Promise<void>((resolve) => heldReads.push(resolve));
    return { ok: true, data };
  },
  writeConfigFile: async (file: string, data: string) => {
    disk.set(file, data);
    return { ok: true, data: undefined };
  },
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
  afterRead = null;
  holdReads = false;
  heldReads.length = 0;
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

  it("a file deleted while running comes back whole on the next save", async () => {
    put(FOLDER_VIEWS, { "/a": { thumbnailSize: "small" }, "/b": { thumbnailSize: "large" } });
    const { folderViewsStore, settled } = await fresh();
    await folderViewsStore.init();

    disk.delete(FOLDER_VIEWS);
    expect(await folderViewsStore.reloadFromDisk()).toBe("unusable");
    folderViewsStore.set("/c", { thumbnailSize: "medium" });
    await settled(FOLDER_VIEWS);

    expect(onDisk(FOLDER_VIEWS)).toEqual({
      "/a": { thumbnailSize: "small" },
      "/b": { thumbnailSize: "large" },
      "/c": { thumbnailSize: "medium" },
    });
  });

  it("refuses a corrupt file, keeps the change, and writes it once the file is fixed", async () => {
    put(FOLDER_VIEWS, { "/a": { thumbnailSize: "small" } });
    const { folderViewsStore, settled } = await fresh();
    await folderViewsStore.init();

    disk.set(FOLDER_VIEWS, "{ \"/a\": ");
    folderViewsStore.set("/b", { thumbnailSize: "large" });
    await settled(FOLDER_VIEWS);
    expect(disk.get(FOLDER_VIEWS)).toBe("{ \"/a\": ");
    expect(folderViewsStore.get("/b")).toEqual({ thumbnailSize: "large" });

    put(FOLDER_VIEWS, { "/a": { thumbnailSize: "xlarge" } });
    // The reload adopts the fix but keeps the folder not yet on disk, then sends it.
    expect(await folderViewsStore.reloadFromDisk()).toBe("external-change");
    expect(folderViewsStore.get("/b")).toEqual({ thumbnailSize: "large" });
    await settled(FOLDER_VIEWS);

    expect(onDisk(FOLDER_VIEWS)).toEqual({
      "/a": { thumbnailSize: "xlarge" },
      "/b": { thumbnailSize: "large" },
    });
    expect(folderViewsStore.get("/a")).toEqual({ thumbnailSize: "xlarge" });
  });

  it("a reload during an in-flight write keeps the newer edit", async () => {
    put(FOLDER_VIEWS, { "/a": { thumbnailSize: "small" } });
    const { folderViewsStore, settled } = await fresh();
    await folderViewsStore.init();
    holdMerges = true;

    folderViewsStore.set("/a", { thumbnailSize: "large" });
    await vi.waitFor(() => expect(held).toHaveLength(1));
    editOutside(FOLDER_VIEWS, { "/c": { thumbnailSize: "medium" } });
    // The file predates our write: adopting it would revert "/a".
    expect(await folderViewsStore.reloadFromDisk()).toBe("self-write-overlap");
    expect(folderViewsStore.get("/a")).toEqual({ thumbnailSize: "large" });

    held.shift()!();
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

    expect(await folderViewsStore.reloadFromDisk()).toBe("external-change");
    expect(folderViewsStore.get("/a")).toEqual({ thumbnailSize: "medium" });
  });

  it("first launch with no file and no cache writes nothing until a folder is set", async () => {
    const { folderViewsStore, settled } = await fresh();
    await folderViewsStore.init();
    await settled(FOLDER_VIEWS);
    expect(disk.has(FOLDER_VIEWS)).toBe(false);

    folderViewsStore.set("/a", { thumbnailSize: "large" });
    await settled(FOLDER_VIEWS);

    expect(onDisk(FOLDER_VIEWS)).toEqual({ "/a": { thumbnailSize: "large" } });
  });

  it("first launch with no file promotes the cache, without overwriting a file another writer just created", async () => {
    localStorage.setItem("explorer-folder-views", JSON.stringify({ "/a": { thumbnailSize: "large" } }));
    afterRead = () => put(FOLDER_VIEWS, { "/a": { thumbnailSize: "small" }, "/n": { thumbnailSize: "medium" } });
    const { folderViewsStore, settled } = await fresh();

    await folderViewsStore.init();
    await settled(FOLDER_VIEWS);

    // The other writer's folders win; the cache fills only what it lacks.
    expect(onDisk(FOLDER_VIEWS)).toEqual({ "/a": { thumbnailSize: "small" }, "/n": { thumbnailSize: "medium" } });
    await vi.waitFor(() => expect(folderViewsStore.get("/n")).toEqual({ thumbnailSize: "medium" }));
  });

  it("a startup read that a write of ours overlapped does not drop the folder that write saved", async () => {
    put(FOLDER_VIEWS, { "/a": { thumbnailSize: "small" } });
    const { folderViewsStore, settled } = await fresh();
    holdReads = true;

    const loading = folderViewsStore.init();
    await vi.waitFor(() => expect(heldReads).toHaveLength(1));
    // Set before the file loaded; its write lands while the read is out.
    folderViewsStore.set("/b", { thumbnailSize: "large" });
    await settled(FOLDER_VIEWS);
    heldReads.shift()!();
    await loading;

    expect(folderViewsStore.get("/b")).toEqual({ thumbnailSize: "large" });
    expect(folderViewsStore.get("/a")).toEqual({ thumbnailSize: "small" });
    expect(onDisk(FOLDER_VIEWS)).toEqual({ "/a": { thumbnailSize: "small" }, "/b": { thumbnailSize: "large" } });
  });

  it("a reload adopts another writer's file even when its bytes equal this window's last write (#2130 review)", async () => {
    put(FOLDER_VIEWS, { "/a": { thumbnailSize: "small" } });
    const { folderViewsStore, settled } = await fresh();
    await folderViewsStore.init();

    folderViewsStore.set("/a", { thumbnailSize: "large" });
    await settled(FOLDER_VIEWS);
    const ours = disk.get(FOLDER_VIEWS)!;
    editOutside(FOLDER_VIEWS, { "/a": { thumbnailSize: "medium" } });
    expect(await folderViewsStore.reloadFromDisk()).toBe("external-change");
    // The other writer sets it back: the same bytes as our last write.
    disk.set(FOLDER_VIEWS, ours);

    expect(await folderViewsStore.reloadFromDisk()).toBe("external-change");
    expect(folderViewsStore.get("/a")).toEqual({ thumbnailSize: "large" });
  });

  it("a startup read that finishes after a newer reload does not apply its older text (#2130 review)", async () => {
    put(FOLDER_VIEWS, { "/a": { thumbnailSize: "small" } });
    const { folderViewsStore } = await fresh();
    holdReads = true;
    const loading = folderViewsStore.init();
    await vi.waitFor(() => expect(heldReads).toHaveLength(1));
    holdReads = false;

    put(FOLDER_VIEWS, { "/a": { thumbnailSize: "large" } });
    expect(await folderViewsStore.reloadFromDisk()).toBe("external-change");
    heldReads.shift()!();
    await loading;

    expect(folderViewsStore.get("/a")).toEqual({ thumbnailSize: "large" });
  });

  it("a startup read that finishes after a reload that found nothing new does not apply its older text", async () => {
    put(FOLDER_VIEWS, { "/a": { thumbnailSize: "small" } });
    localStorage.setItem("explorer-folder-views", JSON.stringify({ "/a": { thumbnailSize: "large" } }));
    const { folderViewsStore } = await fresh();
    holdReads = true;
    const loading = folderViewsStore.init();
    await vi.waitFor(() => expect(heldReads).toHaveLength(1));
    holdReads = false;

    // The file now matches what this window shows (its cache).
    put(FOLDER_VIEWS, { "/a": { thumbnailSize: "large" } });
    expect(await folderViewsStore.reloadFromDisk()).toBe("unchanged");
    heldReads.shift()!();
    await loading;

    expect(folderViewsStore.get("/a")).toEqual({ thumbnailSize: "large" });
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

  it("a file deleted while running comes back whole on the next save", async () => {
    put(MANUAL_HIDDEN, { "/a": ["one"] });
    const { manualHiddenStore, settled } = await fresh();
    await manualHiddenStore.init();

    disk.delete(MANUAL_HIDDEN);
    manualHiddenStore.hide("/b", ["two"]);
    await settled(MANUAL_HIDDEN);

    expect(onDisk(MANUAL_HIDDEN)).toEqual({ "/a": ["one"], "/b": ["two"] });
  });

  it("refuses a corrupt file and retries with backoff once it is usable", async () => {
    put(MANUAL_HIDDEN, { "/a": ["one"] });
    const { manualHiddenStore, settled } = await fresh();
    await manualHiddenStore.init();
    vi.useFakeTimers();

    disk.set(MANUAL_HIDDEN, "not json");
    manualHiddenStore.hide("/b", ["two"]);
    await settled(MANUAL_HIDDEN);
    expect(disk.get(MANUAL_HIDDEN)).toBe("not json");
    expect(manualHiddenStore.isHidden("/b", "two")).toBe(true);

    // manual-hidden.json has no watcher reload: the retry alone lands it.
    put(MANUAL_HIDDEN, { "/a": ["one"], "/c": ["three"] });
    await vi.advanceTimersByTimeAsync(2_000);
    await settled(MANUAL_HIDDEN);

    expect(onDisk(MANUAL_HIDDEN)).toEqual({ "/a": ["one"], "/b": ["two"], "/c": ["three"] });
    expect(manualHiddenStore.isHidden("/c", "three")).toBe(true);
  });

  it("a watcher reload adopts another window's hide and keeps this window's unsaved one (#2130 review)", async () => {
    put(MANUAL_HIDDEN, { "/a": ["one"] });
    const { manualHiddenStore, settled } = await fresh();
    await manualHiddenStore.init();

    disk.set(MANUAL_HIDDEN, "not json");
    manualHiddenStore.hide("/b", ["mine"]);
    await settled(MANUAL_HIDDEN);
    put(MANUAL_HIDDEN, { "/a": ["one", "two"] });

    expect(await manualHiddenStore.reloadFromDisk()).toBe("external-change");
    expect(manualHiddenStore.isHidden("/a", "two")).toBe(true);
    expect(manualHiddenStore.isHidden("/b", "mine")).toBe(true);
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
