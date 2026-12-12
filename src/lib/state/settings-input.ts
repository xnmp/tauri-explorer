/**
 * The persisted-settings input contract: which values read from
 * settings.json / localStorage may enter live state, and which unknown keys
 * are carried through untouched. Pure; the store supplies its defaults.
 * Split out of `settings.svelte.ts` (file-size budget).
 */

import { isFileViewId } from "$lib/domain/file-view-id";
import { NUMERIC_SETTINGS, isValidNumericSetting, type NumericSettingRule } from "$lib/domain/settings-numbers";
import { foldLegacyCompactLayout } from "$lib/domain/layout-theme-ids";
import { migrateSettings, type SettingsMigration } from "$lib/domain/settings-migration";
import type { Settings } from "./settings-types";

export const MAX_PERSISTED_SETTINGS_BYTES = 1024 * 1024;

export function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

/** Persisted keys this version does not know, kept so a newer version's
 *  settings survive a round trip through this one. */
export function persistedExtras(value: unknown, defaults: Settings): Record<string, unknown> {
  if (!isRecord(value)) return {};
  const known = new Set<string>(Object.keys(defaults));
  return Object.fromEntries(Object.entries(value).filter(([key]) => !known.has(key)));
}

export function persistedSettings(settings: Settings, extras: Record<string, unknown>): Record<string, unknown> {
  return { ...extras, ...settings };
}

const SETTING_ENUMS: Partial<Record<keyof Settings, readonly string[]>> = {
  iconTheme: ["default", "material", "classic", "minimal", "catppuccin"],
  thumbnailSize: ["small", "medium", "large", "xlarge"],
  viewMode: ["details", "list", "tiles"],
  previewPanePosition: ["right", "bottom", "top", "auto"],
  defaultPaneLayout: ["dwindle", "right", "down"],
};

// Exhaustiveness is checked against Settings: a new numeric preference must
// declare its consumer contract in the domain before it can enter live state.
export type NumericSettingsKey = {
  [K in keyof Settings]: Settings[K] extends number ? K : never;
}[keyof Settings];
const SETTING_NUMBER_RULES: Record<NumericSettingsKey, NumericSettingRule> = NUMERIC_SETTINGS;

export function boundedPersistedInput(value: unknown): unknown {
  try {
    return JSON.stringify(value).length <= MAX_PERSISTED_SETTINGS_BYTES ? value : {};
  } catch {
    return {};
  }
}

/** Keep only values satisfying the existing Settings contract. */
export function normalizeSettingsInput(value: unknown, defaults: Settings): Partial<Settings> {
  if (!isRecord(value)) return {};
  const normalized: Partial<Settings> = {};
  for (const key of Object.keys(defaults) as (keyof Settings)[]) {
    const candidate = value[key];
    const fallback = defaults[key];
    if (candidate === undefined) continue;
    if (key === "terminalShortcuts" || key === "pluginsEnabled" || key === "pluginColumnVisibility") {
      if (!isRecord(candidate)) continue;
      const expected = key === "terminalShortcuts" ? "string" : "boolean";
      (normalized as Record<string, unknown>)[key] = Object.fromEntries(
        Object.entries(candidate).filter(([, entry]) => typeof entry === expected),
      );
      continue;
    }
    if (key === "navBarButtons" || key === "columnVisibility") {
      if (!isRecord(candidate) || !isRecord(fallback)) continue;
      (normalized as Record<string, unknown>)[key] = {
        ...fallback,
        ...Object.fromEntries(
          Object.keys(fallback)
            .filter((nestedKey) => typeof candidate[nestedKey] === typeof fallback[nestedKey])
            .map((nestedKey) => [nestedKey, candidate[nestedKey]]),
        ),
      };
      continue;
    }
    if (typeof fallback === "number") {
      if (isValidNumericSetting(SETTING_NUMBER_RULES[key as NumericSettingsKey], candidate)) {
        (normalized as Record<string, unknown>)[key] = candidate;
      }
      continue;
    }
    if (typeof candidate !== typeof fallback) continue;
    if (key === "defaultFileView" && candidate !== "" && !isFileViewId(candidate as string)) continue;
    const allowed = SETTING_ENUMS[key];
    if (allowed && !allowed.includes(candidate as string)) continue;
    (normalized as Record<string, unknown>)[key] = candidate;
  }
  return normalized;
}

/** A settings.json blob parsed, migrated and split into known settings and
 *  carried-through extras. */
export interface ParsedSettingsBlob {
  settings: Settings;
  extras: Record<string, unknown>;
  /** The keys of the file this version knows. */
  fileKeys: ReadonlySet<string>;
  /** The file object and the migrated object, when a migration changed it. */
  migration: { from: Record<string, unknown>; to: Record<string, unknown> } | null;
}

/**
 * Parse and migrate a settings.json blob. Returns null when the text is not
 * a usable settings object, so callers can distinguish "nothing to adopt"
 * from "adopted". `migrations` is empty for a blob that must be taken as
 * written, its stamp included.
 */
export function parseSettingsBlob(
  raw: string,
  defaults: Settings,
  migrations?: readonly SettingsMigration[],
): ParsedSettingsBlob | null {
  try {
    if (raw.length > MAX_PERSISTED_SETTINGS_BYTES) return null;
    // A Windows editor's UTF-8 BOM; the merge writer drops it on rewrite.
    const parsed = JSON.parse(raw.replace(/^\uFEFF/, "")) as unknown;
    if (!isRecord(parsed)) return null;
    const loaded = normalizeSettingsInput(parsed, defaults);
    const { settings: migrated, changed } = migrateSettings(loaded, defaults, migrations, parsed);
    // The Compact layout became the compact setting (#1878). Not a ledger
    // entry: a downgraded build can write the old id under a newer stamp.
    const settings = foldLegacyCompactLayout(migrated);
    const extras = persistedExtras(parsed, defaults);
    return {
      settings,
      extras,
      fileKeys: new Set(Object.keys(loaded)),
      migration: changed || settings !== migrated ? { from: parsed, to: persistedSettings(settings, extras) } : null,
    };
  } catch {
    return null;
  }
}

/**
 * The file as read, with what belongs to this window kept: keys it changed
 * that the file may not hold yet (#2093), and the per-window preview pane
 * (#2110).
 */
export function keepLocal(
  file: { settings: Settings; extras: Record<string, unknown> },
  live: { settings: Settings; extras: Record<string, unknown> },
  dirtyKeys: Iterable<string>,
): { settings: Settings; extras: Record<string, unknown> } {
  const next: Record<string, unknown> = { ...file.settings, showPreviewPane: live.settings.showPreviewPane };
  const extras = { ...file.extras };
  const liveSettings = live.settings as unknown as Record<string, unknown>;
  for (const key of dirtyKeys) {
    if (Object.hasOwn(liveSettings, key)) next[key] = liveSettings[key];
    else if (Object.hasOwn(live.extras, key)) extras[key] = live.extras[key];
    else delete extras[key];
  }
  return { settings: next as unknown as Settings, extras };
}
