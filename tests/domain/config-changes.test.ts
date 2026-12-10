/** Per-key config changes (#2093): the pure half of settings merge writes. */
import { describe, it, expect } from "vitest";
import {
  applyConfigChanges,
  canonicalJson,
  changedConfigKeys,
  combineConfigChanges,
  configChangesForKeys,
  isEmptyConfigChanges,
  mergeConfigText,
  migrationConfigChanges,
} from "$lib/domain/config-changes";

describe("changedConfigKeys", () => {
  it("lists added, removed and changed keys, not equal ones", () => {
    const keys = changedConfigKeys({ a: 1, b: { x: 1 }, gone: true }, { a: 1, b: { x: 2 }, added: null });
    expect(keys.sort()).toEqual(["added", "b", "gone"]);
  });

  it("ignores nested key order, which the platform writer sorts", () => {
    expect(changedConfigKeys({ m: { a: 1, b: 2 } }, { m: { b: 2, a: 1 } })).toEqual([]);
  });

  it("treats an array's order as meaningful", () => {
    expect(changedConfigKeys({ l: [1, 2] }, { l: [2, 1] })).toEqual(["l"]);
  });
});

describe("configChangesForKeys", () => {
  it("sets keys the object holds and removes the rest", () => {
    expect(configChangesForKeys(["a", "b", "c"], { a: 1, b: undefined })).toEqual({ set: { a: 1 }, remove: ["b", "c"] });
  });
});

describe("combineConfigChanges", () => {
  it("lets the later change of a key win, whether it sets or removes", () => {
    const combined = combineConfigChanges(
      { set: { a: 1, b: 1 }, remove: ["c"] },
      { set: { c: 3 }, remove: ["a"] },
    );
    expect(combined).toEqual({ set: { b: 1, c: 3 }, remove: ["a"] });
    expect(applyConfigChanges({ a: 0, c: 0, keep: true }, combined)).toEqual({ b: 1, c: 3, keep: true });
  });
});

describe("applyConfigChanges", () => {
  it("removes before it sets and leaves its input alone", () => {
    const file = Object.freeze({ a: 1, b: 2 });
    expect(applyConfigChanges(file, { set: { a: 5 }, remove: ["a", "b"] })).toEqual({ a: 5 });
    expect(file).toEqual({ a: 1, b: 2 });
  });
});

describe("isEmptyConfigChanges / canonicalJson", () => {
  it("recognises an empty change", () => {
    expect(isEmptyConfigChanges({ set: {}, remove: [] })).toBe(true);
    expect(isEmptyConfigChanges({ set: {}, remove: ["a"] })).toBe(false);
  });

  it("sorts keys at every depth", () => {
    expect(canonicalJson({ b: { d: 1, c: [{ f: 1, e: 2 }] }, a: null })).toBe('{"a":null,"b":{"c":[{"e":2,"f":1}],"d":1}}');
  });
});

describe("fill (#2093 cache promotion)", () => {
  it("only adds keys the object lacks, after removals and sets", () => {
    expect(applyConfigChanges({ a: 1, gone: 1 }, { set: { b: 2 }, remove: ["gone"], fill: { a: 9, b: 9, gone: 9, c: 3 } }))
      .toEqual({ a: 1, b: 2, gone: 9, c: 3 });
  });

  it("combines so the order of fills, sets and removals is kept", () => {
    const filledThenSetThenRemoved = combineConfigChanges(
      combineConfigChanges({ set: {}, remove: [], fill: { a: 1, b: 1, c: 1 } }, { set: { a: 2 }, remove: ["b"] }),
      { set: {}, remove: [], fill: { a: 3, b: 3, c: 3, d: 3 } },
    );
    const file = { b: 0, c: 0 };
    expect(applyConfigChanges(file, filledThenSetThenRemoved)).toEqual({ a: 2, b: 3, c: 0, d: 3 });
    expect(isEmptyConfigChanges({ set: {}, remove: [], fill: { a: 1 } })).toBe(false);
  });
});


describe("mergeConfigText (the platform merge contract, #2122 review)", () => {
  it("starts a missing file from the seed, and an existing one ignores it", () => {
    const changes = { set: { a: 2 }, remove: [], seed: { a: 1, stamp: 3 } };
    expect(mergeConfigText(null, changes)).toEqual({ ok: true, text: JSON.stringify({ a: 2, stamp: 3 }, null, 2) });
    expect(mergeConfigText('{"b":1}', changes)).toEqual({ ok: true, text: JSON.stringify({ b: 1, a: 2 }, null, 2) });
  });

  it("refuses an existing blank file without a seed, and a non-object always", () => {
    expect(mergeConfigText("", { set: { a: 1 }, remove: [] }).ok).toBe(false);
    expect(mergeConfigText("", { set: { a: 1 }, remove: [], seed: {} })).toEqual({ ok: true, text: '{\n  "a": 1\n}' });
    expect(mergeConfigText("[1]", { set: { a: 1 }, remove: [], seed: {} }).ok).toBe(false);
  });

  it("returns the text untouched for a change that alters nothing, and creates nothing from nothing", () => {
    expect(mergeConfigText('{"b": {"y":1,"x":2}}', { set: { b: { x: 2, y: 1 } }, remove: [] })).toEqual({ ok: true, text: '{"b": {"y":1,"x":2}}' });
    expect(mergeConfigText(null, { set: {}, remove: ["a"] })).toEqual({ ok: true, text: "" });
  });

  it("keeps the later seed when combining", () => {
    expect(combineConfigChanges({ set: {}, remove: [], seed: { a: 1 } }, { set: {}, remove: [], seed: { a: 2 } }).seed).toEqual({ a: 2 });
  });
});

describe("migrationConfigChanges (#2122 review)", () => {
  it("sets the keys a migration changed and only fills keys the file lacked", () => {
    const from = { theme: "dark", legacy: true, kept: 1 };
    const to = { theme: "aurora", compact: false, kept: 1 };
    expect(migrationConfigChanges(from, to)).toEqual({
      set: { theme: "aurora" },
      remove: ["legacy"],
      fill: { compact: false },
    });
  });

  it("writes nothing for a migration that changed nothing", () => {
    expect(isEmptyConfigChanges(migrationConfigChanges({ a: 1 }, { a: 1 }))).toBe(true);
  });
});
