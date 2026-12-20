import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { sweepStaleNativeCleanupDirectories } from "../../e2e-tauri/native-qualification/stale-cleanup-sweep";

const DAY = 24 * 60 * 60 * 1000;
const NOW = Date.UTC(2026, 11, 21);
let root: string;

function makeDir(name: string, ageMs: number, markerPid?: number): string {
  const dir = path.join(root, name);
  fs.mkdirSync(dir);
  if (markerPid !== undefined) {
    fs.writeFileSync(path.join(dir, `${markerPid}-abc.json`), '{"message":"native worker ended without confirming process exit"}');
  }
  const when = new Date(NOW - ageMs);
  fs.utimesSync(dir, when, when);
  return dir;
}

describe("sweepStaleNativeCleanupDirectories", () => {
  beforeEach(() => { root = fs.mkdtempSync(path.join(os.tmpdir(), "native-sweep-")); });
  afterEach(() => fs.rmSync(root, { recursive: true, force: true }));
  const sweep = (alive: (pid: number) => boolean = () => false) =>
    sweepStaleNativeCleanupDirectories(root, { now: NOW, isProcessAlive: alive });

  it("removes old directories whose worker is gone", () => {
    const dir = makeDir("tauri-native-cleanup-old", 2 * DAY, 4242);
    expect(sweep()).toEqual([dir]);
    expect(fs.existsSync(dir)).toBe(false);
  });

  it("removes old directories without markers", () => {
    const dir = makeDir("tauri-native-cleanup-empty", 2 * DAY);
    sweep();
    expect(fs.existsSync(dir)).toBe(false);
  });

  it("keeps fresh directories so their retention reason survives", () => {
    const dir = makeDir("tauri-native-cleanup-fresh", DAY / 2, 4242);
    expect(sweep()).toEqual([]);
    expect(fs.existsSync(dir)).toBe(true);
  });

  it("keeps old directories whose worker is still alive", () => {
    const dir = makeDir("tauri-native-cleanup-live", 2 * DAY, 4242);
    expect(sweep((pid) => pid === 4242)).toEqual([]);
    expect(fs.existsSync(dir)).toBe(true);
  });

  it("never touches other names, files, or a missing root", () => {
    const other = makeDir("my-project", 30 * DAY);
    const file = path.join(root, "tauri-native-cleanup-file");
    fs.writeFileSync(file, "x");
    fs.utimesSync(file, new Date(NOW - 30 * DAY), new Date(NOW - 30 * DAY));
    expect(sweep()).toEqual([]);
    expect(fs.existsSync(other) && fs.existsSync(file)).toBe(true);
    expect(sweepStaleNativeCleanupDirectories(path.join(root, "missing"))).toEqual([]);
  });

  it("treats the current process as alive by default", () => {
    const dir = makeDir("tauri-native-cleanup-self", 2 * DAY, process.pid);
    expect(sweepStaleNativeCleanupDirectories(root, { now: NOW })).toEqual([]);
    expect(fs.existsSync(dir)).toBe(true);
  });
});
