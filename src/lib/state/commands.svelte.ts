/**
 * Command registry system for command palette.
 * Issue: tauri-explorer-abm, tauri-explorer-npjh.4
 *
 * Provides a centralized registry for all app commands that can be
 * executed via command palette, keyboard shortcuts, or menus.
 */

import { admitsCommandDestination, type CommandDestination } from "$lib/domain/command-admission";
import { recordAction } from "$lib/api/action-trail";
import { dialogStore } from "./dialogs.svelte";
import { windowTabsManager } from "./window-tabs.svelte";
import { createReactiveRegistry } from "./reactive-registry.svelte";
import { keybindingsStore } from "./keybindings.svelte";
import { loadPersisted, removePersisted } from "./persisted";
import { computeFrecencyScore } from "./frecency.svelte";
import { createHistoryChannel } from "./shared-history";
import { listCommandHistory, recordCommandAccess } from "$lib/api/history";
import { sanitizeCommandHistory, type CommandHistoryEntry } from "$lib/domain/history";

export interface Command extends CommandDestination {
  id: string;
  /** Workspace focus navigation may leave a pane dialog even from its input. */
  allowInDialogInput?: boolean;
  label: string;
  category: CommandCategory;
  /** Default shortcut - actual binding comes from keybindingsStore */
  shortcut?: string;
  handler: () => void | Promise<void>;
  when?: () => boolean;
  /** Hide from command palette (shortcut still works) */
  hidden?: boolean;
  /** Dynamic/ephemeral targets must not evict durable commands from frecency. */
  trackFrecency?: boolean;
  /** For toggle commands: returns the current on/off state so the palette can
   *  show an ON/OFF badge. Omit for non-toggle commands. */
  toggleState?: () => boolean;
}

/** Get the effective display shortcut for a command */
export function getCommandShortcut(commandId: string): string | undefined {
  return keybindingsStore.getDisplayShortcut(commandId);
}

export type CommandCategory =
  | "navigation"
  | "file"
  | "edit"
  | "view"
  | "selection"
  | "bookmarks"
  | "plugins"
  | "general";

const categoryLabels: Record<CommandCategory, string> = {
  navigation: "Navigation",
  file: "File",
  edit: "Edit",
  view: "View",
  selection: "Selection",
  bookmarks: "Bookmarks",
  plugins: "Plugins",
  general: "General",
};

/** Get human-readable category label */
export function getCategoryLabel(category: CommandCategory): string {
  return categoryLabels[category];
}

/** Internal command registry */
const commands = createReactiveRegistry<Command>();

// --- Frecency tracking (shared history store, #2178) ---
// Accesses persist in the platform's history database, which the native shell
// reads too. This window keeps an optimistic copy for ranking and adopts the
// store's history whenever the palette opens.

/** Pre-#2178 home of the history, imported once into an empty store. */
const LEGACY_FRECENCY_KEY = "command-frecency";
const MAX_COMMAND_ENTRIES = 100;
const MAX_ACCESSES = 10;

let frecencyData = $state<CommandHistoryEntry[]>([]);

const commandHistory = createHistoryChannel<CommandHistoryEntry[], { id: string; timestamp: number }>({
  read: async (seed) => {
    const history = await listCommandHistory(seed);
    removePersisted(LEGACY_FRECENCY_KEY);
    return history;
  },
  mutate: ({ id, timestamp }) => recordCommandAccess(id, timestamp),
  seed: () => sanitizeCommandHistory(loadPersisted(LEGACY_FRECENCY_KEY, [], 1_000_000)),
  native: () => true,
  reportError: (error) => console.warn("Command history could not be saved", error),
});

/** Adopt the shared store's command history (importing legacy history once). */
export async function refreshCommandHistory(): Promise<void> {
  await commandHistory.refresh((history) => { frecencyData = sanitizeCommandHistory(history); });
}

function trackCommandUsage(id: string): void {
  const now = Date.now();
  const existing = frecencyData.find((e) => e.id === id);
  if (existing) {
    existing.accesses = [...existing.accesses.slice(-(MAX_ACCESSES - 1)), now];
  } else {
    frecencyData = [...frecencyData, { id, accesses: [now] }];
  }
  if (frecencyData.length > MAX_COMMAND_ENTRIES) {
    const scored = frecencyData.map((e) => ({
      entry: e,
      score: computeFrecencyScore(e.accesses, now),
    }));
    scored.sort((a, b) => b.score - a.score);
    frecencyData = scored.slice(0, MAX_COMMAND_ENTRIES).map((s) => s.entry);
  }
  commandHistory.enqueue({ id, timestamp: now });
}

/** Get commands ranked by frecency score (highest first). */
export function getCommandsByFrecency(): Command[] {
  const now = Date.now();
  const byId = new Map(getAllCommands().map((c) => [c.id, c]));
  return frecencyData
    .map((e) => ({ id: e.id, score: computeFrecencyScore(e.accesses, now) }))
    .filter((e) => e.score > 0)
    .sort((a, b) => b.score - a.score)
    .map((e) => byId.get(e.id))
    .filter(
      (cmd): cmd is Command =>
        cmd !== undefined && !cmd.hidden && (!cmd.when || cmd.when()),
    );
}

/** Get the frecency score for a single command. */
export function getCommandFrecencyScore(id: string): number {
  const entry = frecencyData.find((e) => e.id === id);
  if (!entry) return 0;
  return computeFrecencyScore(entry.accesses, Date.now());
}

// --- Command registry ---

/** Register a command */
export function registerCommand(command: Command): void {
  commands.register(command.id, command, true);
  keybindingsStore.registerDefault(command.id, command.shortcut ?? "");
}

/** Plugin contributions cannot replace an existing command. */
export function registerCommandContribution(command: Command): () => void {
  const dispose = commands.register(command.id, command);
  keybindingsStore.registerDefault(command.id, command.shortcut ?? "");
  return () => { if (dispose()) keybindingsStore.unregisterDefault(command.id); };
}

/** Register multiple commands */
export function registerCommands(cmds: Command[]): void {
  for (const cmd of cmds) {
    registerCommand(cmd);
  }
}

/** Unregister a command */
export function unregisterCommand(id: string): void {
  commands.delete(id);
  keybindingsStore.unregisterDefault(id);
}

/** Get a command by ID */
export function getCommand(id: string): Command | undefined {
  return commands.get(id);
}

/** Get all registered commands */
export function getAllCommands(): Command[] {
  return Array.from(commands.values());
}

/** Get commands filtered by enabled state (excludes hidden commands) */
export function getAvailableCommands(): Command[] {
  return getAllCommands().filter(
    (cmd) => !cmd.hidden && (!cmd.when || cmd.when()),
  );
}

/** Execute a command by ID */
export async function executeCommand(id: string): Promise<boolean> {
  const command = commands.get(id);
  if (!command) {
    console.warn(`Command not found: ${id}`);
    return false;
  }

  if (!admitsCommandDestination(command, windowTabsManager.activePaneId, dialogStore) || (command.when && !command.when())) {
    console.warn(`Command not available: ${id}`);
    return false;
  }

  recordAction(id); // identifier only (#1688)
  try {
    await command.handler();
    if (command.trackFrecency !== false) trackCommandUsage(id);
    return true;
  } catch (err) {
    console.error(`Command failed: ${id}`, err);
    return false;
  }
}
