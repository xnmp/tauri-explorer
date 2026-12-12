/**
 * Per-folder view overrides.
 * Issue: tauri-explorer-8762
 *
 * Stores per-folder view preferences (e.g. thumbnail size) that override
 * the global defaults from settings. Persisted to folder-views.json config
 * file (per-folder merges, #2130) with localStorage as synchronous fallback.
 */

import type { ConfigReloadReason } from "$lib/domain/config-reload";
import { createKeyedConfigDocument } from "./keyed-config-document";
import { loadPersisted } from "./persisted";
import type { ThumbnailSize } from "./settings.svelte";

/** View properties that can be overridden per folder */
interface FolderViewOverride {
  thumbnailSize?: ThumbnailSize;
}

type FolderViewMap = Record<string, FolderViewOverride>;

const STORAGE_KEY = "explorer-folder-views";
const CONFIG_FILENAME = "folder-views.json";

function createFolderViewsStore() {
  let views = $state<FolderViewMap>(
    loadPersisted<FolderViewMap>(STORAGE_KEY, {}),
  );

  // Other writers (windows, the native shell) change other folders of the
  // same file, so saves are per-folder merges (#2130).
  const configDoc = createKeyedConfigDocument<FolderViewMap>({
    file: CONFIG_FILENAME,
    key: STORAGE_KEY,
    get: () => views,
    set: (next) => (views = next),
  });

  const init = configDoc.init;

  /** Re-read external folder-view edits without replaying this store's writes. */
  const reloadFromDisk: () => Promise<ConfigReloadReason> = configDoc.reload;

  /** Get the override for a folder, or undefined if none set */
  function get(path: string): FolderViewOverride | undefined {
    return views[path];
  }

  /** Set a view override for a folder (merges with existing) */
  function set(path: string, override: Partial<FolderViewOverride>): void {
    const existing = views[path] ?? {};
    configDoc.commit({ ...views, [path]: { ...existing, ...override } });
  }

  /** Remove all overrides for a folder */
  function remove(path: string): void {
    if (!(path in views)) return;
    const { [path]: _, ...rest } = views;
    configDoc.commit(rest);
  }

  /** Get the effective thumbnail size for a folder (override ?? global default) */
  function getThumbnailSize(
    path: string,
    globalDefault: ThumbnailSize,
  ): ThumbnailSize {
    return views[path]?.thumbnailSize ?? globalDefault;
  }

  return {
    init,
    reloadFromDisk,
    get,
    set,
    remove,
    getThumbnailSize,
  };
}

export const folderViewsStore = createFolderViewsStore();
