/**
 * keybindings.json format and startup load plan (#2176).
 */
import { describe, it, expect } from "vitest";
import { applyConfigChanges } from "$lib/domain/config-changes";
import { CURRENT_KEYBINDINGS_VERSION } from "$lib/domain/keybinding-migration";
import { documentBindings, keybindingsDocument, planKeybindingsLoad } from "$lib/domain/keybindings-file";

const V = CURRENT_KEYBINDINGS_VERSION;

describe("keybindings document", () => {
  it("is the overrides plus the stamp, and reads back to the same overrides", () => {
    const bindings = { "navigation.goUp": "Alt+M M", "edit.copy": null };
    const document = keybindingsDocument(bindings, 3);
    expect(document).toEqual({ $version: 3, ...bindings });
    expect(documentBindings(JSON.parse(JSON.stringify(document)))).toEqual(bindings);
  });

  it("drops values that are not shortcuts or null", () => {
    expect(documentBindings({ a: "F2", b: null, c: 4, d: { x: 1 }, e: ["F3"], f: true, $version: 1 })).toEqual({ a: "F2", b: null });
  });

  it("an imported or exported document never carries a binding named $version", () => {
    expect(keybindingsDocument({ $version: "F9" } as never, 1)).toEqual({ $version: 1 });
  });
});

describe("planKeybindingsLoad", () => {
  it("adopts a current file as it is, with nothing to write", () => {
    const plan = planKeybindingsLoad({ $version: V, "navigation.goUp": "F2" }, null);
    expect(plan).toEqual({ bindings: { "navigation.goUp": "F2" }, version: V, write: null });
  });

  it("never lowers a newer shell's stamp", () => {
    expect(planKeybindingsLoad({ $version: V + 5 }, null)).toEqual({ bindings: {}, version: V + 5, write: null });
  });

  it("stamps a fresh install without pinning", () => {
    const plan = planKeybindingsLoad(null, null);
    expect(plan.bindings).toEqual({});
    expect(applyConfigChanges({}, plan.write!)).toEqual({ $version: V });
  });

  it("seeds a missing file from the legacy store, pins and all", () => {
    const plan = planKeybindingsLoad(null, { bindings: { "navigation.goUp": "F2" }, version: 0, sidebarMigrated: true });
    const written = applyConfigChanges({}, plan.write!);
    expect(written).toMatchObject({ $version: V, "navigation.goUp": "F2", "view.toggleSidebar": "Alt+M B" });
    expect(documentBindings(written)).toEqual(plan.bindings);
  });

  it("seeds even when the legacy store needs no migration", () => {
    const plan = planKeybindingsLoad(null, { bindings: { a: "F2" }, version: V, sidebarMigrated: true });
    expect(applyConfigChanges({}, plan.write!)).toEqual({ $version: V, a: "F2" });
  });

  it("only fills: a file another shell created meanwhile keeps its own overrides", () => {
    const plan = planKeybindingsLoad(null, { bindings: { a: "F2" }, version: V, sidebarMigrated: true });
    expect(applyConfigChanges({ $version: V, a: "F7" }, plan.write!)).toEqual({ $version: V, a: "F7" });
  });

  it("treats corrupt legacy values as no overrides on an existing install", () => {
    for (const bindings of [null, "text", [1, 2], { a: 5 }]) {
      const plan = planKeybindingsLoad(null, { bindings, version: "x", sidebarMigrated: false });
      expect(plan.version).toBe(V);
      expect(plan.bindings).not.toHaveProperty("a");
      expect(plan.bindings["view.toggleSidebar"]).toBe("Alt+M B");
    }
  });

  it("pins previous defaults into an unstamped file without touching its overrides", () => {
    const plan = planKeybindingsLoad({ "view.toggleSidebar": "F9" }, null);
    const written = applyConfigChanges({ "view.toggleSidebar": "F9" }, plan.write!);
    expect(written).toMatchObject({ $version: V, "view.toggleSidebar": "F9", "general.openTerminal": "Alt+M T" });
  });

  it("fills an existing file with legacy overrides it lacks; the file wins per command and keeps its stamp", () => {
    const file = { $version: V, a: "F7" };
    const plan = planKeybindingsLoad(file, { bindings: { a: "F2", b: null }, version: 0, sidebarMigrated: true });
    expect(plan.bindings).toEqual({ a: "F7", b: null });
    expect(applyConfigChanges(file, plan.write!)).toEqual({ $version: V, a: "F7", b: null });
  });
});
