/**
 * Lineage peek state for one pane (#1431): which contributions the user
 * turned off, the lazily loaded controller, and the grouping the tree shows.
 * Extracted from explorer.svelte.ts; the pane supplies what it is showing
 * through `deps`.
 */

import { entryLineageRegistry } from "$lib/plugins/entry-lineage-registry.svelte";
import type { FileEntry } from "$lib/domain/file";
import type { ExpandedPaths } from "$lib/domain/folder-peek";
import type { LineageGroup, LineagePendingOutput } from "$lib/domain/entry-lineage";
import { basename, parentDir, toNativeSeparators } from "$lib/domain/path";
import type { PreviewTarget } from "$lib/plugins/preview-registry.svelte";
import type { PaneLineage } from "./pane-lineage.svelte";

/** Owner of host-made Preview targets for lineage group rows. */
export const LINEAGE_PREVIEW_OWNER = "host.lineage";
export const PENDING_LINEAGE_PREVIEW_OWNER = "host.lineage.pending";

/** Preview of a lineage group row: the parents it combines and its size. */
export function lineageGroupPreviewTarget(group: LineageGroup): PreviewTarget {
  const names = group.coParents.map(parent => parent.kind === "entry" ? parent.name : `${parent.label} (outside this folder)`);
  const owner = basename(group.parent);
  return {
    id: group.id, title: `${owner} ${group.label}`, typeLabel: "Lineage group",
    ...(group.thumbnailPath ? { imagePath: group.thumbnailPath } : {}),
    details: [
      { label: "Parents", value: [owner, ...names].join(", ") },
      { label: "Files", value: String(group.members.length) },
    ],
  };
}

export interface ExplorerLineageDeps {
  directory(): string;
  /** Peeking is available here (capability is not "none"). */
  enabled(): boolean;
  /** A name filter suspends grouping so matches show flat. */
  filtered(): boolean;
  /** The pane's visible depth-0 listing without the name filter. */
  listing(): readonly FileEntry[];
  windows: boolean;
  peekEntries?(): readonly FileEntry[];
  /** The tree policies, loaded lazily; grouping needs them. */
  peek: { readonly policies: unknown; activate(): Promise<unknown> };
}

/** "Show <title>" is per pane and on by default: the pane records the
 * contributions its user turned off. The controller loads lazily with the
 * first registered contribution. */
export function createExplorerLineage(deps: ExplorerLineageDeps) {
  let hidden = $state.raw<ReadonlySet<string>>(new Set());
  let paneLineage = $state.raw<PaneLineage | null>(null);
  let loading = $state(false);
  let disposed = false;

  const disposeLoader = $effect.root(() => {
    $effect(() => {
      if (paneLineage || loading || disposed || !entryLineageRegistry.items.length) return;
      loading = true;
      void import("./pane-lineage.svelte").then(({ createPaneLineage }) => {
        if (disposed) return;
        paneLineage = createPaneLineage({
          directory: deps.directory,
          hidden: () => hidden,
          enabled: deps.enabled,
          listing: deps.listing,
          windows: deps.windows,
          peekEntries: deps.peekEntries,
        });
      }).finally(() => { loading = false; });
    });
    // Grouping needs the tree policies; load them as soon as it applies.
    $effect(() => { if (grouping && !deps.peek.policies) void deps.peek.activate(); });
  });

  /** The grouping the tree shows, or null (no provider, off, or filtered). */
  const grouping = $derived.by(() => {
    const projection = deps.enabled() && !deps.filtered() ? paneLineage?.projection : null;
    return projection?.kind === "grouped" ? projection : null;
  });
  // Also while the controller module itself loads, so a provider registered
  // before navigation never shows a flat first frame.
  const holding = $derived(deps.enabled() && (paneLineage ? paneLineage.holding || (!!grouping && !deps.peek.policies) : loading));

  return {
    captureScope() { return paneLineage?.captureScope() ?? (() => false); },
    beginDiscard(id: string) { return paneLineage?.beginDiscard(id); },
    reserveSave(output: LineagePendingOutput) { return paneLineage?.reserveSave(output) ?? (() => {}); },
    keepSavedSlot(output: LineagePendingOutput, path: string) { paneLineage?.keepSavedSlot(output, path); },
    finishSavedSlot(id: string, path: string) { paneLineage?.finishSavedSlot(id, path); },
    captureSavedSlotReset() { return paneLineage?.captureSavedSlotReset(); },
    async loadPrompt(path: string, signal: AbortSignal): Promise<string | null> {
      if (!deps.enabled() || !paneLineage?.active?.loadPrompt) return null;
      const stillCurrent = paneLineage.captureScope();
      const provider = paneLineage.active;
      const prompt = await provider.loadPrompt?.(path, signal);
      return !signal.aborted && stillCurrent() && paneLineage.active === provider && typeof prompt === "string" ? prompt : null;
    },
    get pendingOutput() { return paneLineage?.pendingOutput; },
    get grouping() { return grouping; },
    /** Prompt labels (#1449) while a shown lineage supplies them, else null. */
    get labels() { return deps.enabled() ? paneLineage?.labels ?? null : null; },
    /** First paint waits (bounded) for this folder's lineage. */
    get holding() { return holding; },
    /** Contributions offered here, for the View menu's "Show <title>". */
    get options() { return paneLineage?.offered ?? []; },
    isShown(id: string) { return !hidden.has(id); },
    setShown(id: string, shown: boolean) {
      if (shown === !hidden.has(id)) return;
      const next = new Set(hidden);
      if (shown) next.delete(id); else next.add(id);
      hidden = next;
    },
    /** Contribution ids this pane turned off (persisted with the pane). */
    get hidden(): readonly string[] { return [...hidden]; },
    /** Releases a held arrival so the revealed file can show. */
    release(path: string) { paneLineage?.release(path); },
    dispose() {
      disposed = true;
      disposeLoader();
      paneLineage?.dispose();
    },
  };
}

