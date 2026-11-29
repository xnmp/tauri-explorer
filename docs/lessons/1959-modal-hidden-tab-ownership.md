# #1959 — A window Modal inside a hidden tab owned input and locked every shortcut

**Symptom:** After starting "Create pull request…" in the commit graph and pressing Ctrl+T before it loaded, no dialog appeared and every shortcut was dead until Escape. The same happened when a tab was opened without user input (`tauri-explorer --new-tab PATH`) while a graph dialog was open.

**Root cause:** Retained hidden tabs keep their panes mounted (#1173). Dialogs mounted inside a pane (git graph PR, merge and undo dialogs, SCM discard, the Delete confirmation) are window-scoped `Modal`s. They registered with `modalOwnership` whatever their tab's visibility, and `hasWindow()` counted every window-scoped entry without checking `available()`. A dialog opened, or left open, in a hidden tab therefore made `hasModalOpen` true with nothing on screen. #1956 had patched this only for `DeleteDialog`, with a per-dialog `shown` prop.

**Fix:** `PaneLayoutView` provides a tab-visibility context (`state/tab-visibility-context.ts`). `Modal` reports itself unavailable while its tab is hidden, and `modalOwnership.hasWindow()` counts only available surfaces. The dialog stays mounted, so typed input survives. It is suspended (hidden and inert) and takes input again when its tab is shown. DeleteDialog's `shown` threading was removed.

**Gotchas worth remembering:**
- A component's visibility and its claim on window input must come from the same source. A Modal that is inert or visibility-hidden still registered as owning the keyboard.
- Fix it in the shared primitive. A per-dialog guard leaves every other dialog, and the next async opener, exposed.
- Don't unmount a dialog because its tab is hidden: that would destroy plugin pane dialogs (parked with `open=true`) and any typed draft. Make it unavailable instead.
- Regression: `e2e/modal-hidden-tab-ownership.spec.ts` (fails before the fix: the second Ctrl+T is swallowed), `tests/state/modal-ownership.test.ts` (hidden-tab surface).
