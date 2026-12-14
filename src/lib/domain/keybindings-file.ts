/**
 * `keybindings.json`: the keybinding overrides every shell reads (#2176).
 *
 * The WebView kept its overrides in localStorage, which the native shell
 * cannot read, so customizations never crossed between them. They now live in
 * one config file, in the same shape as Export/Import:
 *
 *   { "$version": 1, "navigation.goUp": "Alt+Up", "edit.paste": null }
 *
 * Every key but `$version` is a command id: a string is that command's
 * shortcut, null unbinds it, and an absent command follows its default.
 * `$version` is the default-shortcut ledger stamp (`keybinding-migration.ts`).
 * Writers merge per command (`merge_config_file`), so one shell's change
 * never reverts another's.
 */

import type { ConfigChanges } from "./config-changes";
import { migrateKeybindings, storedBindings, storedKeybindingsVersion } from "./keybinding-migration";
import { migrateLegacySidebarBinding } from "./shortcut-import";

export const KEYBINDINGS_FILE = "keybindings.json";

/** The ledger stamp's key; `$` keeps it apart from every command id. */
export const KEYBINDINGS_VERSION_FIELD = "$version";

export type Bindings = Record<string, string | null>;

/** The overrides a parsed file or import holds: string or null values,
 *  without the stamp. Anything else is not a binding and is dropped. */
export function documentBindings(document: Readonly<Record<string, unknown>>): Bindings {
  return Object.fromEntries(Object.entries(document).filter((entry): entry is [string, string | null] =>
    entry[0] !== KEYBINDINGS_VERSION_FIELD && (typeof entry[1] === "string" || entry[1] === null)));
}

/** The file and export object: the stamp first, then the overrides. */
export function keybindingsDocument(bindings: Readonly<Bindings>, version: number): Record<string, unknown> {
  return { [KEYBINDINGS_VERSION_FIELD]: version, ...documentBindings(bindings) };
}

/** What the retired localStorage store held (`explorer-keybindings`, its
 *  `-version` stamp and `-sidebar-migration` flag), when any of it exists. */
export interface LegacyKeybindings {
  bindings: unknown;
  version: unknown;
  sidebarMigrated: boolean;
}

export interface KeybindingsLoadPlan {
  bindings: Bindings;
  version: number;
  /** What to write back, or null when the file is already current. */
  write: ConfigChanges | null;
}

/**
 * What a window adopts from `keybindings.json` at startup, and what it writes
 * back. `file` is the parsed file, or null when it is missing; `legacy` is the
 * retired localStorage store, merged in once (the migration): it seeds a
 * missing file, and fills commands an existing one (another shell's) lacks.
 * Neither source present is a fresh install: it gets the current defaults and
 * a stamp, so a later default change knows it saw these.
 *
 * Writes only fill overrides, so the file wins for every command it holds,
 * also against another shell writing it meanwhile. Pure.
 */
export function planKeybindingsLoad(
  file: Readonly<Record<string, unknown>> | null,
  legacy: LegacyKeybindings | null,
): KeybindingsLoadPlan {
  const bindings = { ...(legacy ? legacyBindings(legacy) : {}), ...(file ? documentBindings(file) : {}) };
  const stamp = storedKeybindingsVersion(file ? file[KEYBINDINGS_VERSION_FIELD] : legacy?.version);
  const migrated = migrateKeybindings(bindings, stamp, file !== null || legacy !== null);
  const write = file && !legacy && !migrated.changed
    ? null
    : { set: { [KEYBINDINGS_VERSION_FIELD]: migrated.version }, remove: [], fill: migrated.bindings };
  return { bindings: migrated.bindings, version: migrated.version, write };
}

/** The legacy overrides with the pre-ledger sidebar migration (#1309)
 *  applied, if that store never ran it. */
function legacyBindings(legacy: LegacyKeybindings): Bindings {
  const bindings = documentBindings(storedBindings(legacy.bindings));
  return legacy.sidebarMigrated ? bindings : migrateLegacySidebarBinding(bindings);
}