/** Traversal follows only displayed folders and preserves listing order. */
export function readPeekLineageEntries(
  roots: readonly FileEntry[], opened: ExpandedPaths, nested: boolean,
  childrenOf: (directory: string) => readonly FileEntry[],
): FileEntry[] {
  if (!opened.size) return [];
  const folders = roots.filter(entry => entry.kind === "directory" && opened.has(entry.path));
  const entries: FileEntry[] = [];
  const visited = new Set<string>();
  for (const { path } of folders) {
    if (visited.has(path)) continue;
    visited.add(path);
    for (const entry of childrenOf(path)) {
      if (entry.kind !== "directory") entries.push(entry);
      else if (nested && opened.has(entry.path)) folders.push(entry);
    }
  }
  return entries;
}

interface LineageOutputActionsDeps {
  captureOrigin(): () => boolean;
  refreshDirectory(path: string): Promise<void>;
  contains(path: string): boolean;
  windows: boolean;
  setPreviewTarget(owner: string, target: PreviewTarget): void;
  openPreview(): void;
  reportError(message: string): void;
}

export function createLineageOutputActions(lineage: ReturnType<typeof createExplorerLineage>, deps: LineageOutputActionsDeps) {
  return {
    beginLineageDiscard(id: string) {
      const finish = lineage.beginDiscard(id);
      return (error?: string) => {
        finish?.(error);
        if (error !== undefined) deps.reportError(`Could not delete image. ${error}`);
      };
    },
    reserveLineageSave: lineage.reserveSave,
    captureLineageSave(output: LineagePendingOutput) {
      const stillHere = deps.captureOrigin();
      const sameProvider = lineage.captureScope();
      return async (path: string) => {
        if (!stillHere() || !sameProvider() || !deps.contains(path)) return;
        lineage.keepSavedSlot(output, path);
        await deps.refreshDirectory(toNativeSeparators(parentDir(path), deps.windows ? "\\" : "/"));
        if (stillHere() && sameProvider()) lineage.finishSavedSlot(output.id, path);
      };
    },
    showLineageGroupPreview(group: LineageGroup) {
      deps.setPreviewTarget(LINEAGE_PREVIEW_OWNER, lineageGroupPreviewTarget(group));
    },
    previewPendingLineageOutput(output: LineagePendingOutput) {
      deps.setPreviewTarget(PENDING_LINEAGE_PREVIEW_OWNER, {
        id: output.id, title: output.title, imagePath: output.thumbnailPath, typeLabel: "Unsaved",
      });
      deps.openPreview();
    },
  };
}
