<!--
  KeybindingsSettings component - Customizable keyboard shortcuts UI
  Issue: tauri-explorer-oytv
-->
<script lang="ts">
  import { onMount, onDestroy } from "svelte";
  import { getAllCommands, getCategoryLabel, type Command, type CommandCategory } from "$lib/state/commands.svelte";
  import { keybindingsStore } from "$lib/state/keybindings.svelte";
  import {
    eventToShortcutString,
    isChordShortcut,
    parseChord,
    parseShortcut,
    formatShortcut,
  } from "$lib/domain/keybinding-parser";
  import { chordPrefixFallbackLabel } from "$lib/domain/window-keys";
  import { planShortcutImport } from "$lib/domain/shortcut-import";
  import { KEYBINDINGS_VERSION_FIELD } from "$lib/domain/keybindings-file";
  import { createShortcutRecorder } from "$lib/state/shortcut-recorder";
  import type { RecordingMode, ShortcutRecording } from "$lib/domain/shortcut-recording";

  /** Currently recording shortcut for this command ID */
  let recording = $state<ShortcutRecording | null>(null);
  let recordingStatus = $state<string | null>(null);
  const recorder = createShortcutRecorder((value) => { recording = value; }, () => { recordingStatus = "Chord recording timed out. Try again."; });

  /** Conflict info when recording */
  let conflictInfo = $state<{ targetId: string; commandIds: string[]; labels: string[]; shortcut: string; mode: RecordingMode } | null>(null);

  /** Search filter */
  let searchQuery = $state("");

  /** Commands with shortcuts, filtered by search and grouped by category */
  const groupedCommands = $derived.by(() => {
    let commands = getAllCommands().filter(cmd => cmd.shortcut);

    // Apply search filter
    const query = searchQuery.trim().toLowerCase();
    if (query) {
      commands = commands.filter(cmd =>
        cmd.label.toLowerCase().includes(query) ||
        getCategoryLabel(cmd.category).toLowerCase().includes(query) ||
        (keybindingsStore.getDisplayShortcut(cmd.id) || "").toLowerCase().includes(query)
      );
    }

    // Group by category
    const groups = new Map<CommandCategory, Command[]>();
    for (const cmd of commands) {
      const existing = groups.get(cmd.category) || [];
      groups.set(cmd.category, [...existing, cmd]);
    }

    return groups;
  });

  /** Total filtered command count for empty state */
  const filteredCount = $derived([...groupedCommands.values()].reduce((sum, cmds) => sum + cmds.length, 0));

  /** Start recording a new shortcut */
  function startRecording(commandId: string, mode: RecordingMode = "single"): void {
    recorder.start(commandId, mode);
    conflictInfo = null;
    recordingStatus = null;
  }

  /** Cancel recording */
  function cancelRecording(): void {
    recorder.cancel();
    conflictInfo = null;
  }

  /**
   * Handle keyboard event during recording.
   * Uses capture phase to intercept events before they reach other handlers.
   */
  function handleRecordKeydown(event: KeyboardEvent): void {
    if (!recording && !conflictInfo) return;

    // Capture stops the page handler: update its shared Super overlay here.
    keybindingsStore.trackModifierKey(event, true);
    event.preventDefault();
    event.stopPropagation();
    event.stopImmediatePropagation();

    // Escape cancels recording
    if (event.key === "Escape") {
      cancelRecording();
      return;
    }
    if (event.repeat) return;

    // Convert event to shortcut string
    const shortcutString = eventToShortcutString(event, { metaHeld: keybindingsStore.trackedMetaHeld });
    if (!shortcutString) return; // Modifier-only press

    if (!recording && conflictInfo) startRecording(conflictInfo.targetId, conflictInfo.mode);
    const mode = recording!.mode;
    const completed = recorder.capture(shortcutString);
    if (!completed) return;

    // Check for conflicts
    const conflicts = keybindingsStore.findConflicts(completed.shortcut, completed.commandId);
    const fallbackLabel = chordPrefixFallbackLabel(completed.shortcut);
    const labels = [...new Set([
      ...conflicts.map((id) => getAllCommands().find((command) => command.id === id)?.label ?? id),
      ...(fallbackLabel ? [fallbackLabel] : []),
    ])];
    if (labels.length > 0) {
      conflictInfo = { targetId: completed.commandId, commandIds: conflicts,
        labels, shortcut: completed.shortcut, mode };
      return;
    }

    // Apply the new shortcut
    applyShortcut(completed.commandId, completed.shortcut);
  }

  /** Apply a shortcut and end recording */
  function applyShortcut(commandId: string, shortcut: string): void {
    keybindingsStore.setShortcut(commandId, shortcut);
    recorder.cancel();
    conflictInfo = null;
  }

  /** Explicit override displaces every overlapping binding, including all prefixes. */
  function overrideConflict(): void {
    if (!conflictInfo) return;
    const { commandIds, targetId, shortcut } = conflictInfo;
    keybindingsStore.setShortcuts({ ...Object.fromEntries(commandIds.map((id) => [id, null])), [targetId]: shortcut });
    cancelRecording();
  }

  /** Get shortcut display parts (e.g., ["Ctrl", "P"]) */
  function getShortcutSteps(commandId: string): string[][] {
    const shortcut = keybindingsStore.getDisplayShortcut(commandId);
    return shortcut ? shortcut.split(" ").map((step) => step.split("+")) : [];
  }

  /** Cancel recording when the window loses focus (keys would otherwise stay swallowed app-wide). */
  function handleWindowBlur(): void {
    if (recording || conflictInfo) cancelRecording();
  }

  /** Cancel recording on pointer-down outside the recording row. */
  function handleOutsideRecordingRow(event: Event): void {
    if (!recording && !conflictInfo) return;
    const target = event.target as Element | null;
    if (target?.closest(".shortcut-row.recording")) return;
    cancelRecording();
  }

  function handleRecordKeyup(event: KeyboardEvent): void {
    keybindingsStore.trackModifierKey(event, false);
  }

  // Use window-level event listeners in capture phase when recording
  // This ensures we intercept events before any other handler
  onMount(() => {
    window.addEventListener("keydown", handleRecordKeydown, true);
    window.addEventListener("keyup", handleRecordKeyup, true);
    window.addEventListener("blur", handleWindowBlur);
    window.addEventListener("pointerdown", handleOutsideRecordingRow, true);
    window.addEventListener("focusin", handleOutsideRecordingRow);
  });

  let importInput: HTMLInputElement;
  let importStatus = $state<string | null>(null);

  function exportKeybindings(): void {
    // The same document as keybindings.json, so either can be imported (#2176).
    const data = JSON.stringify(keybindingsStore.document, null, 2);
    const blob = new Blob([data], { type: "application/json" });
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = "keybindings.json";
    a.click();
    URL.revokeObjectURL(url);
  }

  /** A shortcut string is valid when it parses as a single shortcut or a chord. */
  function isValidShortcutString(shortcut: string): boolean {
    return isChordShortcut(shortcut) ? parseChord(shortcut) !== null : parseShortcut(shortcut) !== null;
  }

  /** Validate and apply imported keybindings; skipped entries are reported. */
  function importKeybindings(text: string): void {
    let parsed: unknown;
    try {
      parsed = JSON.parse(text);
    } catch {
      importStatus = "Import failed: file is not valid JSON";
      return;
    }
    if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) {
      importStatus = "Import failed: expected an object mapping command ids to shortcuts";
      return;
    }

    const knownIds = new Set(getAllCommands().map((c) => c.id));
    const invalid: string[] = [];
    const entries: Array<[string, string | null]> = [];
    for (const [commandId, shortcut] of Object.entries(parsed as Record<string, unknown>)) {
      // This install's defaults, not the exporter's, decide its stamp.
      if (commandId === KEYBINDINGS_VERSION_FIELD) continue;
      const valid =
        knownIds.has(commandId) &&
        (shortcut === null || (typeof shortcut === "string" && isValidShortcutString(shortcut)));
      if (!valid) {
        invalid.push(commandId);
        continue;
      }
      entries.push([commandId, shortcut as string | null]);
    }
    const current = Object.fromEntries(keybindingsStore.getAllBindings().map(({ commandId }) => [commandId, keybindingsStore.getShortcut(commandId)]));
    const { accepted, conflicts } = planShortcutImport(current, Object.fromEntries(entries));
    keybindingsStore.setShortcuts(accepted);
    const applied = Object.keys(accepted).length;
    const fallbackOverrides = [...new Set(Object.values(accepted).flatMap((shortcut) => {
      const label = shortcut ? chordPrefixFallbackLabel(shortcut) : undefined;
      return label ? [label] : [];
    }))];
    importStatus = [`Imported ${applied} shortcuts`,
      ...(invalid.length ? [`skipped invalid entries: ${invalid.join(", ")}`] : []),
      ...(conflicts.length ? [`skipped conflicting entries: ${conflicts.join(", ")}`] : []),
      ...(fallbackOverrides.length ? [`overrides window shortcuts: ${fallbackOverrides.join(", ")}`] : []),
    ].join("; ");
  }

  function handleImport(event: Event): void {
    const input = event.target as HTMLInputElement;
    const file = input.files?.[0];
    // Reset so selecting the same file again re-triggers the change event
    input.value = "";
    if (!file) return;
    const reader = new FileReader();
    reader.onload = () => importKeybindings(reader.result as string);
    reader.readAsText(file);
  }

  onDestroy(() => {
    recorder.cancel();
    window.removeEventListener("keydown", handleRecordKeydown, true);
    window.removeEventListener("keyup", handleRecordKeyup, true);
    window.removeEventListener("blur", handleWindowBlur);
    window.removeEventListener("pointerdown", handleOutsideRecordingRow, true);
    window.removeEventListener("focusin", handleOutsideRecordingRow);
  });
