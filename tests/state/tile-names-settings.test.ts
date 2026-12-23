/**
 * The `tileNames` setting (#2226): on by default, persisted, a palette toggle,
 * and the gate every inline rename passes through: with names hidden a Tiles
 * pane refuses the rename and explains why in a toast that can show them.
 */
import { expect, it, vi } from "vitest";
vi.mock("$lib/api/config", async importOriginal => ({ ...await importOriginal<Record<string, unknown>>(), readConfigFile: async () => ({ ok: true, data: null }) }));
vi.mock("$lib/state/persisted", async importOriginal => ({ ...await importOriginal<Record<string, unknown>>(), writeConfigQueued: vi.fn() }));

const file = (name: string) => ({ name, path: `/r/${name}`, kind: "file" as const, size: 1, modified: "" });
const pictures = [file("a.txt"), file("b.png")], documents = [file("a.txt")];

async function fresh() {
  vi.resetModules();
  const { settingsStore } = await import("$lib/state/settings.svelte");
  await settingsStore.init();
  const { toastStore } = await import("$lib/state/toast.svelte");
  const { admitInlineRename, TILE_NAMES_HIDDEN_NOTICE } = await import("$lib/state/tile-names");
  return { settingsStore, toastStore, admitInlineRename, TILE_NAMES_HIDDEN_NOTICE };
}

it("shows names by default", async () => {
  localStorage.clear();
  const { settingsStore } = await fresh();
  expect(settingsStore.state.tileNames).toBe(true);
});

it("persists hiding names across store initialization", async () => {
  localStorage.clear();
  let { settingsStore } = await fresh();
  settingsStore.update({ tileNames: false });
  expect(JSON.parse(localStorage.getItem("explorer-settings")!).tileNames).toBe(false);
  ({ settingsStore } = await fresh());
  expect(settingsStore.state.tileNames).toBe(false);
});

it("rejects a malformed persisted value", async () => {
  localStorage.clear();
  localStorage.setItem("explorer-settings", JSON.stringify({ tileNames: "no" }));
  const { settingsStore } = await fresh();
  expect(settingsStore.state.tileNames).toBe(true);
});

it("is a palette toggle", async () => {
  const { TOGGLE_SETTINGS } = await import("$lib/state/settings-toggles");
  expect(TOGGLE_SETTINGS.some(meta => meta.key === "tileNames")).toBe(true);
});

it("admits rename silently while names show, or outside Tiles", async () => {
  localStorage.clear();
  const { settingsStore, toastStore, admitInlineRename } = await fresh();
  expect(admitInlineRename("tiles", pictures)).toBe(true);
  settingsStore.update({ tileNames: false });
  expect(admitInlineRename("tiles", documents)).toBe(true);
  expect(admitInlineRename("details", pictures)).toBe(true);
  expect(admitInlineRename("list", pictures)).toBe(true);
  expect(toastStore.toasts).toEqual([]);
});

it("refuses rename in Tiles with names hidden, with a toast whose action shows them", async () => {
  localStorage.clear();
  const { settingsStore, toastStore, admitInlineRename, TILE_NAMES_HIDDEN_NOTICE } = await fresh();
  settingsStore.update({ tileNames: false });
  expect(admitInlineRename("tiles", pictures)).toBe(false);
  const [toast] = toastStore.toasts;
  expect(toast).toMatchObject({ message: TILE_NAMES_HIDDEN_NOTICE, type: "info", action: { label: "Show names" } });
  toast.action!.run();
  expect(settingsStore.state.tileNames).toBe(true);
});
