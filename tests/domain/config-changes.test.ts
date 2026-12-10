/** Per-key config changes (#2093): the pure half of settings merge writes. */
import { describe, it, expect } from "vitest";
import {
  applyConfigChanges,
  canonicalJson,
  changedConfigKeys,
  combineConfigChanges,
  configChangesForKeys,
  isEmptyConfigChanges,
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

