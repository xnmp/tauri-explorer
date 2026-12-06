<!--
  Inline new folder creation input.
  Extracted from FileList.svelte — was duplicated across details/list/tiles views.
-->
<script lang="ts" module>
  import type { FileEntry } from "$lib/domain/file";

  /**
   * Sentinel entry the views prepend to their items while a folder is being
   * created, so the editor renders as the FIRST ROW INSIDE the virtualized
   * list instead of a band above the whole pane (#257). The NUL byte makes
   * the path impossible for a real entry.
   */
  export const NEW_FOLDER_SENTINEL: FileEntry = {
    name: "\u0000new-folder",
    kind: "directory",
    path: "\u0000new-folder",
    size: 0,
    modified: "",
  };

  export function isNewFolderSentinel(entry: FileEntry): boolean {
    return entry === NEW_FOLDER_SENTINEL;
  }
</script>

<script lang="ts">
  import { toWireText } from "$lib/domain/wire-name";
  import type { ExplorerInstance } from "$lib/state/explorer.svelte";
  import FileIcon from "./FileIcon.svelte";
  import RowIcon from "./RowIcon.svelte";
  import { settingsStore } from "$lib/state/settings.svelte";
  import { tick } from "svelte";
  import { windowTabsManager } from "$lib/state/window-tabs.svelte";

  interface Props {
    explorer: ExplorerInstance;
    variant: "details" | "list" | "tiles";
    /** Column-flow List slot (Folder Peek): fixed 30px slot, overlaid error. */
    columns?: boolean;
  }

  let { explorer, variant, columns = false }: Props = $props();

  const isFile = $derived(explorer.newEntryKind === "file");
  // Preview entry used solely to pick the correct icon for the inline row.
  const iconEntry = $derived<FileEntry>(
    isFile
      ? { name: "New File", kind: "file", path: "", size: 0, modified: "" }
      : { name: "New folder", kind: "directory", path: "", size: 0, modified: "" }
  );

  // Mirror the real rows' geometry (#2054): the thumbnail box when row
  // thumbnails are on, and the Folder Peek caret gutter when carets show.
  const thumbnails = $derived(settingsStore.state.rowThumbnails);
  const caretGutter = $derived(explorer.peekCaretsShown);

  let newFolderName = $state("New folder");
  let newFolderInput = $state<HTMLInputElement | null>(null);
  let newFolderError = $state<string | null>(null);
  let submitting = $state(false);

  function getNextName(): string {
    const base = isFile ? "New File" : "New folder";
    const kind = isFile ? "file" : "directory";
    const existingNames = new Set(
      explorer.ownDisplayEntries
        .filter((e) => e.kind === kind)
        .map((e) => e.name.toLowerCase())
    );
    if (!existingNames.has(base.toLowerCase())) return base;
    for (let i = 2; ; i++) {
      const candidate = `${base} ${i}`;
      if (!existingNames.has(candidate.toLowerCase())) return candidate;
    }
  }

  $effect(() => {
    if (explorer.isCreatingFolder && newFolderInput) {
      newFolderName = getNextName();
      newFolderError = null;
      tick().then(() => {
        if (!explorer.isCreatingFolder || windowTabsManager.getActiveExplorer() !== explorer) return;
        newFolderInput?.focus();
        newFolderInput?.select();
      });
    }
  });

  async function confirmNewFolder(): Promise<void> {
    // Guard against double submission — Enter triggers confirm and the
    // resulting blur would otherwise call createFolder a second time.
    if (submitting) return;
    // Typed text becomes a wire name: reserved characters are escaped (#1592).
    const name = toWireText(newFolderName.trim());
    if (!name) {
      explorer.cancelInlineNewFolder();
      return;
    }
    submitting = true;
    try {
      const error = isFile
        ? await explorer.createFile(name)
        : await explorer.createFolder(name);
      if (error) {
        newFolderError = error;
      }
    } finally {
      submitting = false;
    }
  }

  function handleKeydown(event: KeyboardEvent): void {
    if (event.key === "Enter") {
      event.preventDefault();
      confirmNewFolder();
    } else if (event.key === "Escape") {
      event.preventDefault();
      explorer.cancelInlineNewFolder();
    }
  }
</script>

