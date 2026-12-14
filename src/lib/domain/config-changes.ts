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
  /** Keys to add only where the file lacks them, applied last: a cache
   *  promoted into a file another writer may have just created. */
  fill?: Record<string, unknown>;
  /** The writer's whole document, the starting point only when the file is
   *  missing or blank. Without it, an existing blank file is refused: an
   *  editor saving in place truncates before it writes. */
  seed?: Record<string, unknown>;
}

/** A config file's text as a JSON object ("" is a missing file: no keys),
 *  or null when it is not one. A leading UTF-8 BOM is accepted. */
export function parseConfigObject(text: string): Record<string, unknown> | null {
  if (text === "") return {};
  try {
    const parsed: unknown = JSON.parse(text.replace(/^\uFEFF/, ""));
    return parsed !== null && typeof parsed === "object" && !Array.isArray(parsed) ? (parsed as Record<string, unknown>) : null;
  } catch {
    return null;
  }
}

export function isEmptyConfigChanges(changes: ConfigChanges): boolean {
  return changes.remove.length === 0 && Object.keys(changes.set).length === 0 && Object.keys(changes.fill ?? {}).length === 0;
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
  const fill = { ...first.fill };
  for (const key of second.remove) {
    delete set[key];
    delete fill[key];
    remove.add(key);
  }
  for (const [key, value] of Object.entries(second.set)) {
    remove.delete(key);
    delete fill[key];
    set[key] = value;
  }
  // A later fill only lands where nothing earlier set or filled the key.
  for (const [key, value] of Object.entries(second.fill ?? {})) {
    if (!Object.hasOwn(set, key) && !Object.hasOwn(fill, key)) fill[key] = value;
  }
  const seed = second.seed ?? first.seed;
  return {
    set,
    remove: [...remove],
    ...(Object.keys(fill).length > 0 ? { fill } : {}),
    ...(seed ? { seed } : {}),
  };
}

/** `changes` applied to `object` (removals, then sets, then fills), as the
 *  platform writer applies them. Pure: returns a new object. */
export function applyConfigChanges(
  object: Readonly<Record<string, unknown>>,
  changes: ConfigChanges,
): Record<string, unknown> {
  const next: Record<string, unknown> = { ...object };
  for (const key of changes.remove) delete next[key];
  Object.assign(next, changes.set);
  for (const [key, value] of Object.entries(changes.fill ?? {})) {
    if (!Object.hasOwn(next, key)) next[key] = value;
  }
  return next;
}

export type MergedConfigText = { ok: true; text: string } | { ok: false; error: string };

/**
 * The platform merge writer's contract on a file's text (`null` when the file
 * does not exist), for the mock backend and test fakes: a missing file starts
 * from the seed or `{}`, an existing blank file needs a seed, and anything
 * that is not a JSON object is refused. A change that alters nothing returns
 * the text unchanged.
 */
export function mergeConfigText(current: string | null, changes: ConfigChanges): MergedConfigText {
  const body = current?.replace(/^\uFEFF/, "") ?? null;
  let base: Record<string, unknown>;
  let existing: Record<string, unknown> | null = null;
  if (body === null || body.trim() === "") {
    if (body !== null && !changes.seed) return { ok: false, error: "the file is empty; not overwriting it" };
    base = { ...changes.seed };
  } else {
    let parsed: unknown;
    try {
      parsed = JSON.parse(body);
    } catch {
      parsed = null;
    }
    if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) {
      return { ok: false, error: "the file is not a JSON object; not overwriting it" };
    }
    existing = parsed as Record<string, unknown>;
    base = existing;
  }
  const merged = applyConfigChanges(base, changes);
  if (existing && changedConfigKeys(existing, merged).length === 0) return { ok: true, text: current! };
  if (current === null && Object.keys(merged).length === 0) return { ok: true, text: "" };
  return { ok: true, text: JSON.stringify(merged, null, 2) };
}


/**
 * What a migration of the file object `from` into `to` writes back: keys it
 * changed are set, keys `from` lacked (filled from defaults while parsing)
 * only fill, so a value another writer stored meanwhile is not overwritten
 * with a default (#2122 review).
 */
export function migrationConfigChanges(
  from: Record<string, unknown>,
  to: Record<string, unknown>,
): ConfigChanges {
  const changes = configChangesForKeys(changedConfigKeys(from, to), to);
  const set: Record<string, unknown> = {};
  const fill: Record<string, unknown> = {};
  for (const [key, value] of Object.entries(changes.set)) {
    if (Object.hasOwn(from, key)) set[key] = value;
    else fill[key] = value;
  }
  return { set, remove: changes.remove, fill };
}
