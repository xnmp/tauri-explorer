/** Open With on Windows hands over to the system chooser (#2199). */
import { beforeEach, expect, it, vi } from "vitest";

const invoke = vi.fn();
vi.mock("$lib/domain/platform", async importOriginal => ({ ...await importOriginal<Record<string, unknown>>(), isWindows: true, isMac: false }));
vi.mock("$lib/api/common", async importOriginal => ({ ...await importOriginal<Record<string, unknown>>(), invoke: (...args: unknown[]) => invoke(...args) }));

import { onFileLaunched } from "$lib/api/open";
import { createOpenWithStore } from "$lib/state/open-with.svelte";
import { toastStore } from "$lib/state/toast.svelte";

const PATH = "C:\\docs\\notes.md";
const launches: string[] = [];
onFileLaunched(path => launches.push(path));

beforeEach(() => {
  invoke.mockReset();
  launches.length = 0;
  for (const toast of [...toastStore.toasts]) toastStore.dismiss(toast.id);
});

it("shows the system chooser instead of the app's own dialog, and claims no open it cannot confirm", async () => {
  // Windows 11 reports success for a cancelled chooser too.
  invoke.mockResolvedValue(null);
  const store = createOpenWithStore();
  await store.open(PATH);
  expect(invoke.mock.calls).toEqual([["show_open_with_dialog", { path: PATH }]]);
  expect(store.isOpen).toBe(false);
  expect(launches).toEqual([]);
  expect(toastStore.toasts).toEqual([]);
});

it("reports a failure instead of doing nothing", async () => {
  invoke.mockRejectedValue("Path not found: notes.md");
  await createOpenWithStore().open(PATH);
  expect(launches).toEqual([]);
  expect(toastStore.toasts.map(toast => [toast.type, toast.message])).toEqual([["error", "Path not found: notes.md"]]);
});