{#if variant === "details"}
  <!-- Same box, grid and Name cell as FileItem, so the icon and the typed
       name sit exactly where a real row's do (#2054). -->
  <div class="inline-new-folder details-inline-new-folder">
    <div class="new-folder-name-cell">
      {#if caretGutter}<span class="new-folder-caret-slot" aria-hidden="true"></span>{/if}
      <span class="new-folder-icon" class:thumbnail={thumbnails}>
        <RowIcon entry={iconEntry} />
      </span>
      <input
        autocorrect="off"
        autocapitalize="none"
        spellcheck="false"
        type="text"
        class="new-folder-input"
        bind:value={newFolderName}
        bind:this={newFolderInput}
        onkeydown={handleKeydown}
        onblur={() => confirmNewFolder()}
        class:error={newFolderError !== null}
      />
    </div>
    {#if newFolderError}
      <span class="new-folder-error">{newFolderError}</span>
    {/if}
  </div>
{:else if variant === "list"}
  <div class="inline-new-folder list-inline-new-folder" class:list-columns-slot={columns} class:carets={columns && caretGutter}>
    <span class="list-icon" class:thumbnail={thumbnails}>
      <RowIcon entry={iconEntry} />
    </span>
    <input
      autocorrect="off"
      autocapitalize="none"
      spellcheck="false"
      type="text"
      class="new-folder-input"
      bind:value={newFolderName}
      bind:this={newFolderInput}
      onkeydown={handleKeydown}
      onblur={() => confirmNewFolder()}
      class:error={newFolderError !== null}
    />
    {#if newFolderError}
      <span class="new-folder-error">{newFolderError}</span>
    {/if}
  </div>
{:else}
  <div class="tile-item tile-inline-new-folder">
    <div class="tile-icon">
      <FileIcon entry={iconEntry} size="large" />
    </div>
    <input
      autocorrect="off"
      autocapitalize="none"
      spellcheck="false"
      type="text"
      class="new-folder-input tile-new-folder-input"
      bind:value={newFolderName}
      bind:this={newFolderInput}
      onkeydown={handleKeydown}
      onblur={() => confirmNewFolder()}
      class:error={newFolderError !== null}
    />
    {#if newFolderError}
      <span class="new-folder-error">{newFolderError}</span>
    {/if}
  </div>
{/if}

<style>
  .inline-new-folder {
    display: flex;
    align-items: center;
    gap: 8px;
    box-sizing: border-box;
    /* The real rows' box: a transparent border with the selection-indicator
       edge, so content starts at the same x (#2054). */
    border: 1px solid transparent;
    border-left-width: var(--selection-indicator-width);
    border-radius: var(--radius-sm);
    background: color-mix(in srgb, var(--accent) 15%, transparent);
  }

  /* Details: FileItem's grid, padding and Name cell (#2054). The editor stays
     inside the Name column, and the error takes the columns after it. */
  .details-inline-new-folder {
    display: grid;
    grid-template-columns: var(--details-grid-columns, var(--col-name, 300px) var(--col-date, 180px) var(--col-type, 120px) var(--col-size, 90px) var(--col-length, 90px) var(--col-resolution, 160px) var(--col-opened, 180px));
    gap: 0;
    padding: 4px 16px;
    height: var(--details-row-height, 32px); /* Details slots follow the layout */
  }

  .new-folder-name-cell {
    display: flex;
    align-items: center;
    gap: 10px;
    min-width: 0;
  }

  /* FileItem's .peek-caret-slot: an empty gutter, since a new folder has no peek yet. */
  .new-folder-caret-slot {
    width: 22px;
    flex: 0 0 22px;
    margin-right: -10px;
  }

  .new-folder-icon {
    display: flex;
    align-items: center;
    justify-content: center;
    width: 22px;
    height: 22px;
    flex-shrink: 0;
  }

  .new-folder-icon.thumbnail {
    width: auto;
    height: auto;
  }

  .details-inline-new-folder .new-folder-error {
    grid-column: 2 / -1;
    padding-left: 8px;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .new-folder-input {
    flex: 1;
    min-width: 0;
    height: 24px;
    padding: 0 6px;
    border: 1px solid var(--accent);
    border-radius: 3px;
    background: var(--control-fill);
    font-family: inherit;
    font-size: 13px; /* the row name's size */
    color: var(--text-primary);
    outline: none;
  }

  /* Pull the box left by its border (1px) + padding (6px) so the typed text
     starts where a row's name does, like the rename box (EntryName). */
  .details-inline-new-folder .new-folder-input,
  .list-inline-new-folder .new-folder-input {
    margin-left: -7px;
  }

  .new-folder-input.error {
    border-color: #c42b1c;
  }

  .new-folder-error {
    font-size: 11px;
    color: #c42b1c;
    white-space: nowrap;
  }

  /* List view variant: ListView's .list-item box */
  .list-inline-new-folder {
    padding: 4px 8px;
    height: auto;
  }

  /* Column-flow List (Folder Peek): ListColumnsView's .list-entry box,
     centred in its slot, with the caret gutter when carets show. */
  .list-inline-new-folder.list-columns-slot {
    padding: 4px 8px;
    height: calc(var(--list-slot-height, 30px) - 4px);
    margin: 2px 0;
    position: relative;
  }

  .list-inline-new-folder.list-columns-slot.carets {
    padding-left: 24px;
  }

  .list-columns-slot .new-folder-input { min-width: 0; }
  .list-columns-slot .new-folder-error {
    position: absolute;
    top: 100%;
    left: 8px;
    z-index: 3;
    background: var(--control-fill);
  }

  .list-inline-new-folder .list-icon {
    display: flex;
    align-items: center;
    width: 16px;
    height: 16px;
    flex-shrink: 0;
  }

  .list-inline-new-folder .list-icon.thumbnail {
    width: auto;
    height: auto;
  }

  /* Tiles view variant */
  .tile-inline-new-folder {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 4px;
    padding: var(--tile-padding, 12px 8px 10px);
    background: color-mix(in srgb, var(--accent) 15%, transparent);
    border-radius: var(--radius-md, 6px);
    height: fit-content;
  }

  .tile-new-folder-input {
    width: 100%;
    text-align: center;
    font-size: 13px;
  }

  .tile-icon {
    display: flex;
    align-items: center;
    justify-content: center;
    width: var(--tile-icon-size, 64px);
    height: var(--tile-icon-size, 64px);
    flex-shrink: 0;
  }

  /* Scale the SVG to match the current tile size */
  .tile-icon > :global(svg) {
    flex-shrink: 0;
    transform: scale(var(--tile-icon-scale, 1));
  }

  .tile-item {
    display: flex;
    flex-direction: column;
    align-items: center;
  }
</style>
