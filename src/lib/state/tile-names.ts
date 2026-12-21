/**
 * Hidden tile names (#2226): with the `tileNames` setting off, a Tiles pane
 * has no visible name for inline rename to edit. Every rename entry point
 * (F2, the context menu, the palette) goes through `explorer.startRename`,
 * which asks here first; a refused rename explains itself in a toast whose
 * action shows the names again.
 */
import { canRenameInline } from "$lib/domain/tile-layout";
import { settingsStore } from "./settings.svelte";
import { toastStore } from "./toast.svelte";
import type { ViewMode } from "./types";

export const TILE_NAMES_HIDDEN_NOTICE = "File names are hidden in Tiles view. Show them to rename.";

/** Whether inline rename may open in a pane showing `viewMode`; when not,
 *  shows the notice instead. */
export function admitInlineRename(viewMode: ViewMode, namesShown: boolean): boolean {
  if (canRenameInline(viewMode, namesShown)) return true;
  toastStore.show(TILE_NAMES_HIDDEN_NOTICE, "info", {
    duration: 6000,
    action: { label: "Show names", run: () => settingsStore.update({ tileNames: true }) },
  });
  return false;
}
