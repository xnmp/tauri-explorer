<!--
  EntryName - Shared inline rename input/display for all view modes.
  Consolidates useInlineRename composable wiring, the pane's rename request
  ownership, focus $effect, and rename-or-display template.
  Issue: #108, #1960
-->
<script lang="ts">
  import { tick, untrack } from "svelte";
  import type { FileEntry } from "$lib/domain/file";
  import type { ExplorerInstance } from "$lib/state/explorer.svelte";
  import type { RenameRequest } from "$lib/state/rename-request.svelte";
  import { useInlineRename } from "$lib/composables/use-inline-rename.svelte";
  import { renameSuggestionStore } from "$lib/state/rename-suggestion.svelte";
  import { rectDimToCSS } from "$lib/domain/zoom";
  import EntryNameLabel from "./EntryNameLabel.svelte";
  import { useEntryGitStatus } from "$lib/composables/use-entry-git-status.svelte";

  interface Props {
    entry: FileEntry;
    explorer: ExplorerInstance;
    variant: "details" | "list" | "tiles";
    bold?: boolean;
    /** Display text in place of the filename (#1449); rename still edits the filename. */
    label?: string | null;
    /** The directory the entry's Git status is keyed by; defaults to the pane's current path. */
    directory?: string;
    /** Tint the name by its Git status (#1852); off where no status chip is shown (Miller columns). */
    gitTint?: boolean;
    /** The row's listing index, where it has one: with a path listed twice
     *  (lineage), only the occurrence the rename targets may claim it. */
    index?: number;
  }

  let { entry, explorer, variant, bold = false, label, directory, gitTint = true, index }: Props = $props();

  const git = useEntryGitStatus(() => entry.name, () => directory);

  // This row's identity as an editor. The pane's rename request (#1960) is
  // matched by path, and a path can be listed more than once (lineage, peek):
  // the targeted occurrence (`explorer.renameIndex`, the cursor's) claims it;
  // rows without an index (Miller columns) fall back to first to mount.
  const editor = {};
  const occurrence = $derived(index === undefined || explorer.renameIndex < 0 || explorer.renameIndex === index);
  const targeted = $derived(explorer.renameRequest?.entry.path === entry.path && occurrence ? explorer.renameRequest : null);
  const owned = $derived(targeted?.admits(editor) ? targeted : null);
  const isRenaming = $derived(owned !== null);
  $effect(() => {
    const request = targeted;
    if (!request) return;
    untrack(() => request.claim(editor));
    return () => request.release(editor);
  });

  // State mirror of `owned`: the box's blur runs while this row is destroyed,
  // after its deriveds are gone. Synced before the DOM updates, so a closed
  // request is already null when its unmounting input blurs.
  let ownedRequest = $state.raw<RenameRequest | null>(null);
  $effect.pre(() => { ownedRequest = owned; });

  const rename = useInlineRename(() => explorer, () => ownedRequest);

  // AI autocomplete hint (#215): shown once the provider (ai-rename plugin)
  // returns a suggestion, hidden as soon as the input already holds it.
  let suggestionRef = $state<HTMLElement | null>(null);
  const suggestedName = $derived(
    isRenaming ? renameSuggestionStore.displaySuggestionFor(entry.path) : null,
  );
  const showSuggestion = $derived(
    suggestedName !== null && suggestedName !== rename.editedName && !rename.submittingRename,
  );

  function acceptSuggestionFromHint(): void {
    rename.acceptSuggestion(entry);
    tick().then(autoSizeRename);
  }

  /** Tiles only: the rename textarea floats with a dynamic height, so the
   *  hint's vertical position must be computed, not styled. */
  function positionTileSuggestion(): void {
    if (variant !== "tiles") return;
    const el = rename.renameInputRef;
    if (!el || !suggestionRef) return;
    suggestionRef.style.top = `${el.offsetTop + el.offsetHeight + 4}px`;
  }

  $effect(() => {
    if (showSuggestion && variant === "tiles") {
      tick().then(positionTileSuggestion);
    }
  });

  function onRenameKeydown(e: KeyboardEvent): void {
    if (rename.handleRenameKeydown(e, entry.name, entry)) {
      // Tab filled in the suggestion — the box must grow to fit it.
      tick().then(autoSizeRename);
    }
  }

  // Focus the rename input when this editor mounts for a request. Keyed on
  // the request and input, rather than the listing entry identity: silent
  // refreshes mid-rename replace the entry object. The draft lives on the
  // request, so a remount (row scrolled back, view switched) resumes it.
  $effect(() => {
    const request = owned;
    const input = rename.renameInputRef;
    if (!request || !input) return;
    untrack(() => {
      rename.focusAndSelect(request);
      tick().then(autoSizeRename);
    });
  });

  // Commit the rename when the user points at anything outside the box (e.g.
  // clicks another file). We can't rely on the input's native blur: on
  // Windows/macOS the file items call preventDefault() on mousedown for pointer
  // drag, which keeps focus on the input so blur never fires. A capture-phase
  // pointerdown listener runs before those handlers and commits explicitly.
  $effect(() => {
    if (!isRenaming) return;
    const onPointerDown = (e: PointerEvent) => {
      const el = rename.renameInputRef;
      if (el && e.target instanceof Node && el.contains(e.target)) return;
      // Clicking the autocomplete hint accepts the suggestion — it must not
      // count as "outside" and commit the rename first.
      if (suggestionRef && e.target instanceof Node && suggestionRef.contains(e.target)) return;
      rename.handleRenameBlur(entry.name);
    };
    window.addEventListener("pointerdown", onPointerDown, true);
    return () => window.removeEventListener("pointerdown", onPointerDown, true);
  });

  // Shared off-DOM canvas for measuring text width in the input's own font.
  let measureCtx: CanvasRenderingContext2D | null = null;
  function measureTextWidth(text: string, font: string): number {
    if (!measureCtx) measureCtx = document.createElement("canvas").getContext("2d");
    if (!measureCtx) return text.length * 8; // crude fallback
    measureCtx.font = font;
    return measureCtx.measureText(text).width;
  }

  /**
   * Size the rename box to its content so it's never shorter than the filename
   * and never gratuitously wide.
   *
   * - Tiles: a centered floating box that grows in WIDTH to fit the name (up to
   *   a cap), then wraps and grows in height beyond the cap.
   * - Details/List: a single-line box that fills at least its cell and grows
   *   wider to fit a long name (up to a cap), overflowing neighbouring columns.
   */
  function autoSizeRename(): void {
    const el = rename.renameInputRef;
    if (!el) return;
    const cs = getComputedStyle(el);
    const chrome =
      parseFloat(cs.paddingLeft) + parseFloat(cs.paddingRight) +
      parseFloat(cs.borderLeftWidth) + parseFloat(cs.borderRightWidth);
    const textW = measureTextWidth(el.value || " ", cs.font);

    if (variant === "tiles") {
      // Keep the box only modestly wider than a tile: a long name wraps to a
      // few lines rather than stretching into one very wide line.
      const MIN = 64;
      const MAX = 200;
      const w = Math.min(MAX, Math.max(MIN, Math.ceil(textW + chrome + 8)));
      el.style.width = `${w}px`;
      // Grow height only when the (capped-width) text has to wrap.
      el.style.height = "auto";
      el.style.height = `${(el as HTMLTextAreaElement).scrollHeight + 2}px`;
      // Nudge the centered box back inside the visible tiles area so an edge
      // tile's box isn't cropped by the pane boundary.
      el.style.transform = "translateX(-50%)";
      const scroller = el.closest<HTMLElement>(".tiles-view");
      if (scroller) {
        const PAD = 8;
        const box = el.getBoundingClientRect();
        const area = scroller.getBoundingClientRect();
        let nudge = 0;
        if (box.left < area.left + PAD) nudge = area.left + PAD - box.left;
        else if (box.right > area.right - PAD) nudge = area.right - PAD - box.right;
        if (nudge !== 0) {
          el.style.transform = `translateX(calc(-50% + ${rectDimToCSS(nudge)}px))`;
        }
      }
      positionTileSuggestion();
    } else {
      // Size to the name: snug for a short name (just text + padding + a little
      // caret room), growing only up to a modest cap for a long one (then it
      // scrolls). Not floored to the column width, so a short name hugs its text.
      // width = text + symmetric padding/border only (+1px so the caret at the
      // end isn't clipped). A larger buffer would all land on the right, since
      // the text is left-aligned, making the box look lopsided.
      const MIN = 32;
      const MAX = 340;
      const w = Math.min(MAX, Math.max(MIN, Math.ceil(textW) + chrome + 1));
      el.style.width = `${w}px`;
    }
  }
