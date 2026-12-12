/**
 * A JSON config object written as per-key merges (#2130): `folder-views.json`
 * and `manual-hidden.json`, each mapping a folder path to that folder's entry.
 *
 * Other writers (other windows, the native shell, sync tools) change other
 * folders of the same file, so a save sends only the folders this window
 * changed (`config-merge-sync`, as settings do, #2093). The file is the truth:
 * reads are queued with this window's writes and adopted, a missing file
 * means no entries (deleting it is a reset), and a folder removed elsewhere
 * stays removed. Folders changed here stay at their live values in every
 * adopted read until a write confirms them. A file that is not a JSON object
 * is never adopted or overwritten; the change is retried with backoff.
 *
 * The store keeps its rune state and hands accessors in; the localStorage
 * cache only paints the first frame before the file loads.
 */

import { applyConfigChanges, changedConfigKeys, configChangesForKeys } from "$lib/domain/config-changes";
import { createConfigMergeSync } from "./config-merge-sync";
import { savePersisted } from "./persisted";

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
  /** Adopt the file as it is now (startup and the config watcher). */
  reload(): Promise<void>;
}

/** The file's text as a JSON object ("" is a missing file: no entries), or
 *  null when it is not one. A leading UTF-8 BOM is accepted. */
function parseConfigObject(text: string): ConfigObject | null {
  if (text === "") return {};
  try {
    const parsed: unknown = JSON.parse(text.replace(/^﻿/, ""));
    return parsed !== null && typeof parsed === "object" && !Array.isArray(parsed) ? (parsed as ConfigObject) : null;
  } catch {
    return null;
  }
}

export function createKeyedConfigDocument<T extends ConfigObject>(
  o: KeyedConfigDocumentOptions<T>,
): KeyedConfigDocument<T> {
  const sync = createConfigMergeSync({ filename: o.file, document: o.get, adopt, seed: false });

  function replace(next: T): void {
    o.set(next);
    savePersisted(o.key, next);
  }

  /** Adopt file text, keeping the folders this window has not written yet. */
  function adopt(text: string): void {
    const parsed = parseConfigObject(text);
    if (!parsed) return;
    const next = applyConfigChanges(parsed, configChangesForKeys(sync.dirtyKeys(), o.get())) as T;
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
    async reload() {
      const text = await sync.read();
      if (text !== null) adopt(text);
    },
  };
}
