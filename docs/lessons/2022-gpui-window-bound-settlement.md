# GPUI: a mutation's app-wide effects must not ride a window callback (#2022)

**Symptom (found by review, batch E).** A copy paused on its conflict
prompt, then its window closed: the copy settled into history, but another
window showing the destination kept its old listing, and its job stayed in
every window's jobs panel forever with a Cancel that did nothing. A delete
whose pane or window closed at once had the same stale listing.

**Cause.** The task awaited the platform work and then ran everything,
pane-local and app-wide alike, in `cx.update(|window, cx| …)` or
`this.update_in(…)`. Those fail once the window or pane is gone, so
`publish(affected)`, `jobs::finish` and the trash/prune notices were skipped
along with the pane's own toast and selection.

**Rule.** Split the continuation: capture an `AsyncApp` (`cx.to_async()`)
before spawning and run the app-wide effects with `app.update(|cx| …)` first
(listings, jobs, history-side notices, open-history moves); only the
pane-local follow-up (selection, editor, the pane's toast) goes through the
window or entity. Likewise, a toast for a window goes to its workspace
entity (`ui::mutations::toast`), not through `window.dispatch_action`, which
a focused modal (the conflict prompt) swallows.

Tests: `tests/ui_history.rs`
`closing_the_window_mid_transfer_still_refreshes_and_ends_the_job`,
`closing_the_window_right_after_a_delete_still_refreshes`,
`a_refused_undo_reports_even_while_a_prompt_has_focus`.
