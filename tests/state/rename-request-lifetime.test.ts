/** A pane's inline rename ends when its entry leaves the pane's listing
 * (#1960). The listing effect only runs in a client-compiled Explorer. */
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import * as client from "svelte/internal/client";
import type { FileEntry } from "$lib/domain/file";
import type { DirectoryListingResult } from "$lib/state/directory-listing";
const { source } = vi.hoisted(() => ({ source: { current: async (_path: string): Promise<DirectoryListingResult> => ({ ok: false, error: "unset" }) } }));
vi.mock("$lib/state/directory-listing", () => ({ createDirectoryListing: () => ({ load: (path: string) => source.current(path), cleanup: async () => {} }) }));
vi.mock("$lib/api/files", async original => ({ ...await original<typeof import("$lib/api/files")>(), watchDirectory: async (path: string) => ({ id: crypto.randomUUID(), path }), unwatchDirectory: async () => {} }));
import type { ExplorerInstance } from "$lib/state/explorer.svelte";
import { cancelPendingRefreshes } from "$lib/state/refresh-manager";
import { compileExplorer } from "./folder-peek-harness";

const entry = (path: string, kind: FileEntry["kind"] = "file", size = 1): FileEntry => ({ path, name: path.split("/").at(-1)!, kind, size, modified: "" });
const notes = entry("/r/notes.md"), other = entry("/r/other.txt"), folder = entry("/r/folder", "directory"), child = entry("/r/folder/child.txt");
let listings: Record<string, FileEntry[]> = {};

let createExplorerState: typeof import("$lib/state/explorer.svelte").createExplorerState;
const panes: ExplorerInstance[] = [];
const effects: (() => void)[] = [];
function create(entries: FileEntry[], viewMode: "details" | "tiles" = "details"): ExplorerInstance {
  let pane!: ExplorerInstance;
  effects.push(client.effect_root(() => {
    pane = createExplorerState({ currentPath: "/r", entries, sortBy: "name", sortAscending: true, viewMode });
  }));
  panes.push(pane);
  return pane;
}
async function settle() { for (let i = 0; i < 5; i++) { client.flush(); await vi.advanceTimersByTimeAsync(0); } client.flush(); }

beforeEach(async () => {
  createExplorerState = await compileExplorer();
  vi.useFakeTimers(); vi.setSystemTime(10_000); cancelPendingRefreshes();
  listings = { "/r": [notes, other, folder], [folder.path]: [child] };
  source.current = async path => ({ ok: true, path, entries: listings[path] ?? [] });
});
afterEach(async () => {
  await Promise.all(panes.splice(0).map(pane => pane.destroy()));
  cancelPendingRefreshes(); vi.useRealTimers();
  effects.splice(0).forEach(dispose => dispose());
});

it("a refresh that keeps the entry keeps the rename and its draft", async () => {
  const pane = create([notes, other, folder]);
  await settle();
  pane.startRename(notes);
  const request = pane.renameRequest!;
  request.draft = "typed.md";

  listings["/r"] = [entry("/r/notes.md", "file", 2), other, folder];
  await pane.refresh({ silent: true }); await settle();

  expect(pane.displayEntries.find(e => e.path === notes.path)?.size).toBe(2);
  expect(pane.renameRequest).toBe(request);
  expect(pane.renameRequest?.draft).toBe("typed.md");
});

it("an entry deleted outside the app cancels its rename", async () => {
  const pane = create([notes, other, folder]);
  await settle();
  pane.startRename(notes);

  listings["/r"] = [other, folder];
  await pane.refresh({ silent: true }); await settle();

  expect(pane.displayEntries.map(e => e.path)).toEqual([folder.path, other.path]);
  expect(pane.renameRequest).toBeNull();
});

it("collapsing the peek that lists the renamed child cancels its rename", async () => {
  const pane = create([notes, other, folder]);
  await settle();
  await pane.togglePeek(folder.path); await settle();
  expect(pane.displayEntries.map(e => e.path)).toContain(child.path);
  pane.startRename(child);

  await pane.togglePeek(folder.path); await settle();

  expect(pane.displayEntries.map(e => e.path)).not.toContain(child.path);
  expect(pane.renameRequest).toBeNull();
});

it("another entry leaving the listing does not touch the rename", async () => {
  const pane = create([notes, other, folder]);
  await settle();
  pane.startRename(notes);
  const request = pane.renameRequest;

  listings["/r"] = [notes, folder];
  await pane.refresh({ silent: true }); await settle();

  expect(pane.renameRequest).toBe(request);
});

it("the renamed row's listing index follows the entry through a refresh", async () => {
  const pane = create([notes, other, folder]);
  await settle();
  expect(pane.renameIndex).toBe(-1);
  pane.startRename(other);
  expect(pane.displayEntries[pane.renameIndex]?.path).toBe(other.path);

  // A new entry sorted before it shifts its index; the pin must follow.
  listings["/r"] = [entry("/r/aaa.txt"), notes, other, folder];
  await pane.refresh({ silent: true }); await settle();
  expect(pane.displayEntries[pane.renameIndex]?.path).toBe(other.path);
});

it("a Tiles pane with names hidden opens no rename and says why (#2226)", async () => {
  const { settingsStore } = await import("$lib/state/settings.svelte");
  const { toastStore } = await import("$lib/state/toast.svelte");
  const { TILE_NAMES_HIDDEN_NOTICE } = await import("$lib/state/tile-names");
  settingsStore.update({ tileNames: false });
  try {
    const pane = create([notes, other, folder, entry("/r/photo.png")], "tiles");
    await settle();
    pane.startRename(notes);
    expect(pane.renameRequest).toBeNull();
    expect(toastStore.toasts.at(-1)?.message).toBe(TILE_NAMES_HIDDEN_NOTICE);

    toastStore.toasts.at(-1)!.action!.run();
    pane.startRename(notes);
    expect(pane.renameRequest?.entry.path).toBe(notes.path);
  } finally {
    settingsStore.update({ tileNames: true });
    toastStore.clear();
  }
});

it("a Tiles pane without pictures shows its names, so it renames even with names turned off (#2262)", async () => {
  const { settingsStore } = await import("$lib/state/settings.svelte");
  settingsStore.update({ tileNames: false });
  try {
    const pane = create([notes, other, folder], "tiles");
    await settle();
    pane.startRename(notes);
    expect(pane.renameRequest?.entry.path).toBe(notes.path);
  } finally {
    settingsStore.update({ tileNames: true });
  }
});
