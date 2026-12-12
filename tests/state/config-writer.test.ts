/**
 * Tests for the serialized latest-wins config file writer (persisted.ts).
 *
 * Rapid successive saves of the same file must not produce concurrent
 * (interleaving) writes; intermediate contents are skipped (latest wins).
 */
import { describe, it, expect, vi, beforeEach } from "vitest";

interface PendingWrite {
  filename: string;
  data: string;
  resolve: () => void;
  fail: () => void;
}

const pendingWrites: PendingWrite[] = [];

interface PendingMerge {
  filename: string;
  changes: { set: Record<string, unknown>; remove: string[] };
  resolve: (content: string) => void;
  fail: () => void;
}

const pendingMerges: PendingMerge[] = [];

vi.mock("$lib/api/config", () => ({
  mergeConfigFile: vi.fn(
    (filename: string, changes: PendingMerge["changes"]) =>
      new Promise((resolve) => {
        pendingMerges.push({
          filename,
          changes,
          resolve: (content) => resolve({ ok: true, data: content }),
          fail: () => resolve({ ok: false, error: "not a JSON object" }),
        });
      }),
  ),
  writeConfigFile: vi.fn(
    (filename: string, data: string) =>
      new Promise((resolve) => {
        pendingWrites.push({
          filename,
          data,
          resolve: () => resolve({ ok: true, data: undefined }),
          fail: () => resolve({ ok: false, error: "Disk unavailable" }),
        });
      }),
  ),
}));

import { configWriteActivity, lastWrittenConfig, mergeConfigQueued, writeConfigQueued } from "$lib/state/persisted";

beforeEach(() => {
  pendingWrites.length = 0;
  pendingMerges.length = 0;
});

async function flushMicrotasks() {
  await new Promise<void>((r) => setTimeout(r, 0));
}

describe("writeConfigQueued", () => {
  it("writes immediately when nothing is in flight", async () => {
    const done = writeConfigQueued("a.json", "v1");
    await flushMicrotasks();

    expect(pendingWrites).toHaveLength(1);
    expect(pendingWrites[0]).toMatchObject({ filename: "a.json", data: "v1" });

    pendingWrites[0].resolve();
    await done;
  });

  it("serializes writes to the same file, skipping intermediate content (latest wins)", async () => {
    const first = writeConfigQueued("a.json", "v1");
    const second = writeConfigQueued("a.json", "v2");
    const third = writeConfigQueued("a.json", "v3");
    await flushMicrotasks();

    // Only the first write is on disk-in-progress; v2/v3 are queued
    expect(pendingWrites).toHaveLength(1);
    expect(pendingWrites[0].data).toBe("v1");

    pendingWrites[0].resolve();
    await flushMicrotasks();

    // v2 was superseded by v3 before the first write finished
    expect(pendingWrites).toHaveLength(2);
    expect(pendingWrites[1].data).toBe("v3");

    pendingWrites[1].resolve();
    await Promise.all([first, second, third]);
    expect(pendingWrites).toHaveLength(2);
  });

  it("writes to different files independently", async () => {
    writeConfigQueued("a.json", "a1");
    writeConfigQueued("b.json", "b1");
    await flushMicrotasks();

    expect(pendingWrites.map((w) => w.filename)).toEqual(["a.json", "b.json"]);
    pendingWrites.forEach((w) => w.resolve());
  });

  it("accepts new writes after the chain settles", async () => {
    const first = writeConfigQueued("a.json", "v1");
    await flushMicrotasks();
    pendingWrites[0].resolve();
    await first;

    const second = writeConfigQueued("a.json", "v2");
    await flushMicrotasks();
    expect(pendingWrites).toHaveLength(2);
    expect(pendingWrites[1].data).toBe("v2");
    pendingWrites[1].resolve();
    await second;
  });
  it("rejects acknowledged failures while ordinary writes keep their logged-failure behavior", async () => {
    const checked = writeConfigQueued("checked.json", "v1", "checked.json", true);
    const rejected = expect(checked).rejects.toThrow("Disk unavailable");
    pendingWrites[0].fail();
    await rejected;
    const ordinary = writeConfigQueued("ordinary.json", "v1");
    pendingWrites[1].fail();
    await expect(ordinary).resolves.toBeUndefined();
  });

});

describe("mergeConfigQueued (#2093)", () => {
  it("sends one merge at a time and combines the queued ones without dropping any key", async () => {
    const first = mergeConfigQueued("m.json", { set: { a: 1 }, remove: [] });
    const second = mergeConfigQueued("m.json", { set: { b: 1 }, remove: [] });
    const third = mergeConfigQueued("m.json", { set: { a: 2 }, remove: ["b"] });
    await flushMicrotasks();

    expect(pendingMerges.map((m) => m.changes)).toEqual([{ set: { a: 1 }, remove: [] }]);
    expect(configWriteActivity("m.json").pending).toBe(true);
    pendingMerges[0].resolve('{"a":1}');
    await flushMicrotasks();

    expect(pendingMerges[1].changes).toEqual({ set: { a: 2 }, remove: ["b"] });
    pendingMerges[1].resolve('{"a":2}');
    expect(await first).toBe('{"a":1}');
    expect(await second).toBe('{"a":2}');
    expect(await third).toBe('{"a":2}');
    expect(lastWrittenConfig("m.json")).toBe('{"a":2}');
    expect(configWriteActivity("m.json").pending).toBe(false);
  });

  it("keeps different writers' merges apart and in order", async () => {
    mergeConfigQueued("w.json", { set: { a: 1 }, remove: [] }, "one");
    mergeConfigQueued("w.json", { set: { b: 1 }, remove: [] }, "two");
    mergeConfigQueued("w.json", { set: { c: 1 }, remove: [] }, "one");
    await flushMicrotasks();
    pendingMerges[0].resolve("{}");
    await flushMicrotasks();
    pendingMerges[1].resolve("{}");
    await flushMicrotasks();
    pendingMerges[2].resolve("{}");
    expect(pendingMerges.map((m) => Object.keys(m.changes.set)[0])).toEqual(["a", "b", "c"]);
  });

  it("resolves null on failure, or rejects when the caller asked to hear about it", async () => {
    const ordinary = mergeConfigQueued("f.json", { set: { a: 1 }, remove: [] });
    await flushMicrotasks();
    pendingMerges[0].fail();
    expect(await ordinary).toBeNull();

    const checked = mergeConfigQueued("f.json", { set: { a: 1 }, remove: [] }, "f.json", true);
    const rejected = expect(checked).rejects.toThrow("not a JSON object");
    await flushMicrotasks();
    pendingMerges[1].fail();
    await rejected;
    expect(configWriteActivity("f.json").pending).toBe(false);
  });
});
