import fs from "node:fs";
import path from "node:path";

export const NATIVE_CLEANUP_PREFIX = "tauri-native-cleanup-";
export const STALE_CLEANUP_AGE_MS = 24 * 60 * 60 * 1000;

function processIsAlive(pid: number): boolean {
  try {
    process.kill(pid, 0);
    return true;
  } catch (error) {
    // EPERM means the process exists but belongs to someone else.
    return (error as NodeJS.ErrnoException).code === "EPERM";
  }
}

/**
 * Removes `tauri-native-cleanup-*` directories that a previous run retained
 * ("native worker ended without confirming process exit") and nobody revisited.
 * Fresh directories keep their retention reason; so does any directory holding
 * a marker (`<workerPid>-<uuid>.json`) whose worker is still alive. Every error
 * is swallowed: a sweep must never fail the run it precedes. Returns the
 * removed directories.
 */
export function sweepStaleNativeCleanupDirectories(
  root: string,
  options: { now?: number; maxAgeMs?: number; isProcessAlive?: (pid: number) => boolean } = {},
): string[] {
  const { now = Date.now(), maxAgeMs = STALE_CLEANUP_AGE_MS, isProcessAlive = processIsAlive } = options;
  const removed: string[] = [];
  let names: string[];
  try {
    names = fs.readdirSync(root);
  } catch {
    return removed;
  }
  for (const name of names.filter((entry) => entry.startsWith(NATIVE_CLEANUP_PREFIX))) {
    const directory = path.join(root, name);
    try {
      const stat = fs.lstatSync(directory);
      if (!stat.isDirectory() || now - stat.mtimeMs < maxAgeMs) continue;
      const workerPids = fs.readdirSync(directory).flatMap((entry) => {
        const pid = /^(\d+)-.*\.json$/.exec(entry)?.[1];
        return pid ? [Number(pid)] : [];
      });
      if (workerPids.some(isProcessAlive)) continue;
      fs.rmSync(directory, { recursive: true, force: true });
      removed.push(directory);
    } catch {
      // Leave anything we cannot inspect or remove.
    }
  }
  return removed;
}