</script>

{#if isRenaming}
  {#if variant === "tiles"}
    <!-- The name stays in flow (invisible) so the tile keeps EXACTLY its
         pre-rename height — the rename box floats above it absolutely and
         therefore never shifts neighbouring tiles, however many lines it grows
         to. -->
    <div class="tile-rename-anchor">
      <EntryNameLabel name={entry.name} variant="tiles" placeholder />
      <!-- svelte-ignore a11y_autofocus -->
      <textarea
        autocorrect="off"
        autocapitalize="none"
        spellcheck="false"
        class="rename-input tile-rename"
        data-region="entry-name"
        data-rename-field
        class:error={!!rename.renameError}
        bind:value={rename.editedName}
        bind:this={rename.renameInputRef}
        oninput={autoSizeRename}
        onkeydown={onRenameKeydown}
        onblur={(e) => rename.handleRenameBlur(entry.name, e.currentTarget)}
        onclick={(e) => e.stopPropagation()}
        ondblclick={(e) => e.stopPropagation()}
        readonly={rename.submittingRename}
        aria-busy={rename.submittingRename}
        rows="1"
        autofocus
      ></textarea>
      {#if showSuggestion}
        <button
          type="button"
          class="rename-suggestion tiles"
          bind:this={suggestionRef}
          onpointerdown={(e) => e.preventDefault()}
          onmousedown={(e) => e.preventDefault()}
          onclick={(e) => { e.stopPropagation(); acceptSuggestionFromHint(); }}
          ondblclick={(e) => e.stopPropagation()}
          title="Press Tab to accept"
        >
          <span class="suggestion-spark" aria-hidden="true">✦</span>
          <span class="suggestion-name">{suggestedName}</span>
          <kbd>Tab</kbd>
        </button>
      {/if}
    </div>
  {:else}
    <span class="rename-wrap">
      <!-- svelte-ignore a11y_autofocus -->
      <input
        autocorrect="off"
        autocapitalize="none"
        spellcheck="false"
        type="text"
        class="rename-input rename-row"
        data-region="entry-name"
        data-rename-field
        class:error={!!rename.renameError}
        bind:value={rename.editedName}
        bind:this={rename.renameInputRef}
        oninput={autoSizeRename}
        onkeydown={onRenameKeydown}
        onblur={(e) => rename.handleRenameBlur(entry.name, e.currentTarget)}
        onclick={(e) => e.stopPropagation()}
        ondblclick={(e) => e.stopPropagation()}
        readonly={rename.submittingRename}
        aria-busy={rename.submittingRename}
        autofocus
      />
      {#if showSuggestion}
        <button
          type="button"
          class="rename-suggestion"
          bind:this={suggestionRef}
          onpointerdown={(e) => e.preventDefault()}
          onmousedown={(e) => e.preventDefault()}
          onclick={(e) => { e.stopPropagation(); acceptSuggestionFromHint(); }}
          ondblclick={(e) => e.stopPropagation()}
          title="Press Tab to accept"
        >
          <span class="suggestion-spark" aria-hidden="true">✦</span>
          <span class="suggestion-name">{suggestedName}</span>
          <kbd>Tab</kbd>
        </button>
      {/if}
    </span>
  {/if}
{:else}
  <EntryNameLabel name={entry.name} {variant} {bold} text={label} prompt={explorer.lineageLabels?.prompt(entry.path)} path={entry.path} revision={`${entry.modified}:${entry.size}`} git={gitTint ? git.presentation : null} />
{/if}

<style>
  /* Rename input — shared across all variants */
  .rename-input {
    flex: 1;
    min-width: 0;
    padding: 2px 6px;
    margin: -3px 0;
    background: var(--control-fill);
    border: 1px solid var(--accent);
    border-radius: var(--radius-sm);
    font: inherit;
    font-size: 13px;
    color: var(--text-primary);
    outline: none;
    box-shadow: 0 0 0 1px var(--accent);
  }

  .rename-input:focus {
    background: var(--control-fill-secondary);
  }

  .rename-input[aria-busy="true"] {
    opacity: 0.6;
  }

  .rename-input.error {
    border-color: var(--system-critical);
    box-shadow: 0 0 0 1px var(--system-critical);
  }

  /* Details / List single-line box. Width is set to fit the name by
     autoSizeRename; it overflows its cell to the right (ancestors lift their
     overflow while renaming), so it must paint opaque and above siblings. */
  .rename-input.rename-row {
    position: relative;
    z-index: 5;
    flex: 0 0 auto;
    /* Pull the box left by its own border (1px) + padding (6px) so the editable
       text sits exactly where the displayed name text was — no sideways jump
       when rename mode opens. */
    margin-left: -7px;
    background: var(--background-solid);
    box-shadow: 0 0 0 1px var(--accent), 0 4px 12px rgba(0, 0, 0, 0.18);
  }

  .rename-input.rename-row:focus {
    background: var(--background-solid);
  }

  .tile-rename-anchor {
    position: relative;
    width: 100%;
  }

  .rename-input.tile-rename {
    position: absolute;
    top: -2px;
    left: 50%;
    transform: translateX(-50%);
    /* Width set to fit content by autoSizeRename; cap as a safety net. */
    max-width: 320px;
    margin: 0;
    text-align: center;
    resize: none;
    line-height: 1.4;
    word-break: break-word;
    overflow-wrap: break-word;
    font-size: 13px;
    /* Height is grown to fit content by autoSizeRename — never scroll. */
    overflow: hidden;
    z-index: 10;
    /* Opaque: the box floats over tile borders and neighbouring names. */
    background: var(--background-solid);
    box-shadow: 0 0 0 1px var(--accent), 0 8px 24px rgba(0, 0, 0, 0.25);
  }

  .rename-input.tile-rename:focus {
    background: var(--background-solid);
  }

  /* Wrapper so the autocomplete hint can anchor below the details/list input.
     Layout-neutral: the input keeps its own explicit width + negative margin. */
  .rename-wrap {
    position: relative;
    display: inline-flex;
    flex: 0 0 auto;
    min-width: 0;
  }

  /* AI autocomplete hint (#215) — floats below the rename box. */
  .rename-suggestion {
    position: absolute;
    top: calc(100% + 4px);
    left: -7px;
    z-index: 6;
    display: inline-flex;
    align-items: center;
    gap: 6px;
    max-width: 340px;
    padding: 3px 8px;
    background: var(--background-solid);
    color: var(--text-primary);
    border: 1px solid var(--control-stroke);
    border-radius: var(--radius-sm);
    font: inherit;
    font-size: 12px;
    white-space: nowrap;
    cursor: pointer;
    box-shadow: 0 4px 12px rgba(0, 0, 0, 0.18);
  }

  .rename-suggestion:hover {
    border-color: var(--accent);
  }

  .rename-suggestion .suggestion-name {
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .suggestion-spark {
    color: var(--accent-text, var(--accent));
    flex: none;
  }

  .rename-suggestion kbd {
    flex: none;
    padding: 0 4px;
    border: 1px solid var(--control-stroke);
    border-radius: 3px;
    font-size: 10px;
    color: var(--text-secondary, inherit);
    background: var(--control-fill);
  }

  /* Tiles: anchor to the floating textarea's box; top is set by
     positionTileSuggestion() since the textarea's height is dynamic. */
  .rename-suggestion.tiles {
    left: 50%;
    top: 0; /* placeholder — recomputed in JS */
    transform: translateX(-50%);
    z-index: 10;
  }

  /* Name display styles live in EntryNameLabel. */
</style>
