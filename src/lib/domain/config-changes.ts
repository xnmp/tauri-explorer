/**
 * Per-key changes to a JSON config object (#2093).
 *
 * `settings.json` and `plugin.<id>.json` have several writers: every window,
 * the native shell, the user's editor, sync tools. A writer that saves its
 * whole object reverts every key another writer changed since it last read
 * the file, so writers send only the keys they changed, and the platform's
 * merge writer (`merge_config_file`) applies them to the file as it is now.
 * Keys are top-level: a changed object-valued setting is sent whole.
 */

export interface ConfigChanges {
  /** Keys to write, with their new values. */
  set: Record<string, unknown>;
  /** Keys to delete. Applied before `set`. */
  remove: string[];
}

export function isEmptyConfigChanges(changes: ConfigChanges): boolean {
  return changes.remove.length === 0 && Object.keys(changes.set).length === 0;
}

/**
 * JSON text with object keys sorted at every depth. The merge writer stores
 * objects with sorted keys, so comparing plain `JSON.stringify` output would
 * report a rewritten file as changed when only its key order moved.
 */
export function canonicalJson(value: unknown): string {
  return JSON.stringify(value, (_key, v: unknown) =>
    v !== null && typeof v === "object" && !Array.isArray(v)
      ? Object.fromEntries(Object.entries(v as Record<string, unknown>).sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0)))
      : v,
  );
}

function sameValue(a: unknown, b: unknown): boolean {
  if (Object.is(a, b)) return true;
  try {
    return canonicalJson(a) === canonicalJson(b);
  } catch {
    return false;
  }
}

/** The top-level keys whose value differs between two objects. */
export function changedConfigKeys(
  before: Readonly<Record<string, unknown>>,
  after: Readonly<Record<string, unknown>>,
): string[] {
  const keys = new Set([...Object.keys(before), ...Object.keys(after)]);
  return [...keys].filter(
    (key) => Object.hasOwn(before, key) !== Object.hasOwn(after, key) || !sameValue(before[key], after[key]),
  );
}

/** The changes that bring `keys` of a file to their values in `current`:
 *  a key `current` holds is set, a key it lacks is removed. */
export function configChangesForKeys(
  keys: Iterable<string>,
  current: Readonly<Record<string, unknown>>,
): ConfigChanges {
  const set: Record<string, unknown> = {};
  const remove: string[] = [];
  for (const key of keys) {
    if (Object.hasOwn(current, key) && current[key] !== undefined) set[key] = current[key];
    else remove.push(key);
  }
  return { set, remove };
}

/** `first` followed by `second`, as one set of changes: the later write of a
 *  key wins, whether it sets or removes it. */
export function combineConfigChanges(first: ConfigChanges, second: ConfigChanges): ConfigChanges {
  const set = { ...first.set };
  const remove = new Set(first.remove);
  for (const key of second.remove) {
    delete set[key];
    remove.add(key);
  }
  for (const [key, value] of Object.entries(second.set)) {
    remove.delete(key);
    set[key] = value;
  }
  return { set, remove: [...remove] };
}

/** `changes` applied to `object` (removals first), as the platform writer
 *  applies them. Pure: returns a new object. */
export function applyConfigChanges(
  object: Readonly<Record<string, unknown>>,
  changes: ConfigChanges,
): Record<string, unknown> {
  const next: Record<string, unknown> = { ...object };
  for (const key of changes.remove) delete next[key];
  return Object.assign(next, changes.set);
}
