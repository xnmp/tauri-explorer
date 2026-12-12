/**
 * The per-key merge writer behind settings saves (#2093, #2122 review): dirty
 * keys stay dirty until a write confirms them, every merge carries the
 * writer's document as its seed, and a failed write is retried with backoff
 * without waiting for another change.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ConfigChanges } from "$lib/domain/config-changes";

const sent: ConfigChanges[] = [];
let fail = false;
const held: Array<() => void> = [];
let hold = false;

vi.mock("$lib/api/config", async (importOriginal) => ({
  ...(await importOriginal<Record<string, unknown>>()),
  mergeConfigFile: (_filename: string, changes: ConfigChanges) => {
    sent.push(changes);
    const reply = () => (fail ? { ok: false, error: "sharing violation" } : { ok: true, data: JSON.stringify(changes.set) });
    return hold ? new Promise((resolve) => held.push(() => resolve(reply()))) : Promise.resolve(reply());
  },
}));

async function freshSync(document: () => Record<string, unknown>) {
  vi.resetModules();
  const { createConfigMergeSync } = await import("$lib/state/config-merge-sync");
  const adopted: string[] = [];
  const sync = createConfigMergeSync({ filename: "sync-test.json", document, adopt: (text) => adopted.push(text), seed: true });
  return { sync, adopted };
}

beforeEach(() => {
  sent.length = 0;
  held.length = 0;
  fail = false;
  hold = false;
});

afterEach(() => {
  vi.useRealTimers();
});

describe("createConfigMergeSync", () => {
  it("sends only dirty keys, seeded with the whole document, and adopts the written text", async () => {
    const { sync, adopted } = await freshSync(() => ({ a: 1, b: 2 }));
    sync.markDirty(["a"]);
    sync.flush();
    await vi.waitFor(() => expect(adopted).toHaveLength(1));
    expect(sent).toEqual([{ set: { a: 1 }, remove: [], seed: { a: 1, b: 2 } }]);
    expect([...sync.dirtyKeys()]).toEqual([]);
  });

  it("keeps a key dirty when it changed again while its write was in flight", async () => {
    const doc: Record<string, unknown> = { a: 1 };
    const { sync, adopted } = await freshSync(() => ({ ...doc }));
    hold = true;
    sync.markDirty(["a"]);
    sync.flush();
    doc.a = 2;
    sync.markDirty(["a"]);
    sync.flush();
    hold = false;
    held.shift()!();
    await vi.waitFor(() => expect(adopted.length).toBeGreaterThan(0));
    await vi.waitFor(() => expect(sent.at(-1)?.set).toEqual({ a: 2 }));
    await vi.waitFor(() => expect([...sync.dirtyKeys()]).toEqual([]));
  });

  it("a retry that falls due while a one-off write is in flight still sends the dirty key", async () => {
    vi.useFakeTimers();
    const { sync } = await freshSync(() => ({ a: 1, b: 2 }));
    fail = true;
    sync.markDirty(["a"]);
    sync.flush();
    await vi.advanceTimersByTimeAsync(0);
    // A cache promotion goes out and is still in flight when the retry fires.
    fail = false;
    hold = true;
    sync.writeOnce({ set: {}, remove: [], fill: { b: 2 } });
    await vi.advanceTimersByTimeAsync(1_000);
    expect(sent).toHaveLength(2);
    hold = false;
    held.shift()!();
    await vi.advanceTimersByTimeAsync(0);

    expect(sent.at(-1)?.set).toEqual({ a: 1 });
    expect([...sync.dirtyKeys()]).toEqual([]);
  });

  it("without seed, a merge carries only the changed keys", async () => {
    vi.resetModules();
    const { createConfigMergeSync } = await import("$lib/state/config-merge-sync");
    const sync = createConfigMergeSync({ filename: "sync-test.json", document: () => ({ a: 1, b: 2 }), adopt: () => {}, seed: false });
    sync.markDirty(["a"]);
    sync.flush();
    await vi.waitFor(() => expect(sent).toHaveLength(1));
    expect(sent).toEqual([{ set: { a: 1 }, remove: [] }]);
  });

  it("retries a failed write with backoff until it lands", async () => {
    vi.useFakeTimers();
    const { sync, adopted } = await freshSync(() => ({ a: 1 }));
    fail = true;
    sync.markDirty(["a"]);
    sync.flush();
    await vi.advanceTimersByTimeAsync(0);
    expect(sent).toHaveLength(1);
    await vi.advanceTimersByTimeAsync(1_000);
    expect(sent).toHaveLength(2);
    fail = false;
    await vi.advanceTimersByTimeAsync(2_000);
    expect(sent).toHaveLength(3);
    expect(adopted).toHaveLength(1);
    expect([...sync.dirtyKeys()]).toEqual([]);
  });

  it("sends a one-off write once, even when it fails, and nothing for an empty change", async () => {
    vi.useFakeTimers();
    const { sync } = await freshSync(() => ({ a: 1 }));
    sync.writeOnce({ set: {}, remove: [] });
    fail = true;
    sync.writeOnce({ set: {}, remove: [], fill: { a: 1 } });
    await vi.advanceTimersByTimeAsync(60_000);
    expect(sent).toHaveLength(1);
  });
});
