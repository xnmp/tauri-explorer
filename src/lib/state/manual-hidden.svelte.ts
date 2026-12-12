/**
 * Manually-hidden entry registry.
 *
 * Per-folder list of names the user has explicitly hidden from view via the
 * file/folder context menu. Independent of dotfile hiding (Show Hidden Files);
 * controlled by a separate setting `showManuallyHidden` that, when on, reveals
 * hidden entries dimmed.
 */

import { createKeyedConfigDocument } from "./keyed-config-document";
import { loadPersisted } from "./persisted";
import { toForwardSlashes } from "$lib/domain/path";

const STORAGE_KEY = "explorer-manual-hidden";
const CONFIG_FILENAME = "manual-hidden.json";

/** Map from folder path to a set of hidden entry names within that folder. */
type HiddenMap = Record<string, string[]>;

/**
 * Canonical map key for a folder path. Callers pass folder paths from mixed
 * sources — `parentDir()` (which emits forward slashes) when hiding, and the
 * raw backend `currentPath` (native backslashes on Windows) when filtering.
 * Without normalization the same folder produces two different keys on
 * Windows, so a hidden entry is stored under one and never found under the
 * other. Normalize separators so the key is stable across both.
 */
function folderKey(folderPath: string): string {
  return toForwardSlashes(folderPath);
}

function createManualHiddenStore() {
  let raw = $state<HiddenMap>(loadPersisted(STORAGE_KEY, {}));

  // Other writers (windows, the native shell) change other folders of the
  // same file, so saves are per-folder merges (#2130).
  const configDoc = createKeyedConfigDocument<HiddenMap>({
    file: CONFIG_FILENAME,
    key: STORAGE_KEY,
    get: () => raw,
    set: (next) => (raw = next),
  });

  const init = configDoc.init;

  /** Re-read another writer's hides without reverting this window's unsaved ones. */
  const reloadFromDisk = configDoc.reload;

  function namesIn(folderPath: string): Set<string> {
    return new Set(raw[folderKey(folderPath)] ?? []);
  }

  function isHidden(folderPath: string, name: string): boolean {
    return (raw[folderKey(folderPath)] ?? []).includes(name);
  }

  function hide(folderPath: string, names: string[]): void {
    if (names.length === 0) return;
    const key = folderKey(folderPath);
    const existing = new Set(raw[key] ?? []);
    for (const n of names) existing.add(n);
    configDoc.commit({ ...raw, [key]: [...existing].sort() });
  }

  function unhide(folderPath: string, names: string[]): void {
    const key = folderKey(folderPath);
    const existing = raw[key];
    if (!existing) return;
    const remove = new Set(names);
    const next = existing.filter((n) => !remove.has(n));
    const updated = { ...raw };
    if (next.length === 0) delete updated[key];
    else updated[key] = next;
    configDoc.commit(updated);
  }

  return {
    get state() { return raw; },
    init,
    reloadFromDisk,
    namesIn,
    isHidden,
    hide,
    unhide,
  };
}

export const manualHiddenStore = createManualHiddenStore();
