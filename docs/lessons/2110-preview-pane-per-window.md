# #2110: Preview pane toggled in every window

`showPreviewPane` is a field of the shared `settings.json`. Every window
watches that file (ADR 0030 config-change events, `state/config-watch.ts`) and
adopts another window's write through `settingsStore.reloadFromDisk`, so a
toggle in one window opened or closed the pane in all of them.

Fix: `reloadFromDisk` keeps this window's current `showPreviewPane` before
deciding whether the reloaded file differs. The value is still persisted, so a
new window starts from the last value written (`init` adopts it), but an open
window only changes it through its own toggle. No separate per-window store was
added: moving the key out of `Settings` would have meant rewriting the many
browser specs that seed it as a setting.

Lesson: any key in `settings.json` is cross-window by default. A UI state that
belongs to one window must be excluded where the shared file is re-adopted,
not where it is written.

Regression: `tests/state/preview-pane-per-window.test.ts`.

Local note: Vitest and Playwright in a `.claude/worktrees/` checkout hit the
"Tsconfig not found" optimizer failure (#1550); run them from a copy outside
the main checkout.
