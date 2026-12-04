/**
 * Pure incremental directory delta types and reconciliation (#2007).
 *
 * Applies sub-8 KiB `PaneDelta` updates pushed from `explorer-core::PaneModel`
 * onto an existing `FileEntry[]` list while preserving exact object reference
 * identity (`===`) for every unchanged row (required by `FileList.svelte` and
 * `components/CLAUDE.md`). Canonical wire paths (ADR 0031) are the sole key.
 */
import type { FileEntry } from "./file";

export interface PaneStatusTotals {
  readonly totalEntries: number;
  readonly visibleEntries: number;
  readonly dirCount: number;
  readonly fileCount: number;
  readonly totalBytes: number;
}

export interface PaneDelta {
  readonly path: string;
  readonly revision: number;
  readonly added: readonly FileEntry[];
  readonly removed: readonly string[];
  readonly updated: readonly FileEntry[];
  readonly totals: PaneStatusTotals;
}

export type PaneChannelEvent =
  | ({ readonly kind: "delta" } & PaneDelta)
  | {
      readonly kind: "invalidate";
      readonly path: string;
      readonly revision: number;
      readonly totals: PaneStatusTotals;
    };

/**
 * Check whether an incoming `PaneChannelEvent` can be applied directly onto
 * `(currentPath, currentRevision)`.
 *
 * - `delta` is a `rev (N-1) -> rev N` transition, so it MUST be strictly
 *   contiguous (`event.revision === currentRevision + 1`) to avoid silently
 *   losing edits from a skipped revision.
 * - `invalidate` triggers a full raw `TEL1` pull and accepts any `revision > currentRevision`.
 */
export function shouldAcceptPaneDelta(
  currentPath: string,
  currentRevision: number,
  event: Pick<PaneChannelEvent, "kind" | "path" | "revision">,
): boolean {
  if (currentPath.length === 0 || event.path !== currentPath) return false;
  if (event.kind === "delta") {
    return event.revision === currentRevision + 1;
  }
  return event.revision > currentRevision;
}

/** True when a `delta` skipped at least one revision and must fall back to full reconcile. */
export function isPaneDeltaGap(
  currentPath: string,
  currentRevision: number,
  event: Pick<PaneChannelEvent, "kind" | "path" | "revision">,
): boolean {
  return (
    currentPath.length > 0 &&
    event.kind === "delta" &&
    event.path === currentPath &&
    event.revision > currentRevision + 1
  );
}

/**
 * Apply an incremental `PaneDelta` while preserving exact object identity for
 * every unchanged entry. Returns the original array reference when the delta is
 * an effective no-op.
 *
 * If `delta.added` names a path already present (e.g. an optimistic local mutation),
 * the authoritative backend entry replaces it in-place rather than being discarded.
 */
export function applyPaneDelta(
  current: readonly FileEntry[],
  delta: Pick<PaneDelta, "added" | "removed" | "updated">,
): readonly FileEntry[] {
  if (delta.added.length === 0 && delta.removed.length === 0 && delta.updated.length === 0) {
    return current;
  }

  const removedSet = delta.removed.length > 0 ? new Set(delta.removed) : null;
  const updatedByPath = new Map<string, FileEntry>();
  for (const entry of delta.updated) updatedByPath.set(entry.path, entry);
  for (const entry of delta.added) updatedByPath.set(entry.path, entry);

  const next: FileEntry[] = [];
  const seen = new Set<string>();
  let changed = false;

  for (const entry of current) {
    if (removedSet?.has(entry.path)) {
      changed = true;
      continue;
    }
    const replacement = updatedByPath.get(entry.path);
    if (replacement) {
      next.push(replacement);
      seen.add(replacement.path);
      changed = true;
    } else {
      // Preserve exact reference identity for unchanged entries.
      next.push(entry);
      seen.add(entry.path);
    }
  }

  for (const entry of delta.added) {
    if (seen.has(entry.path)) continue;
    next.push(entry);
    seen.add(entry.path);
    changed = true;
  }

  return changed ? next : current;
}
