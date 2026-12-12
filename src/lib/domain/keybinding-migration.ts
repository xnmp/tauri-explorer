/**
 * Versioned default-shortcut changes for the keybindings store (#2104).
 *
 * WHY THIS EXISTS. Keybindings persist only the user's overrides; every other
 * command follows its registered default. Changing a default in code therefore
 * rebinds that command on every existing install at the next launch, taking
 * away keys users have learned. The settings ledger (`settings-migration.ts`)
 * solves the opposite problem — a persisted value hiding a new default — so it
 * cannot be reused here.
 *
 * The mechanism: the store keeps a version stamp beside the overrides. Each
 * entry below records a command's PREVIOUS default. On the first load that
 * finds a stamp below an entry's version, an existing install gets that
 * previous default pinned as an override (unless it already overrides the
 * command), so nothing it relied on moves. A fresh install pins nothing and
 * gets the new default. Reset to Default then applies the new default.
 *
 * WHEN YOU CHANGE A DEFAULT SHORTCUT: add an entry here, or existing users
 * will find their keys silently rebound.
 */

/** localStorage key holding the ledger stamp beside the overrides. */
export const KEYBINDINGS_VERSION_KEY = "explorer-keybindings-version";

type Bindings = Readonly<Record<string, string | null>>;

/** One command whose default shortcut changed in a given ledger version. */
export interface KeybindingDefaultChange {
  /** Applies to installs whose stored stamp is strictly below this. */
  readonly version: number;
  readonly commandId: string;
  /** The default before the change; null when the command had none. */
  readonly previous: string | null;
}

/** The ledger. Append only; never renumber or remove a shipped entry. */
export const KEYBINDING_DEFAULT_CHANGES: readonly KeybindingDefaultChange[] = [
  // #2104: VSCode's defaults for the closest workbench actions (Explorer view
  // → Miller columns, Color Theme → Switch Theme, Open Recent → Open Recent).
  { version: 1, commandId: "view.toggleSidebar", previous: "Alt+M B" },
  { version: 1, commandId: "general.openTerminal", previous: "Alt+M T" },
  { version: 1, commandId: "view.toggleScmPanel", previous: "Alt+M G" },
  { version: 1, commandId: "view.toggleMillerColumns", previous: "Alt+M E" },
  { version: 1, commandId: "general.openKeybindings", previous: null },
  { version: 1, commandId: "view.switchTheme", previous: null },
  { version: 1, commandId: "recent.openRecent", previous: null },
];

export const CURRENT_KEYBINDINGS_VERSION: number = KEYBINDING_DEFAULT_CHANGES.reduce(
  (max, change) => Math.max(max, change.version),
  0,
);

export interface KeybindingMigrationResult {
  readonly bindings: Record<string, string | null>;
  readonly version: number;
  /** False when nothing needs persisting. */
  readonly changed: boolean;
}

/** Stored overrides as a map; a corrupt value (null, an array, a string)
 *  holds no overrides. */
export function storedBindings(raw: unknown): Record<string, string | null> {
  return typeof raw === "object" && raw !== null && !Array.isArray(raw) ? raw as Record<string, string | null> : {};
}

/** A stored stamp, or 0 when absent or unusable: re-pinning is harmless
 *  (existing overrides win), skipping a pin rebinds the user's keys. */
export function storedKeybindingsVersion(raw: unknown): number {
  if (typeof raw !== "number" || !Number.isFinite(raw) || raw < 0) return 0;
  return Math.floor(raw);
}

/**
 * Pin previous defaults for an existing install, or only stamp a fresh one.
 * A stamp from a newer build is never lowered. Pure: inputs are not mutated.
 */
export function migrateKeybindings(
  bindings: Bindings,
  storedVersion: number,
  existingInstall: boolean,
  changes: readonly KeybindingDefaultChange[] = KEYBINDING_DEFAULT_CHANGES,
): KeybindingMigrationResult {
  const target = changes.reduce((max, change) => Math.max(max, change.version), 0);
  const usable = storedBindings(bindings);
  if (storedVersion >= target) return { bindings: { ...usable }, version: storedVersion, changed: false };
  const pinned = existingInstall
    ? Object.fromEntries(changes
      .filter(change => change.version > storedVersion && !Object.hasOwn(usable, change.commandId))
      .map(change => [change.commandId, change.previous]))
    : {};
  return { bindings: { ...pinned, ...usable }, version: target, changed: true };
}
