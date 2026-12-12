/**
 * Per-key merge writes of one config file (#2093).
 *
 * A config file has other writers: other windows, the native shell, the
 * user's editor, sync tools. A writer therefore sends only the keys it
 * changed, and the platform merges them into the file as it is now. The keys
 * stay dirty until a write confirms them, each with the revision of its
 * latest change, so a key changed again while its write was in flight is sent
 * again. A failed write (sharing violation, a corrupt file, contention) is
 * retried with backoff until it lands, not only on the next change.
 *
 * Every merge carries the writer's whole document as `seed`: a file that is
 * missing or blank (a fresh install, deleted while running) gets every key,
 * not just the changed ones (#2122 review).
 */

import { configChangesForKeys, isEmptyConfigChanges, type ConfigChanges } from "$lib/domain/config-changes";
import { configWriteActivity, mergeConfigQueued } from "./persisted";

export interface ConfigMergeSyncOptions {
  filename: string;
  /** The writer's whole document now: the values of dirty keys and the seed. */
  document(): Record<string, unknown>;
  /** Adopt the file text a merge wrote; it holds every other writer's keys. */
  adopt(content: string): void;
}

export interface ConfigMergeSync {
  /** Record keys this writer changed; `flush` sends them. */
  markDirty(keys: readonly string[]): void;
  /** Send every dirty key the file has not confirmed. */
  flush(): void;
  /** Flush dirty keys unless a write is already carrying them. */
  flushIfIdle(): void;
  /** A write that is not a change of this writer's (a migration stamp, a
   *  cache promoted into a missing file): sent once, never retried. */
  writeOnce(changes: ConfigChanges): void;
  /** Keys changed here that the file may not hold yet. */
  dirtyKeys(): IterableIterator<string>;
}

const RETRY_BASE_MS = 1_000;
const RETRY_MAX_MS = 30_000;

export function createConfigMergeSync(options: ConfigMergeSyncOptions): ConfigMergeSync {
  const { filename, document, adopt } = options;
  const dirty = new Map<string, number>();
  let revision = 0;
  let retryTimer: ReturnType<typeof setTimeout> | undefined;
  let failedFlushes = 0;

  function merge(changes: ConfigChanges): Promise<string | null> {
    return mergeConfigQueued(filename, { ...changes, seed: document() });
  }

  function scheduleRetry(): void {
    if (retryTimer !== undefined) return;
    const delay = Math.min(RETRY_MAX_MS, RETRY_BASE_MS * 2 ** failedFlushes);
    failedFlushes += 1;
    retryTimer = setTimeout(() => {
      retryTimer = undefined;
      flushIfIdle();
    }, delay);
  }

  function flushIfIdle(): void {
    if (dirty.size > 0 && !configWriteActivity(filename).pending) flush();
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
      flushIfIdle();
    });
  }

  return {
    markDirty(keys) {
      if (keys.length === 0) return;
      const current = ++revision;
      for (const key of keys) dirty.set(key, current);
    },
    flush,
    flushIfIdle,
    writeOnce(changes) {
      if (isEmptyConfigChanges(changes)) return;
      void merge(changes).then((content) => {
        if (content !== null) adopt(content);
        // A retry that fell due while this write was in flight found the file
        // busy and did nothing; send what it would have sent (#2130 review).
        flushIfIdle();
      });
    },
    dirtyKeys: () => dirty.keys(),
  };
}
