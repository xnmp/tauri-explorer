/**
 * Default-shortcut changes reach new installs only (#2104).
 */
import { describe, it, expect } from "vitest";
import {
  CURRENT_KEYBINDINGS_VERSION,
  KEYBINDING_DEFAULT_CHANGES,
  migrateKeybindings,
  storedKeybindingsVersion,
  type KeybindingDefaultChange,
} from "$lib/domain/keybinding-migration";

const ledger: KeybindingDefaultChange[] = [
  { version: 1, commandId: "a", previous: "Alt+M A" },
  { version: 1, commandId: "b", previous: null },
  { version: 2, commandId: "c", previous: "Alt+M C" },
];

describe("migrateKeybindings", () => {
  it("leaves a fresh install on the new defaults and stamps it", () => {
    expect(migrateKeybindings({}, 0, false, ledger)).toEqual({ bindings: {}, version: 2, changed: true });
  });

  it("pins every previous default, including unbound ones, on an existing install", () => {
    expect(migrateKeybindings({ other: "Ctrl+Q" }, 0, true, ledger).bindings).toEqual({
      other: "Ctrl+Q", a: "Alt+M A", b: null, c: "Alt+M C",
    });
  });

  it("keeps the user's own override or explicit unbind of a changed command", () => {
    expect(migrateKeybindings({ a: "Ctrl+9", c: null }, 0, true, ledger).bindings).toEqual({
      a: "Ctrl+9", b: null, c: null,
    });
  });

  it("pins only the changes the stored stamp has not seen", () => {
    expect(migrateKeybindings({}, 1, true, ledger)).toEqual({ bindings: { c: "Alt+M C" }, version: 2, changed: true });
  });

  it("runs once: a current or newer stamp changes nothing and is not lowered", () => {
    expect(migrateKeybindings({ x: "F1" }, 2, true, ledger)).toEqual({ bindings: { x: "F1" }, version: 2, changed: false });
    expect(migrateKeybindings({}, 7, true, ledger)).toEqual({ bindings: {}, version: 7, changed: false });
  });

  it("does not mutate its input", () => {
    const input = Object.freeze({ other: "Ctrl+Q" });
    migrateKeybindings(input, 0, true, ledger);
    expect(input).toEqual({ other: "Ctrl+Q" });
  });
});

describe("storedKeybindingsVersion", () => {
  it.each([
    [undefined, 0], [null, 0], ["3", 0], [Number.NaN, 0], [Infinity, 0], [-1, 0], [2.7, 2], [3, 3],
  ])("reads %s as %s", (raw, expected) => {
    expect(storedKeybindingsVersion(raw)).toBe(expected);
  });
});

describe("shipped ledger", () => {
  it("names each command once per version and starts at 1", () => {
    const keys = KEYBINDING_DEFAULT_CHANGES.map(c => `${c.version}:${c.commandId}`);
    expect(new Set(keys).size).toBe(keys.length);
    expect(CURRENT_KEYBINDINGS_VERSION).toBeGreaterThanOrEqual(1);
  });

  it("keeps the panel toggles existing users learned", () => {
    const pinned = migrateKeybindings({}, 0, true).bindings;
    expect(pinned).toMatchObject({
      "view.toggleSidebar": "Alt+M B",
      "general.openTerminal": "Alt+M T",
      "view.toggleScmPanel": "Alt+M G",
      "view.toggleMillerColumns": "Alt+M E",
    });
  });
});
