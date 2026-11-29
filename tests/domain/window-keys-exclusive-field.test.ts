/** The focused inline rename editor owns every key (#1960); other text fields
 * keep yielding Ctrl/Cmd window shortcuts. */
import { describe, expect, it } from "vitest";
import { resolveWindowKey, type WindowKey, type WindowKeyContext } from "$lib/domain/window-keys";

const key = (k: string, modifiers: Partial<WindowKey> = {}): WindowKey =>
  ({ key: k, code: /^[a-z]$/i.test(k) ? `Key${k.toUpperCase()}` : "", ctrlKey: false, metaKey: false, altKey: false, shiftKey: false, ...modifiers });
const context = (overrides: Partial<WindowKeyContext> = {}): WindowKeyContext => ({
  input: false, nativeButton: false, fileEntry: false, trackedMetaHeld: false, terminal: false, modal: false, filterOpen: false, ...overrides,
});
const renameField = context({ input: true, exclusiveField: true });
const plainField = context({ input: true });

describe("exclusive rename field", () => {
  it.each([
    ["Ctrl+T", key("t", { ctrlKey: true })],
    ["Ctrl+W", key("w", { ctrlKey: true })],
    ["Ctrl+Tab", key("Tab", { ctrlKey: true })],
    ["Cmd+T", key("t", { metaKey: true })],
    ["Ctrl+Shift+P", key("P", { ctrlKey: true, shiftKey: true })],
    ["Ctrl+J", key("j", { ctrlKey: true })],
    ["Ctrl+,", key(",", { ctrlKey: true })],
    ["Ctrl+\\", key("\\", { ctrlKey: true })],
    ["Ctrl+F", key("f", { ctrlKey: true })],
    ["F2", key("F2")],
    ["Delete", key("Delete")],
  ])("keeps %s in the field", (_name, event) => {
    expect(resolveWindowKey(event, renameField)).toBe("pass");
  });

  it("keeps a pending chord suffix and a configured prefix in the field", () => {
    expect(resolveWindowKey(key("m"), { ...renameField, chord: true, chordPending: true })).toBe("pass");
    expect(resolveWindowKey(key("k", { ctrlKey: true }), { ...renameField, chord: true })).toBe("pass");
  });

  it("other text fields still yield Ctrl/Cmd window shortcuts", () => {
    expect(resolveWindowKey(key("t", { ctrlKey: true }), plainField)).toBe("command");
    expect(resolveWindowKey(key("j", { ctrlKey: true }), plainField)).toBe("open-jobs");
  });

  it("the flag means nothing without a focused input (a rename with no focused editor blocks nothing)", () => {
    expect(resolveWindowKey(key("t", { ctrlKey: true }), context({ exclusiveField: true }))).toBe("command");
  });

  it("a modal still owns Escape", () => {
    expect(resolveWindowKey(key("Escape"), { ...renameField, modal: true })).toBe("close-dialogs");
  });
});
