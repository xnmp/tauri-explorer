/**
 * What a new tab or split pane takes from the pane it was opened from: the file
 * view, hidden lineage groups and Miller columns (#1964). A pane still following
 * the Settings Miller layer count passes that on by leaving its choice unset.
 */
import type { ExplorerInstance } from "./explorer.svelte";

export function inheritPanePresentation(explorer: ExplorerInstance, source: ExplorerInstance | undefined): void {
  if (!source) return;
  if (source.fileViewChoice !== undefined) explorer.setFileView(source.fileViewChoice);
  for (const id of source.lineageHidden ?? []) explorer.setEntryLineageShown(id, false);
  const miller = source.millerLayersChoice;
  if (miller !== null && miller !== undefined) explorer.setMillerLayers(miller);
}