</script>

<div class="keybindings-settings">
  <div class="keybindings-header">
    <input
      autocorrect="off"
      autocapitalize="none"
      spellcheck="false"
      type="text"
      class="search-input"
      data-autofocus
      aria-label="Search shortcuts"
      placeholder="Search shortcuts..."
      bind:value={searchQuery}
    />
    <button class="header-btn" onclick={exportKeybindings} title="Export keybindings to file">
      Export
    </button>
    <button class="header-btn" onclick={() => importInput.click()} title="Import keybindings from file">
      Import
    </button>
    <input type="file" accept=".json" bind:this={importInput} onchange={handleImport} style="display:none" />
    <button class="reset-all-btn" onclick={() => keybindingsStore.resetAllToDefaults()}>
      Reset All
    </button>
  </div>

  {#if importStatus}
    <div class="import-status">{importStatus}</div>
  {/if}
  {#if recordingStatus}<div class="import-status" role="status">{recordingStatus}</div>{/if}

  <div class="keybindings-list">
    {#each [...groupedCommands] as [category, commands] (category)}
      <div class="category-group">
        <h4 class="category-title">{getCategoryLabel(category)}</h4>

        {#each commands as cmd (cmd.id)}
          {@const steps = getShortcutSteps(cmd.id)}
          {@const isRecording = recording?.commandId === cmd.id || conflictInfo?.targetId === cmd.id}
          {@const hasCustom = keybindingsStore.hasCustomShortcut(cmd.id)}

          <div class="shortcut-row" class:recording={isRecording} class:customized={hasCustom}>
            <span class="shortcut-action">{cmd.label}</span>

            <div class="shortcut-controls">
              {#if isRecording}
                <div class="recording-indicator">
                  <span class="recording-text" role="status">{recording?.mode === "chord" ? recording.prefix ? `${formatShortcut(recording.prefix)} — Press second key…` : "Press first key…" : "Press keys..."}</span>
                  <button class="cancel-btn" onclick={cancelRecording}>Cancel</button>
                </div>
                {#if conflictInfo}
                  <div class="conflict-warning">
                    <span>Conflicts with {conflictInfo.labels.join(", ")}</span>
                    <button class="override-btn" onclick={overrideConflict}>
                      Override{conflictInfo.labels.length > 1 ? ` ${conflictInfo.labels.length} bindings` : ""}
                    </button>
                  </div>
                {/if}
              {:else}
                <button class="shortcut-btn" onclick={() => startRecording(cmd.id)}>
                  {#if steps.length > 0}
                    {#each steps as parts, step}
                      {#if step > 0}<span class="plus">then</span>{/if}
                      {#each parts as part, i}
                        {#if i > 0}<span class="plus">+</span>{/if}
                        <kbd>{part}</kbd>
                      {/each}
                    {/each}
                  {:else}
                    <span class="unbound">Not set</span>
                  {/if}
                </button>
                <button class="header-btn chord-btn" onclick={() => startRecording(cmd.id, "chord")} aria-label="Record chord">Chord</button>

                {#if hasCustom}
                  <button
                    class="reset-btn"
                    onclick={() => keybindingsStore.resetToDefault(cmd.id)}
                    title="Reset to default"
                  >
                    ↺
                  </button>
                {/if}
              {/if}
            </div>
          </div>
        {/each}
      </div>
    {/each}

    {#if filteredCount === 0}
      <div class="no-results">No shortcuts found</div>
    {/if}
  </div>
</div>

<style>
  .keybindings-settings {
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  .keybindings-header {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    align-items: center;
  }

  .search-input {
    flex: 1;
    min-width: 120px;
    padding: 8px 12px;
    background: var(--control-fill);
    border: 1px solid var(--control-stroke);
    border-radius: var(--radius-sm);
    font-family: inherit;
    font-size: 13px;
    color: var(--text-primary);
    outline: none;
    transition: border-color var(--transition-fast);
  }

  .search-input:focus {
    border-color: var(--accent);
  }

  .search-input::placeholder {
    color: var(--text-tertiary);
  }

  .header-btn {
    padding: 8px 12px;
    background: var(--control-fill);
    border: 1px solid var(--control-stroke);
    border-radius: var(--radius-sm);
    font-family: inherit;
    font-size: 12px;
    color: var(--text-secondary);
    cursor: pointer;
    white-space: nowrap;
  }

  .header-btn:hover {
    background: var(--control-fill-secondary);
    color: var(--text-primary);
  }

  .reset-all-btn {
    padding: 8px 12px;
    background: var(--control-fill);
    border: 1px solid var(--control-stroke);
    border-radius: var(--radius-sm);
    font-family: inherit;
    font-size: 12px;
    color: var(--text-secondary);
    cursor: pointer;
    white-space: nowrap;
  }

  .reset-all-btn:hover {
    background: var(--control-fill-secondary);
    color: var(--text-primary);
  }

  .import-status {
    font-size: 12px;
    color: var(--text-secondary);
    padding: 4px 8px;
    background: var(--subtle-fill-secondary);
    border-radius: var(--radius-sm);
  }

  .keybindings-list {
    display: flex;
    flex-direction: column;
    gap: 16px;
    max-height: 400px;
    overflow-y: auto;
  }

  .category-group {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .category-title {
    font-size: 11px;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.05em;
    color: var(--text-tertiary);
    margin: 0 0 4px 0;
    padding-bottom: 4px;
    border-bottom: 1px solid var(--divider);
  }

  .shortcut-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 6px 8px;
    border-radius: var(--radius-sm);
    transition: background var(--transition-fast);
  }

  .shortcut-row:hover {
    background: var(--subtle-fill-secondary);
  }

  .shortcut-row.recording {
    background: var(--subtle-fill-tertiary);
    flex-wrap: wrap;
    gap: 8px;
  }

  .shortcut-row.recording .shortcut-action { flex-basis: 100%; }
  .shortcut-row.recording .shortcut-controls {
    flex-wrap: wrap;
    flex-shrink: 1;
    min-width: 0;
    width: 100%;
  }

  .shortcut-row.customized .shortcut-action {
    color: var(--accent-text, var(--accent));
  }

  .shortcut-action {
    font-size: 13px;
    color: var(--text-secondary);
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .shortcut-controls {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-shrink: 0;
  }

  .shortcut-btn {
    flex-wrap: wrap;
    display: flex;
    align-items: center;
    gap: 2px;
    padding: 4px 8px;
    background: var(--subtle-fill-tertiary);
    border: 1px solid var(--control-stroke);
    border-radius: var(--radius-sm);
    cursor: pointer;
  }

  .shortcut-btn:hover {
    background: var(--subtle-fill-secondary);
    border-color: var(--accent);
  }

  .shortcut-btn kbd {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-width: 20px;
    height: 20px;
    padding: 0 6px;
    background: var(--background-solid);
    border: 1px solid var(--control-stroke);
    border-radius: 3px;
    font-family: inherit;
    font-size: 11px;
    color: var(--text-secondary);
  }

  .shortcut-btn .plus {
    color: var(--text-tertiary);
    font-size: 10px;
  }

  .shortcut-btn .unbound {
    font-size: 11px;
    color: var(--text-tertiary);
    font-style: italic;
  }

  .reset-btn {
    display: flex;
    align-items: center;
    justify-content: center;
    width: 24px;
    height: 24px;
    padding: 0;
    background: transparent;
    border: none;
    border-radius: var(--radius-sm);
    color: var(--text-tertiary);
    cursor: pointer;
    font-size: 14px;
  }

  .reset-btn:hover {
    background: var(--subtle-fill-secondary);
    color: var(--accent-text, var(--accent));
  }

  .recording-indicator {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .recording-text {
    font-size: 12px;
    color: var(--accent-text, var(--accent));
    animation: pulse 1s ease-in-out infinite;
  }

  @keyframes pulse {
    0%, 100% { opacity: 1; }
    50% { opacity: 0.5; }
  }

  .cancel-btn {
    padding: 4px 8px;
    background: var(--control-fill);
    border: 1px solid var(--control-stroke);
    border-radius: var(--radius-sm);
    font-family: inherit;
    font-size: 11px;
    color: var(--text-secondary);
    cursor: pointer;
  }

  .cancel-btn:hover {
    background: var(--control-fill-secondary);
  }

  .conflict-warning {
    flex-wrap: wrap;
    overflow-wrap: anywhere;
    min-width: 0;
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: 11px;
    color: var(--system-critical-text, var(--system-critical));
    background: rgba(255, 0, 0, 0.1);
    padding: 4px 8px;
    border-radius: var(--radius-sm);
    margin-top: 4px;
  }

  .override-btn {
    padding: 2px 8px;
    background: var(--system-critical);
    border: none;
    border-radius: var(--radius-sm);
    font-family: inherit;
    font-size: 10px;
    color: white;
    cursor: pointer;
    transition: opacity var(--transition-fast);
    white-space: nowrap;
  }

  .override-btn:hover {
    opacity: 0.8;
  }

  .no-results {
    text-align: center;
    color: var(--text-tertiary);
    font-size: 13px;
    padding: 24px;
  }
</style>
