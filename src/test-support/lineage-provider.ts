/**
 * Browser-test lineage provider (lineage peek e2e). Registers an
 * `entryLineage` contribution the way a plugin's `registerEntryLineage` does,
 * against the mock filesystem, and lets a spec change the lineage and fire
 * `changed` like a provider whose index updated.
 */
import { entryLineageRegistry } from "$lib/plugins/entry-lineage-registry.svelte";
import { mockFiles } from "$lib/api/mock-fixtures";
import { windowTabsManager } from "$lib/state/window-tabs.svelte";
import PendingLineageFixture from "./PendingLineageFixture.svelte";
import type { LineageParent, LineagePendingOutput } from "$lib/domain/entry-lineage";

type ParentFixture = string | { external: string; key: string; peek?: string };

let parents = new Map<string, LineageParent[]>();
let revision = 0;
let pending: LineagePendingOutput[] = [];
let directory = "";
let loadDelay = 0;
let beforeDeleteReply: (() => Promise<void>) | undefined;
let beforeSaveReply: (() => Promise<void>) | undefined;
/** File name → provider text (`EntryLineage.labels`, #1449); null sends no labels. */
type Labels = Record<string, { prompt?: string; title?: string }>;
let labels: Labels | null = null;
const listeners = new Set<(options?: { immediate?: boolean }) => void>();
let dispose: (() => void) | null = null;

/** Child file → parent file names (entries) or `{ external }` labels, all in `dir`. */
export function install(dir: string, lineage: Record<string, ParentFixture[]>, options: { delay?: number; labels?: Labels; prompts?: Record<string, string>; pending?: Record<string, ParentFixture[]> } = {}): void {
  directory = dir;
  loadDelay = options.delay ?? 0;
  labels = options.labels ?? null;
  parents = toMap(lineage);
  pending = Object.entries(options.pending ?? {}).map(([name, sources]) => ({
    id: name, title: name, thumbnailPath: `/managed/${name}`,
    parents: sources.map(toParent),
  }));
  revision++;
  dispose?.();
  dispose = entryLineageRegistry.register("e2e", {
    id: "e2e.lineage",
    title: "Traces",
    available: path => path === directory,
    ...(options.prompts && { async loadPrompt(path: string) { return options.prompts?.[path.startsWith(`${dir}/`) ? path.slice(dir.length + 1) : path] ?? null; } }),
    ...(options.pending && { pendingOutput: PendingLineageFixture }),
    async load(path, signal) {
      if (loadDelay) await new Promise(resolve => setTimeout(resolve, loadDelay));
      if (signal.aborted) throw new DOMException("Aborted", "AbortError");
      const own = path === directory;
      return {
        pendingOutputs: own ? pending : undefined,
        revision: String(revision), parents: own ? new Map(parents) : new Map(),
        ...(own && labels ? { labels: new Map(Object.entries(labels).map(([name, text]) => [`${directory}/${name}`, text])) } : {}),
      };
    },
    subscribe(_path, changed) { listeners.add(changed); return () => listeners.delete(changed); },
  });
}

/** Replace the lineage and notify subscribers, as a provider's `changed` does. */
export function update(lineage: Record<string, ParentFixture[]>): void {
  parents = toMap(lineage);
  revision++;
  for (const changed of [...listeners]) changed();
}

export function setBeforeDeleteReply(callback: () => Promise<void>) { beforeDeleteReply = callback; }

export function setBeforeSaveReply(callback: () => Promise<void>) { beforeSaveReply = callback; }

export async function completePending(output: LineagePendingOutput, save: boolean, onsaved?: (path: string) => Promise<void>): Promise<void> {
  if (!save) await beforeDeleteReply?.();
  pending = pending.filter(item => item.id !== output.id);
  if (save) {
    const path = `${directory}/${output.title}`;
    mockFiles[directory].push({ name: output.title, path, kind: "file", size: 4096, modified: new Date(0).toISOString() });
    parents.set(path, [...output.parents]);
    if (beforeSaveReply) {
      revision++;
      for (const changed of [...listeners]) changed({ immediate: true });
      await windowTabsManager.getActiveExplorer()?.refresh({ silent: true });
      await beforeSaveReply();
    }
    if (onsaved) {
      const refresh = onsaved(path);
      revision++;
      for (const changed of [...listeners]) changed({ immediate: true });
      await refresh;
      return;
    }
    await windowTabsManager.getActiveExplorer()?.refresh({ silent: true });
  }
  revision++;
  for (const changed of [...listeners]) changed();
}

export function uninstall(): void { dispose?.(); dispose = null; beforeSaveReply = undefined; beforeDeleteReply = undefined; listeners.clear(); }

function toParent(parent: ParentFixture): LineageParent {
  return typeof parent === "string"
    ? { kind: "entry", path: `${directory}/${parent}` }
    : { kind: "external", key: parent.key, label: parent.external, ...(parent.peek && { peekPath: `${directory}/${parent.peek}` }) };
}

function toMap(lineage: Record<string, ParentFixture[]>): Map<string, LineageParent[]> {
  return new Map(Object.entries(lineage).map(([child, list]) => [`${directory}/${child}`, list.map(toParent)]));
}
