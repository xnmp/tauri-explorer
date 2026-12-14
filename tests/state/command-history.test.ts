/**
 * Palette command history lives in the shared history store (#2178), here the
 * mock backend's `list_command_history` / `record_command_access`. A fresh
 * module import stands in for a new window: it starts with no history and
 * must recover everything from the store, never from `localStorage`.
 */
import { beforeEach, describe, expect, it, vi } from "vitest";
import { MOCK_LOCAL_KEYS } from "$lib/api/mock-control";
import { sanitizeCommandHistory, type CommandHistoryEntry } from "$lib/domain/history";

const LEGACY_KEY = "command-frecency";
const NOW = 1_000_000_000_000;
const HOUR = 3_600_000;

async function openWindow() {
  vi.resetModules();
  const commands = await import("$lib/state/commands.svelte");
  for (const id of ["t.recent", "t.frequent", "t.old", "t.stale"]) {
    commands.registerCommand({ id, scope: "window", label: id, category: "general", handler: () => {} });
  }
  commands.registerCommand({ id: "t.gated", scope: "window", label: "gated", category: "general", handler: () => {}, when: () => false });
  return commands;
}
const ranked = (commands: Awaited<ReturnType<typeof openWindow>>) => commands.getCommandsByFrecency().map((command) => command.id);
const stored = (): CommandHistoryEntry[] => JSON.parse(localStorage.getItem(MOCK_LOCAL_KEYS.commandHistory) ?? "[]");

/** Scores at NOW: recent 1.0, frequent 3 × 1/6 = 0.5, old 1/100; stale and
 * unknown/gated commands never rank. */
const HISTORY: CommandHistoryEntry[] = [
  { id: "t.old", accesses: [NOW - 99 * HOUR] },
  { id: "t.gated", accesses: [NOW, NOW] },
  { id: "t.frequent", accesses: [NOW - 5 * HOUR, NOW - 5 * HOUR, NOW - 5 * HOUR] },
  { id: "t.unregistered", accesses: [NOW, NOW, NOW] },
  { id: "t.recent", accesses: [NOW] },
  { id: "t.stale", accesses: [] },
];
const EXPECTED_ORDER = ["t.recent", "t.frequent", "t.old"];

beforeEach(() => {
  vi.useFakeTimers({ toFake: ["Date"] });
  vi.setSystemTime(NOW);
  localStorage.removeItem(LEGACY_KEY);
  localStorage.removeItem(MOCK_LOCAL_KEYS.commandHistory);
});

describe("shared command history (#2178)", () => {
  it("imports legacy localStorage history into an empty store once, ranking it unchanged", async () => {
    localStorage.setItem(LEGACY_KEY, JSON.stringify(HISTORY));
    const first = await openWindow();
    await first.refreshCommandHistory();
    expect(ranked(first)).toEqual(EXPECTED_ORDER);
    expect(first.getCommandFrecencyScore("t.frequent")).toBeCloseTo(0.5);
    expect(localStorage.getItem(LEGACY_KEY)).toBeNull();

    const second = await openWindow();
    expect(ranked(second)).toEqual([]);
    await second.refreshCommandHistory();
    expect(ranked(second)).toEqual(EXPECTED_ORDER);
  });

  it("an existing store history wins over a legacy key, which is still dropped", async () => {
    localStorage.setItem(MOCK_LOCAL_KEYS.commandHistory, JSON.stringify([{ id: "t.old", accesses: [NOW - HOUR] }]));
    localStorage.setItem(LEGACY_KEY, JSON.stringify(HISTORY));
    const commands = await openWindow();
    await commands.refreshCommandHistory();
    expect(ranked(commands)).toEqual(["t.old"]);
    expect(localStorage.getItem(LEGACY_KEY)).toBeNull();
  });

  it("running a command records it in the store, where another window finds it", async () => {
    const commands = await openWindow();
    expect(await commands.executeCommand("t.old")).toBe(true);
    expect(ranked(commands)).toEqual(["t.old"]);
    await commands.refreshCommandHistory();
    expect(stored()).toEqual([{ id: "t.old", accesses: [NOW] }]);
    expect(localStorage.getItem(LEGACY_KEY)).toBeNull();

    const other = await openWindow();
    await other.refreshCommandHistory();
    expect(ranked(other)).toEqual(["t.old"]);
  });

  it("a command run before the first refresh lands after the legacy import, not instead of it", async () => {
    localStorage.setItem(LEGACY_KEY, JSON.stringify(HISTORY));
    const commands = await openWindow();
    await commands.executeCommand("t.stale");
    await commands.refreshCommandHistory();
    expect(ranked(commands)).toEqual(["t.recent", "t.stale", "t.frequent", "t.old"]);
    expect(stored().find((entry) => entry.id === "t.stale")?.accesses).toEqual([NOW]);
  });
});

describe("sanitizeCommandHistory", () => {
  it("rejects malformed documents and entries", () => {
    for (const value of [null, undefined, "x", 3, { id: "a" }]) expect(sanitizeCommandHistory(value)).toEqual([]);
    expect(sanitizeCommandHistory([
      null, { id: 3, accesses: [1] }, { id: "", accesses: [1] }, { id: "a\0b", accesses: [1] },
      { id: "x".repeat(4097), accesses: [1] }, { id: "no-array", accesses: "1" },
      { id: "ok", accesses: [null, -1, Infinity, "2", 5], extra: true },
    ])).toEqual([{ id: "ok", accesses: [5] }]);
  });

  it("keeps the store's bounds: 100 commands, the latest 10 accesses each", () => {
    const value = Array.from({ length: 150 }, (_, index) => ({ id: `c${index}`, accesses: Array.from({ length: 15 }, (_, time) => time) }));
    const history = sanitizeCommandHistory(value);
    expect(history).toHaveLength(100);
    expect(history[0].accesses).toEqual([5, 6, 7, 8, 9, 10, 11, 12, 13, 14]);
  });
});
