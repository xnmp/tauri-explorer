/**
 * A JSON config object whose top-level keys are written as per-key merges,
 * mirrored into a localStorage cache (#2130).
 *
 * `folder-views.json` and `manual-hidden.json` map a folder path to that
 * folder's entry. They have other writers: other windows, the native shell
 * (which merges them per folder too), sync tools. A save therefore sends only
 * the folders this window changed through `config-merge-sync`, the same seam
 * settings use (#2093): the platform merges them into the file as it is now,
 * under its lock, and a missing or blank file takes the whole document as
 * seed. Changed keys stay dirty until a write confirms them; a re-read of the
 * file (startup, the config watcher, a merge's returned text) never reverts a
 * dirty key. A file that is not a JSON object is refused and left for the
 * user to fix; the change is retried with backoff and after a readable reload.
 *
 * The store keeps its rune state and hands accessors in, so reactivity stays
 * in the store. `bookmarks.json` (an array) still goes through
 * `config-document.ts`.
 */

import { readConfigFile } from "$lib/api/config";
import {
  applyConfigChanges,
  canonicalJson,
  changedConfigKeys,
  configChangesForKeys,
} from "$lib/domain/config-changes";
import { decideConfigReload, type ConfigReloadReason } from "$lib/domain/config-reload";
import { createConfigMergeSync } from "./config-merge-sync";
import { configWriteActivity, configWriteRaced, savePersisted } from "./persisted";

type ConfigObject = Record<string, unknown>;

export interface KeyedConfigDocumentOptions<T extends ConfigObject> {
  /** Config-dir-relative filename, e.g. `folder-views.json`. */
  file: string;
  /** localStorage cache key. */
  key: string;
  /** The store's live value, and how to replace it. */
  get: () => T;
  set: (value: T) => void;
}

export interface KeyedConfigDocument<T> {
  /** Replace the live value and write the keys that changed. */
  commit(next: T): void;
  /** Adopt the file, or promote the cache into a missing or blank one. */
  init(): Promise<void>;
  /** Adopt an outside edit, keeping keys this window has not written yet. */
  reload(): Promise<ConfigReloadReason>;
}

/** The file's text as a JSON object, or null when it is not one. A leading
 *  UTF-8 BOM is accepted, as the platform writer accepts it. */
function parseConfigObject(text: string): ConfigObject | null {
  try {
    const parsed: unknown = JSON.parse(text.replace(/^\uFEFF/, ""));
    return parsed !== null && typeof parsed === "object" && !Array.isArray(parsed) ? (parsed as ConfigObject) : null;
  } catch {
    return null;
  }
}

export function createKeyedConfigDocument<T extends ConfigObject>(
  o: KeyedConfigDocumentOptions<T>,
): KeyedConfigDocument<T> {
  const { file, key } = o;
  const sync = createConfigMergeSync({ filename: file, document: () => o.get(), adopt });
  // Reads in start order. One that finishes after a later read was applied
  // holds older text and is dropped (a slow startup read behind a watcher
  // reload, #2130 review).
  let readsStarted = 0;
  let readApplied = 0;

  /** Whether the read numbered `read` is newer than any read applied; marks it applied. */
  function claimRead(read: number): boolean {
    if (read < readApplied) return false;
    readApplied = read;
    return true;
  }

  /** The file's document with this window's unconfirmed keys at their live values. */
  function withDirty(fileDocument: ConfigObject): T {
    return applyConfigChanges(fileDocument, configChangesForKeys(sync.dirtyKeys(), o.get())) as T;
  }

  function replace(next: T): void {
    o.set(next);
    savePersisted(key, next);
  }

  /** Adopt the text a merge wrote: it holds every other writer's keys, which
   *  a watcher reload overlapping the write would refuse and its echo skip. */
  function adopt(content: string): void {
    const parsed = parseConfigObject(content);
    if (!parsed) return;
    const next = withDirty(parsed);
    if (changedConfigKeys(next, o.get()).length > 0) replace(next);
  }

  return {
    commit(next) {
      const keys = changedConfigKeys(o.get(), next);
      if (keys.length === 0) return;
      replace(next);
      sync.markDirty(keys);
      sync.flush();
    },

    async init() {
      const read = ++readsStarted;
      const beforeRead = configWriteActivity(file);
      const result = await readConfigFile(file);
      if (result.ok && result.data.trim() !== "") {
        const parsed = parseConfigObject(result.data);
        // Not a JSON object: leave it for the user to fix rather than promote
        // the cache into it. Memory keeps the cache; a reload adopts the fix.
        if (!parsed) return;
        // A write of ours overlapped the read, so the text may predate it. The
        // merge's own result, adopted when it lands, is newer; a failed merge
        // is retried and adopted then.
        if (!configWriteRaced(file, beforeRead) && claimRead(read)) replace(withDirty(parsed));
        sync.flushIfIdle();
        return;
      }
      // Missing, blank or unreadable: promote the cache. Fill-only, so a file
      // another writer creates meanwhile keeps its keys; the platform refuses
      // a file it cannot read.
      const cached = o.get();
      if (Object.keys(cached).length > 0) sync.writeOnce({ set: {}, remove: [], fill: cached });
    },

    async reload() {
      // Sampled before the read so a write that starts and finishes inside the
      // read window is still detected.
      const read = ++readsStarted;
      const beforeRead = configWriteActivity(file);
      const result = await readConfigFile(file);
      if (!result.ok) return "unusable";
      if (read < readApplied) return "unchanged";
      const parsed = parseConfigObject(result.data);
      const next = parsed ? withDirty(parsed) : null;
      const decision = decideConfigReload({
        raw: result.data,
        normalized: next ? canonicalJson(next) : null,
        currentNormalized: canonicalJson(o.get()),
        // No byte-echo check: another writer can write exactly the bytes of
        // our last merge (the native shell serializes the same way) after a
        // different value in between (#2130 review). Our own echo compares
        // equal to memory, which adopted the merge's text, and a read that
        // overlaps our write is refused as raced.
        lastWritten: null,
        selfWriteRaced: configWriteRaced(file, beforeRead),
      });
      // A read that reflects the file now (adopted, or already matching
      // memory) supersedes every read started before it.
      const current = decision.reason === "external-change" || decision.reason === "unchanged";
      if (current && claimRead(read) && decision.apply && next) replace(next);
      // A readable file, even one this window already matches: a change whose
      // write failed (say, while the file was corrupt) goes out again now.
      if (decision.reason !== "unusable") sync.flushIfIdle();
      return decision.reason;
    },
  };
}
