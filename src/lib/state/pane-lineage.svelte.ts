/**
 * One pane's entry lineage (lineage peek §4.2): which contribution applies to
 * the pane's folder, its loaded lineage, the first-paint hold and held
 * arrivals. Loaded lazily, with the first registered contribution; the
 * grouping itself is the pure `projectLineage`.
 *
 * No intermediate frames:
 * - First paint holds while the applicable contribution answers "pending" or
 *   its first load is in flight, for at most `LINEAGE_FIRST_PAINT_MS`.
 * - A file new to the listing that the loaded lineage does not know is held
 *   back for at most `LINEAGE_ARRIVAL_HOLD_MS`, waiting for the provider's
 *   `changed`, so a new edit does not flash at depth 0 and then jump under its
 *   parent. The next published lineage (or the deadline) releases it.
 * - A reload keeps the previous lineage until the new one arrives; an equal
 *   revision publishes nothing.
 */
import { untrack } from "svelte";
import type { FileEntry } from "$lib/domain/file";
import { projectLineage, type LineageParent, type LineagePendingOutput, type EntryLineage, type LineageProjection } from "$lib/domain/entry-lineage";
import { pathComparison } from "$lib/domain/path";
import { normalizeLineageLabels } from "$lib/domain/lineage-labels";
import { entryLineageRegistry, type RegisteredEntryLineage } from "$lib/plugins/entry-lineage-registry.svelte";

const LINEAGE_FIRST_PAINT_MS = 400;
const LINEAGE_ARRIVAL_HOLD_MS = 300;
/** `changed` is coalesced per folder: a provider may wake every subscribed
 * folder at once, repeatedly (one plugin-wide invalidation). */
const LINEAGE_CHANGE_DEBOUNCE_MS = 50;

/** Grouping fallbacks (a cycle in a provider's graph), for diagnostics and tests. */
const lineageDiagnostics = { cycleFallbacks: 0 };

export interface PaneLineageInputs {
  directory(): string;
  /** Contribution ids this pane's user turned off ("Show <title>" unchecked). */
  hidden(): ReadonlySet<string>;
  /** The pane can group at all (peekable built-in view in a plain folder). */
  enabled(): boolean;
  /** The pane's visible depth-0 listing (hidden rules, no name filter), sorted. */
  listing(): readonly FileEntry[];
  windows: boolean;
  peekEntries?(): readonly FileEntry[];
}

interface Loaded { directory: string; id: string; lineage: EntryLineage }

