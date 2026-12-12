import { describe, it, expect, vi } from "vitest";
import type { ConfigChanges } from "$lib/domain/config-changes";

// Avoid the config-file side effects; we only test key handling. Merge
// writes (#2130) are tested in folder-views-merge-writes.test.ts.
vi.mock("$lib/api/config", async () => {
  const { mergeConfigText } = await import("$lib/domain/config-changes");
  let file: string | null = null;
  return {
    readConfigFile: vi.fn().mockResolvedValue({ ok: false }),
    mergeConfigFile: vi.fn(async (_name: string, changes: ConfigChanges) => {
      const merged = mergeConfigText(file, changes);
      if (!merged.ok) return { ok: false, error: merged.error };
      file = merged.text;
      return { ok: true, data: merged.text };
    }),
  };
});

import { manualHiddenStore } from "$lib/state/manual-hidden.svelte";

describe("manualHiddenStore folder keys are separator-agnostic", () => {
  it("hides under parentDir() form ('/') and finds it under raw currentPath ('\\') on Windows", () => {
    // The context menu hides under parentDir(e.path) (forward slashes); the
    // display filter looks up by the raw backend currentPath (backslashes).
    manualHiddenStore.hide("C:/Users/me/Documents", ["secret.txt"]);

    expect(manualHiddenStore.isHidden("C:\\Users\\me\\Documents", "secret.txt")).toBe(true);
    expect(manualHiddenStore.namesIn("C:\\Users\\me\\Documents").has("secret.txt")).toBe(true);

    // Unhiding via the other separator form must also match.
    manualHiddenStore.unhide("C:\\Users\\me\\Documents", ["secret.txt"]);
    expect(manualHiddenStore.isHidden("C:/Users/me/Documents", "secret.txt")).toBe(false);
  });

  it("still works for plain unix paths", () => {
    manualHiddenStore.hide("/home/u/docs", ["a.txt"]);
    expect(manualHiddenStore.isHidden("/home/u/docs", "a.txt")).toBe(true);
    manualHiddenStore.unhide("/home/u/docs", ["a.txt"]);
    expect(manualHiddenStore.isHidden("/home/u/docs", "a.txt")).toBe(false);
  });
});
