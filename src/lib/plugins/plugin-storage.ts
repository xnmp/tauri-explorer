/**
 * Plugin storage: `plugin.<id>.json` written as per-key merges (#2093).
 * Split out of `api.ts` (file-size budget); the plugin API re-exports the
 * `PluginStorage` type.
 */

import { readConfigFile } from "$lib/api/config";
import { mergeConfigQueued } from "$lib/state/persisted";
import { applyConfigChanges, changedConfigKeys, configChangesForKeys } from "$lib/domain/config-changes";

/**
 * Plugin-scoped JSON storage, persisted as `plugin.<id>.json`.
 *
 * Writes are per-key merges (#2093): `set` sends the top-level keys that
 * differ from the document this storage last read (`get`) or wrote, so keys
 * another window or the user changed meanwhile survive. Without a prior
 * `get`, `set` writes its keys and removes none. Subscribers receive the
 * file's merged document after a successful write.
 */
export interface PluginStorage {
  get(): Promise<Record<string, unknown>>;
  set(value: Record<string, unknown>): Promise<void>;
  /** Acknowledged saves reject when native persistence fails. */
  setChecked?(value: Record<string, unknown>): Promise<void>;
  subscribe?(listener: (value: Record<string,unknown>)=>void): ()=>void;
}

/**
 * Plugin-scoped storage backed by `plugin.<id>.json` via the config commands.
 *
 * `set` takes the plugin's whole document but writes only the keys that
 * differ from the document as this storage last read or wrote it (#2093):
 * another window, the native shell or the user may have changed other keys
 * of the file meanwhile, and those survive. Keys whose write failed stay
 * pending and go out with the next `set`.
 */
export function createPluginStorage(pluginId: string): PluginStorage {
  const filename = `plugin.${pluginId}.json`;
  const listeners = new Set<(value:Record<string,unknown>)=>void>();
  let revision = 0;
  /** The document as last read or written; `null` until either happens, and
   *  then a `set` writes every key it holds and removes none. */
  let known: Record<string, unknown> | null = null;
  /** Keys of the latest document the file may not hold yet, each with the
   *  revision of its latest change. */
  const unsaved = new Map<string, number>();
  function notify(value: Record<string,unknown>) { for(const listener of listeners) { try { listener(structuredClone(value)); } catch(error) { console.error("[plugins] storage subscriber failed",error); } } }
  function parseDocument(text: string): Record<string, unknown> | null {
    try {
      const parsed: unknown = JSON.parse(text);
      return parsed && typeof parsed === "object" && !Array.isArray(parsed) ? parsed as Record<string, unknown> : null;
    } catch {
      return null;
    }
  }
  /** The latest document a `set` was given. */
  let latest: Record<string, unknown> = {};
  async function save(value: Record<string, unknown>, rejectOnFailure: boolean): Promise<void> {
    const current = ++revision;
    const document = JSON.parse(JSON.stringify(value)) as Record<string, unknown>;
    for (const key of changedConfigKeys(known ?? {}, document)) unsaved.set(key, current);
    known = document;
    latest = document;
    const sent = new Map(unsaved);
    if (sent.size === 0) {
      if (current === revision) notify(document);
      return;
    }
    // The whole document seeds a missing or blank file (#2122 review).
    const changes = { ...configChangesForKeys(sent.keys(), document), seed: document };
    const written = await mergeConfigQueued(filename, changes, filename, rejectOnFailure);
    if (written === null) return;
    for (const [key, sentRevision] of sent) if (unsaved.get(key) === sentRevision) unsaved.delete(key);
    // From now on the file as written is what a later `set` is compared with
    // (it is what subscribers receive), with keys still on their way kept at
    // the plugin's latest values. Comparing with the plugin's own document
    // would read an outside key it never saw as one it removed or reverted.
    const merged = parseDocument(written);
    if (merged) known = applyConfigChanges(merged, configChangesForKeys(unsaved.keys(), latest));
    if (current === revision) notify(merged ?? document);
  }
  return {
    async get(): Promise<Record<string, unknown>> {
      const result = await readConfigFile(filename);
      // Missing or corrupt file — treat as empty. A failed read leaves what
      // the file holds unknown, so the next `set` removes nothing.
      const parsed = result.ok && result.data ? parseDocument(result.data) ?? {} : {};
      known = result.ok ? parsed : null;
      return structuredClone(parsed);
    },
    set(value: Record<string, unknown>): Promise<void> {
      return save(value, false);
    },
    setChecked(value: Record<string, unknown>): Promise<void> {
      return save(value, true);
    },
    subscribe(listener) { listeners.add(listener); return ()=>listeners.delete(listener); },
  };
}