export function createPaneLineage(inputs: PaneLineageInputs) {
  const paths = pathComparison(inputs.windows);
  /** Contributions that apply to this folder (true or "pending"), for the View menu. */
  const offered = $derived.by(() => {
    const directory = inputs.directory();
    if (!directory || !inputs.enabled()) return [];
    return entryLineageRegistry.items
      .map(item => ({ item, answer: entryLineageRegistry.availability(item, directory) }))
      .filter(({ answer }) => answer !== false);
  });
  /** The first shown contribution: it groups once available, holds while pending. */
  const candidate = $derived(offered.find(({ item }) => !inputs.hidden().has(item.id)) ?? null);
  const active = $derived<RegisteredEntryLineage | null>(candidate?.answer === true ? candidate.item : null);

  let loaded = $state.raw<Loaded | null>(null);
  /** The scope whose first-paint deadline passed. */
  let expired = $state.raw<string | null>(null);
  let held = $state.raw<ReadonlySet<string>>(new Set());
  const scope = $derived(`${inputs.directory()}\0${candidate?.item.id ?? ""}`);
  const current = $derived(active && loaded && loaded.id === active.id && paths.same(loaded.directory, inputs.directory()) ? loaded : null);

  // A saved generation occupies its original pending slot until a manual reload.
  let pendingWrites = $state.raw<{ scope: string; outputs: ReadonlyMap<string, LineagePendingOutput>; order: readonly LineagePendingOutput[]; visible: ReadonlySet<string> } | null>(null);
  let forgottenSlots = $state.raw<{ scope: string; ids: ReadonlySet<string> } | null>(null);
  let savedSlots = $state.raw<{ scope: string; outputs: readonly LineagePendingOutput[]; paths: ReadonlyMap<string, string>; reading: ReadonlySet<string> } | null>(null);

  type DiscardAttempt = { readonly done: boolean };
  let discards = $state.raw<ReadonlyMap<string, ReadonlyMap<string, DiscardAttempt>>>(new Map());

  const holding = $derived(candidate !== null && current === null && expired !== scope);

  const projection = $derived.by((): LineageProjection | null => {
    if (!current) return null;
    const listing = inputs.listing();
    const writes = pendingWrites?.scope === scope ? pendingWrites : null;
    const slots = savedSlots?.scope === scope ? savedSlots : null;
    const saved = new Set(slots?.paths.values());
    // A watcher can publish the permanent file before its save reply identifies it.
    const retained = (entry: FileEntry) => entry.kind === "directory" || !writes || writes.visible.has(entry.path) || saved.has(entry.path);
    const visible = held.size || writes ? listing.filter(entry => !held.has(entry.path) && retained(entry)) : listing;
    const source = active?.pendingOutput ? current.lineage.pendingOutputs : undefined;
    const forgotten = forgottenSlots?.scope === scope ? forgottenSlots.ids : null;
    const pending = (Array.isArray(source) ? source : []).filter(output => !output?.id || !forgotten?.has(output.id));
    let orderedPending = new Map(pending.filter(output => output?.id).map(output => [output.id, output]));
    if (writes) for (const [id, output] of writes.outputs) if (!orderedPending.has(id) && !forgotten?.has(id)) orderedPending.set(id, output);
    const itemsInPeeks = slots || writes ? (inputs.peekEntries?.() ?? []).filter(retained) : [];
    const listed = slots ? new Set([...visible, ...itemsInPeeks].map(entry => paths.key(entry.path))) : null;
    if (slots || writes) {
      const merged = new Map<string, LineagePendingOutput>();
      for (const output of slots?.outputs ?? writes?.order ?? []) {
        const savedPath = slots?.paths.get(output.id);
        if (slots?.reading.has(output.id) || (savedPath && listed!.has(paths.key(savedPath)))) merged.set(output.id, output);
        else {
          const stillPending = orderedPending.get(output.id);
          if (stillPending) merged.set(output.id, stillPending);
        }
        orderedPending.delete(output.id);
      }
      for (const [id, output] of orderedPending) merged.set(id, output);
      orderedPending = merged;
    }
    const hidden = discards.get(scope);
    const pendingOutputs = [...orderedPending.values()].filter(output => !hidden?.has(output.id));
    const lineage = { ...current.lineage, pendingOutputs };
    const usesPeeks = (parents: readonly LineageParent[]) =>
      Array.isArray(parents) && parents.some(parent => parent?.kind === "external" && typeof parent.peekPath === "string");
    const includePeeks = [...lineage.parents].some(([child, parents]) => usesPeeks(parents) || (typeof child === "string" && !paths.sameParent(child, inputs.directory()))) || (Array.isArray(lineage.pendingOutputs) && lineage.pendingOutputs.some(output => output && usesPeeks(output.parents)));
    return projectLineage(visible, lineage, inputs.windows, slots || writes ? itemsInPeeks : includePeeks ? inputs.peekEntries?.() : undefined, slots?.paths);
  });

  /** Per-file prompt text (#1449), independent of grouping (a name filter keeps it). */
  const labels = $derived(current ? normalizeLineageLabels(current.lineage.labels, inputs.windows) : null);

  const dispose = $effect.root(() => {
    // The first-paint deadline: one per folder and contribution.
    $effect(() => {
      const at = scope;
      if (candidate === null) return;
      const timer = setTimeout(() => { expired = at; }, LINEAGE_FIRST_PAINT_MS);
      return () => clearTimeout(timer);
    });
    // Load, and reload on `changed`, for the active contribution.
    $effect(() => {
      const item = active;
      const directory = inputs.directory();
      if (!item || !directory) return;
      let controller: AbortController | null = null;
      let disposed = false;
      let immediateInFlight = false;
      let reloadAfterImmediate = false;
      const load = (immediate = false) => {
        controller?.abort();
        const own = controller = new AbortController();
        immediateInFlight = immediate;
        reloadAfterImmediate = false;
        void Promise.resolve().then(() => {
          own.signal.throwIfAborted();
          return item.load(directory, own.signal);
        }).then(lineage => {
          if (disposed || own.signal.aborted || !lineage || !(lineage.parents instanceof Map)) return;
          const previous = untrack(() => loaded);
          // A published lineage answers every held arrival.
          if (untrack(() => held.size)) held = new Set();
          if (previous && previous.id === item.id && previous.directory === directory && previous.lineage.revision === lineage.revision) return;
          loaded = { directory, id: item.id, lineage };
          untrack(acknowledgeDiscards);
        }, error => {
          if (!disposed && !own.signal.aborted) console.error(`[plugins] "${item.pluginId}" entry lineage ${item.id} load failed:`, error);
        }).finally(() => {
          if (disposed || controller !== own) return;
          controller = null;
          immediateInFlight = false;
          if (reloadAfterImmediate) load();
        });
      };
      load();
      let unsubscribe: (() => void) | undefined;
      let debounce: ReturnType<typeof setTimeout> | undefined;
      const changed = (options?: { immediate?: boolean }) => {
        if (disposed) return;
        clearTimeout(debounce);
        if (options?.immediate) load(true);
        else debounce = setTimeout(() => {
          if (disposed) return;
          // A native watcher event can arrive after an action's reply.
          if (immediateInFlight) reloadAfterImmediate = true;
          else load();
        }, LINEAGE_CHANGE_DEBOUNCE_MS);
      };
      try { unsubscribe = item.subscribe?.(directory, changed); }
      catch (error) { console.error(`[plugins] "${item.pluginId}" entry lineage ${item.id} subscribe failed:`, error); }
      return () => {
        disposed = true;
        clearTimeout(debounce);
        controller?.abort();
        try { unsubscribe?.(); } catch (error) { console.error(`[plugins] entry lineage ${item.id} unsubscribe failed:`, error); }
      };
    });
    // Held arrivals: new files the loaded lineage does not know yet.
    let previous: { directory: string; paths: ReadonlySet<string> } | null = null;
    $effect(() => {
      const directory = inputs.directory();
      const listing = inputs.listing();
      const lineage = current?.lineage;
      const activeScope = scope;
      if (untrack(() => savedSlots && savedSlots.scope !== activeScope)) savedSlots = null;
      if (untrack(() => pendingWrites && pendingWrites.scope !== activeScope)) pendingWrites = null;
      if (untrack(() => forgottenSlots && forgottenSlots.scope !== activeScope)) forgottenSlots = null;
      untrack(() => {
        const now = new Set(listing.map(entry => entry.path));
        const before = previous?.directory === directory ? previous.paths : null;
        previous = { directory, paths: now };
        if (!lineage || !before) {
          if (held.size) held = new Set();
          return;
        }
        const known = new Set<string | null>();
        if (savedSlots?.scope === scope) for (const path of savedSlots.paths.values()) known.add(paths.key(path));
        for (const [child, parents] of lineage.parents) {
          if (typeof child === "string") known.add(paths.key(child));
          if (Array.isArray(parents)) for (const parent of parents) if (parent?.kind === "entry" && typeof parent.path === "string") known.add(paths.key(parent.path));
        }
        // Only files can be lineage outputs: a new folder never waits.
        const arrivals = listing.filter(entry => entry.kind !== "directory" && !before.has(entry.path) && !held.has(entry.path) && !known.has(paths.key(entry.path)));
        const kept = [...held].filter(path => now.has(path));
        if (!arrivals.length && kept.length === held.size) return;
        held = new Set([...kept, ...arrivals.map(entry => entry.path)]);
        if (!arrivals.length) return;
        const release = new Set(arrivals.map(entry => entry.path));
        setTimeout(() => {
          if (![...release].some(path => held.has(path))) return;
          held = new Set([...held].filter(path => !release.has(path)));
        }, LINEAGE_ARRIVAL_HOLD_MS);
      });
    });
    // Count each fallback once per folder and revision.
    let counted: string | null = null;
    $effect(() => {
      const value = projection;
      const at = current ? `${current.directory}\0${current.id}\0${current.lineage.revision}` : null;
      if (value?.kind === "flat" && value.reason === "cycle" && at !== counted) {
        counted = at;
        lineageDiagnostics.cycleFallbacks++;
        console.warn(`[lineage] ${current!.id} returned a cycle for ${current!.directory}; grouping is off there.`);
      }
    });
  });

  function setDiscards(at: string, attempts: ReadonlyMap<string, DiscardAttempt>) {
    const next = new Map(discards);
    if (attempts.size) next.set(at, attempts);
    else next.delete(at);
    discards = next;
  }

  function acknowledgeDiscards() {
    const at = scope;
    const previous = discards.get(at);
    if (!previous || !current) return;
    const outputs = current.lineage.pendingOutputs;
    const pending = new Set(Array.isArray(outputs) ? outputs.map(output => output?.id) : []);
    const attempts = new Map([...previous].filter(([id, attempt]) => !attempt.done || pending.has(id)));
    if (attempts.size !== previous.size) setDiscards(at, attempts);
  }

  return {
    dispose,
    captureScope() {
      const at = scope;
      const provider = active;
      return () => scope === at && active === provider;
    },
    beginDiscard(id: string) {
      const at = scope;
      const previous = discards.get(at);
      if (previous?.has(id)) return undefined;
      const attempt = { done: false };
      setDiscards(at, new Map(previous).set(id, attempt));
      return (error?: string) => {
        const pending = discards.get(at);
        if (pending?.get(id) !== attempt) return;
        const attempts = new Map(pending);
        if (error === undefined) attempts.set(id, { done: true });
        else attempts.delete(id);
        setDiscards(at, attempts);
        if (error === undefined && scope === at) acknowledgeDiscards();
      };
    },
    reserveSave(output: LineagePendingOutput): () => void {
      const at = scope;
      const previous = pendingWrites?.scope === at ? pendingWrites : null;
      const visible = previous?.visible ?? new Set([...inputs.listing(), ...(inputs.peekEntries?.() ?? [])].map(entry => entry.path));
      const source = current?.lineage.pendingOutputs;
      const order = previous?.order ?? (Array.isArray(source) ? source : []).filter(item => item?.id);
      pendingWrites = { scope: at, outputs: new Map(previous?.outputs).set(output.id, output), order, visible };
      return () => {
        if (pendingWrites?.scope !== at || pendingWrites.outputs.get(output.id) !== output) return;
        const outputs = new Map(pendingWrites.outputs);
        outputs.delete(output.id);
        pendingWrites = outputs.size ? { ...pendingWrites, outputs } : null;
      };
    },
    keepSavedSlot(output: LineagePendingOutput, path: string) {
      if (!current) return;
      const previous = savedSlots?.scope === scope ? savedSlots : null;
      const order = pendingWrites?.scope === scope ? pendingWrites.order : [];
      const outputs = [...(previous?.outputs ?? order)];
      const pending = current.lineage.pendingOutputs;
      for (const item of [...(Array.isArray(pending) ? pending : []), output]) {
        if (item?.id && !outputs.some(known => known.id === item.id)) outputs.push(item);
      }
      savedSlots = { scope, outputs, paths: new Map(previous?.paths).set(output.id, path), reading: new Set(previous?.reading).add(output.id) };
      if (held.has(path)) held = new Set([...held].filter(item => item !== path));
    },
    finishSavedSlot(id: string, path: string) {
      if (!savedSlots || savedSlots.scope !== scope || savedSlots.paths.get(id) !== path) return;
      const reading = new Set(savedSlots.reading);
      reading.delete(id);
      savedSlots = { ...savedSlots, reading };
    },
    captureSavedSlotReset() {
      const at = savedSlots;
      return () => {
        if (!at || savedSlots?.scope !== at.scope || scope !== at.scope) return;
        const ids = new Set(forgottenSlots?.scope === scope ? forgottenSlots.ids : []);
        const keep = new Map(savedSlots.paths);
        for (const [id, path] of at.paths) {
          if (keep.get(id) !== path || savedSlots.reading.has(id)) continue;
          keep.delete(id);
          ids.add(id);
        }
        forgottenSlots = { scope, ids };
        savedSlots = keep.size ? { ...savedSlots, paths: keep } : null;
      };
    },
    /** Contributions offered for this folder (for "Show <title>"). */
    get offered(): readonly RegisteredEntryLineage[] { return offered.map(({ item }) => item); },
    get active() { return active; },
    /** Hold first paint (bounded): the lineage for this folder is still coming. */
    get holding() { return holding; },
    /** New files held back while the lineage catches up. */
    get held(): ReadonlySet<string> { return held; },
    /** Show a held arrival now (it is being revealed or selected). */
    release(path: string) { if (held.has(path)) held = new Set([...held].filter(item => item !== path)); },
    /** The provider's prompt labels for this folder, or null (none supplied, or Show off). */
    get labels() { return labels; },
    /** The grouping for the current listing, or null (no lineage here, or not loaded). */
    get pendingOutput() { return active?.pendingOutput; },
    get projection() { return projection; },
  };
}

export type PaneLineage = ReturnType<typeof createPaneLineage>;
