/**
 * Stores read config files as empty merges, queued with their own writes
 * (`config-merge-sync.read`, #2130). Tests that fake the file through a
 * `readConfigFile` mock route those reads here, so their disk setup keeps
 * working: the answer is the platform's for an empty merge.
 */
import { mergeConfigText, type ConfigChanges } from "$lib/domain/config-changes";

type ReadResult = { ok: boolean; data?: string | null; error?: string };
type ApiText = { ok: true; data: string } | { ok: false; error: string };

/** Whether a merge only reads the file. */
export function isConfigRead(changes: ConfigChanges): boolean {
  return changes.remove.length === 0 && Object.keys(changes.set).length === 0 && !changes.fill && !changes.seed;
}

/** The text an empty merge returns for what `read` reports: "" for a missing
 *  file, an error for an unreadable, blank or non-object one. */
export function readThrough(read: ReadResult): ApiText {
  if (!read.ok) return { ok: false, error: read.error ?? "unreadable" };
  const text = read.data ?? "";
  const merged = mergeConfigText(text === "" ? null : text, { set: {}, remove: [] });
  return merged.ok ? { ok: true, data: merged.text } : { ok: false, error: merged.error };
}

/** `readThrough` as `mergeConfigQueued` resolves it: the text, or null. */
export function queuedReadThrough(read: ReadResult): string | null {
  const result = readThrough(read);
  return result.ok ? result.data : null;
}
