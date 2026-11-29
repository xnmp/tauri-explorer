# #1956 — Delete confirmation opened in a hidden tab and soft-locked all shortcuts

**Symptom:** Occasionally Delete (key or context menu) showed no confirmation, and afterwards every shortcut was dead until Escape or a restart. First reported on Windows, but not platform-specific.

**Root cause:** Every mounted `ExplorerPane` renders its own `DeleteDialog`, but all of them opened from one window-wide flag (`dialogStore.deletingEntries`). Recently used tabs stay mounted as hidden `.pane-tree.retained` layers (#1173), so a single Delete opened a copy in every mounted pane. `modalOwnership` makes the most recently registered surface top and hides the rest (`.suspended { visibility:hidden }`). After opening a tab and returning to an older one, the top copy sat in the hidden tab: open but invisible, while `hasModalOpen` gated every global shortcut. That copy's confirm would also have run through the hidden pane's explorer.

**Fix:** The confirmation is pane state: `state/delete-request.svelte.ts`, owned by the explorer (`explorer.deleteRequest`, `explorer.cancelDelete`). `DeleteDialog` reads its own pane's request, and `pane-mutations.ts` closes the exact request it confirmed. The global delete fields were removed from `dialogStore`. Input is gated by the mounted `Modal` registering with `modalOwnership`. The Modal is also held unmounted while its tab is retained (`shown` from `PaneLayoutView` → `ExplorerPane` → `DeleteDialog`), because a deferred re-ask (the trash-unavailable permanent-delete offer, `pane-mutations.ts`) can arrive after the user has switched tabs. The request waits on the pane and shows when its tab returns.

**Gotchas worth remembering:**
- A component mounted once per pane must not open from window-wide state. Retained tabs make "per pane" mean "many copies, most of them hidden".
- A window-scoped Modal mounted inside a hidden `.pane-tree.retained` still registers with `modalOwnership` and owns input. `inert` and visibility don't stop that, so anything pane-mounted that can open while its tab is hidden must check that the tab is shown.
- Gating input on a store flag rather than on a mounted surface is the soft-lock pattern again (#584, #585): whenever the flag can be set and the surface not shown, the keyboard dies.
- Diagnosis tip: if Escape revives shortcuts, an invisible modal owns input.
- Rename still uses the global `dialogStore.renamingEntry` and matches entries by path, so a retained tab showing the same folder also mounts an inline editor. It doesn't lock input, but it has the same ownership shape.
- Regression: `e2e/delete-dialog-retained-tab.spec.ts` (fails before the fix: no visible alertdialog), `tests/state/pane-mutation-dialogs.test.ts` § pane-owned delete confirmation.
