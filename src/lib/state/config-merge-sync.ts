/**
 * Per-key merge writes, and reads, of one config file (#2093, #2130).
 *
 * A config file has other writers: other windows, the native shell, the
 * user's editor, sync tools. A writer therefore sends only the keys it
 * changed, and the platform merges them into the file as it is now. The keys
 * stay dirty until a write confirms them, each with the revision of its
 * latest change, so a key changed again while its write was in flight is sent
 * again. A failed write (sharing violation, a corrupt file, contention) is
 * retried with backoff until it lands, not only on the next change.
 *
 * Reads are empty merges in the same per-file queue as the writes
 * (`mergeConfigQueued`), so a read never overlaps this window's own write and
 * results arrive in file order: no race checks, no echo checks.
 *
 * With `seed`, every merge carries the writer's whole document: a file that
 * is missing or blank gets every key, not just the changed ones (settings:
 * the migration stamp, #2122 review).
 */

import { configChangesForKeys, isEmptyConfigChanges, type ConfigChanges } from "$lib/domain/config-changes";
import { mergeConfigQueued } from "./persisted";

export interface ConfigMergeSyncOptions {
  filename: string;
  /** The writer's whole document now: the values of dirty keys and the seed. */
  document(): Record<string, unknown>;
  /** Adopt the file text a merge wrote; it holds every other writer's keys. */
  adopt(content: string): void;
  /** Whether a missing or blank file starts from the whole document. Without
   *  it, a deleted file is a reset and a blank one is refused. */
  seed: boolean;
}

export interface ConfigMergeSync {
  /** Record keys this writer changed; `flush` sends them. */
  markDirty(keys: readonly string[]): void;
  /** Send every dirty key the file has not confirmed. */
  flush(): void;
  /** A write that is not a change of this writer's (a migration stamp, a
   *  cache promoted into a missing file): sent once, never retried. Resolves
   *  true once the file holds it. */
  writeOnce(changes: ConfigChanges): Promise<boolean>;
  /** The file's text after this window's queued writes: "" for a missing
   *  file, null when it cannot be read or is not a JSON object. */
  read(): Promise<string | null>;
  /** Keys changed here that the file may not hold yet. */
  dirtyKeys(): IterableIterator<string>;
}

const RETRY_BASE_MS = 1_000;
const RETRY_MAX_MS = 30_000;

export function createConfigMergeSync(options: ConfigMergeSyncOptions): ConfigMergeSync {
  const { filename, document, adopt, seed } = options;
  const dirty = new Map<string, number>();
  let revision = 0;
  let retryTimer: ReturnType<typeof setTimeout> | undefined;
  let failedFlushes = 0;

  function merge(changes: ConfigChanges): Promise<string | null> {
    return mergeConfigQueued(filename, seed ? { ...changes, seed: document() } : changes);
  }

  function scheduleRetry(): void {
    if (retryTimer !== undefined) return;
    const delay = Math.min(RETRY_MAX_MS, RETRY_BASE_MS * 2 ** failedFlushes);
    failedFlushes += 1;
    retryTimer = setTimeout(() => {
      retryTimer = undefined;
      flush();
    }, delay);
  }

  function flush(): void {
    if (dirty.size === 0) return;
    const sent = new Map(dirty);
    void merge(configChangesForKeys(sent.keys(), document())).then((content) => {
      if (content === null) {
        scheduleRetry();
        return;
      }
      failedFlushes = 0;
      for (const [key, sentRevision] of sent) {
        if (dirty.get(key) === sentRevision) dirty.delete(key);
      }
      adopt(content);
    });
  }

  return {
    markDirty(keys) {
      if (keys.length === 0) return;
      const current = ++revision;
      for (const key of keys) dirty.set(key, current);
    },
    flush,
    writeOnce(changes) {
      if (isEmptyConfigChanges(changes)) return Promise.resolve(true);
      return merge(changes).then((content) => {
        if (content === null) return false;
        adopt(content);
        return true;
      });
    },
    // No seed: a read never writes.
    read: () => mergeConfigQueued(filename, { set: {}, remove: [] }),
    dirtyKeys: () => dirty.keys(),
  };
}
