/**
 * Composable for inline rename functionality.
 * Encapsulates focus management with extension-aware selection, and
 * keyboard/blur handlers, for the editor that owns a pane's rename request.
 * Issue: tauri-explorer-9djf.2, #1960
 */

import { tick } from "svelte";
import { getFileListFocusReturn } from "$lib/state/file-list-focus-context";
import type { FileEntry } from "$lib/domain/file";
import type { ExplorerInstance } from "$lib/state/explorer.svelte";
import type { RenameRequest } from "$lib/state/rename-request.svelte";
import { renameSuggestionStore } from "$lib/state/rename-suggestion.svelte";
import { applyWordEdit, wordEditCommand } from "$lib/domain/word-boundary";
import { isMac } from "$lib/domain/platform";
import { renameRequest as wireRename } from "$lib/domain/wire-name";

/**
 * `getRequest` is the pane's rename request when this editor owns it, else
 * null. Draft, error and submission live on that request (#1960), so an
 * editor that unmounts and remounts resumes the same edit, and a row that
 * merely lists the same path can never act on it.
 */
export function useInlineRename(getExplorer: () => ExplorerInstance, getRequest: () => RenameRequest | null) {
  const captureFocusReturn = getFileListFocusReturn();
  let renameInputRef = $state<HTMLInputElement | HTMLTextAreaElement | null>(null);
  // Blur can run while this component is being destroyed: read raw state,
  // never a derived owned by the dead effect.
  const isOpen = (request: RenameRequest) => getExplorer().renameRequest === request;

  function focusAndSelect(request: RenameRequest) {
    const first = !request.primed;
    request.primed = true;
    // Ask the (optional) AI provider for a Tab-autocomplete suggestion once
    // per opening. Best-effort and non-blocking; no-op without a provider.
    if (first) renameSuggestionStore.fetch(request.entry);
    tick().then(() => {
      if (!isOpen(request) || getRequest() !== request) return;
      renameInputRef?.focus();
      // A remount keeps the user's draft and caret; only the opening selects.
      if (!first) return;
      const shown = request.draft;
      const lastDot = request.entry.kind === "file" ? shown.lastIndexOf(".") : -1;
      if (lastDot > 0) renameInputRef?.setSelectionRange(0, lastDot);
      else renameInputRef?.select();
    });
  }

  function close(request: RenameRequest) {
    renameSuggestionStore.clearFor(request.entry.path);
    if (isOpen(request)) getExplorer().cancelRename();
  }

  async function confirmRename(currentName: string, request = getRequest()): Promise<boolean> {
    if (!request || request.submitting) return false;
    const trimmed = request.draft.trim();
    if (!trimmed) {
      request.error = "Name cannot be empty";
      return false;
    }
    const wire = wireRename(currentName, trimmed);
    if (!wire) {
      close(request);
      return true;
    }
    request.submitting = true;
    request.error = null;
    try {
      const result = await getExplorer().rename(wire, request);
      const open = getExplorer().renameRequest;
      if (result && open === request) request.error = result;
      else if (!result) renameSuggestionStore.clearFor(request.entry.path);
      // Accepted unless a newer rename opened in this pane meanwhile.
      return !result && (open === null || open === request);
    } catch (error) {
      if (isOpen(request)) request.error = error instanceof Error ? error.message : String(error);
      return false;
    } finally {
      request.submitting = false;
    }
  }

  function cancelRename() {
    const request = getRequest();
    if (request) close(request);
  }

  /** Fill the input with the AI suggestion (Tab / hint click). Returns the
   *  accepted name, or null when there is no suggestion for this entry. */
  function acceptSuggestion(entry: FileEntry): string | null {
    const request = getRequest();
    if (!request) return null;
    // The rename box holds display text; the provider sees wire names and
    // may echo their escapes (ADR 0031).
    const suggested = renameSuggestionStore.displaySuggestionFor(entry.path) ?? "";
    if (!suggested || suggested === request.draft) return null;
    request.draft = suggested;
    tick().then(() => {
      renameInputRef?.focus();
      const end = suggested.length;
      renameInputRef?.setSelectionRange(end, end);
    });
    return suggested;
  }

  /** Handle a rename-box keydown. Returns true when the key filled in the
   *  autocomplete suggestion (caller may want to resize the box). */
  function handleRenameKeydown(event: KeyboardEvent, currentName: string, entry?: FileEntry): boolean {
    if (event.key === "Tab" && !event.shiftKey && entry) {
      const accepted = acceptSuggestion(entry);
      if (accepted !== null) {
        // Keep focus in the box: Tab autocompletes instead of blurring.
        event.preventDefault();
        event.stopPropagation();
        return true;
      }
      return false;
    }
    if (event.key === "Enter") {
      event.preventDefault();
      event.stopPropagation();
      const complete = captureFocusReturn?.();
      void confirmRename(currentName).then((accepted) => complete?.(accepted), () => complete?.(false));
    } else if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      const complete = captureFocusReturn?.();
      cancelRename();
      complete?.(true);
    } else {
      const command = wordEditCommand(event, isMac);
      const input = renameInputRef;
      const request = getRequest();
      if (!command || !input) return false;
      event.preventDefault();
      const next = applyWordEdit({
        value: input.value,
        selectionStart: input.selectionStart ?? 0,
        selectionEnd: input.selectionEnd ?? 0,
        selectionDirection: input.selectionDirection ?? "none",
      }, command, event.shiftKey);
      if (next.value !== input.value) {
        input.value = next.value;
        if (request) request.draft = next.value;
        input.dispatchEvent(new Event("input", { bubbles: true }));
      }
      input.setSelectionRange(next.selectionStart, next.selectionEnd, next.selectionDirection);
    }
    return false;
  }

  /** Leaving the box: commit a changed draft, else cancel. */
  function leave(request: RenameRequest, currentName: string) {
    const trimmed = request.draft.trim();
    if (trimmed && wireRename(currentName, trimmed)) void confirmRename(currentName, request);
    else close(request);
  }

  /**
   * The box lost focus (`input`), or the user pointed outside it (no input).
   * Removing a focused element blurs it, so an editor unmounting with its row
   * (scrolled out of a virtual window, view mode switched) reports a blur that
   * is not the user leaving: the request and draft must stay open for the
   * remounted editor (#1960). Removal is synchronous within the render flush,
   * so the blur is judged once that flush has finished.
   */
  function handleRenameBlur(currentName: string, input?: Element | null) {
    const request = getRequest();
    if (!request) return;
    if (!input) { leave(request, currentName); return; }
    queueMicrotask(() => {
      if (!input.isConnected || !isOpen(request) || document.activeElement === input) return;
      leave(request, currentName);
    });
  }

  return {
    get renameInputRef() { return renameInputRef; },
    set renameInputRef(v) { renameInputRef = v; },
    get editedName() { return getRequest()?.draft ?? ""; },
    set editedName(v) { const request = getRequest(); if (request) request.draft = v; },
    get renameError() { return getRequest()?.error ?? null; },
    get submittingRename() { return getRequest()?.submitting ?? false; },
    focusAndSelect,
    confirmRename,
    cancelRename,
    acceptSuggestion,
    handleRenameKeydown,
    handleRenameBlur,
  };
}
