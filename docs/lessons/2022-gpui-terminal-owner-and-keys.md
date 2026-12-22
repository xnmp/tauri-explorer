# #2022 — GPUI terminal: a process-wide owner label, and keys before bindings

**Symptom 1.** The headless terminal tests passed one at a time but failed
together: shells showed their first prompt and then never echoed input, or
exited on their own.

**Cause.** `explorer_platform::terminal` keeps one registry per process and
checks each call's owner label; `on_window_destroyed(label)` kills every shell
with that label. The panel first used `gpui-window-<window id>` as the label.
Every `TestAppContext` numbers its first window 1, so parallel tests shared a
label, and one test's window teardown killed the other tests' shells. A
real app could hit the same thing if a window id were ever reused while a
shell of the old window was still exiting.

**Fix.** The label is unique in the process (`ui::terminal::owner_label`: the
window id plus a process-wide counter). The panel kills its shells on
`cx.on_window_closed` for its window and on its own release.

**Symptom 2.** Ctrl+Delete in Quick Open (downvote) did nothing.

**Cause.** GPUI runs key bindings before `on_key_down` and
`capture_key_down` listeners. gpui-component's text field binds Ctrl+Delete
(delete word), so Quick Open's listener never saw it. The terminal has the
same problem for every Explorer binding (Ctrl+F, Ctrl+C, Alt+M chords), so
it was built on the interceptor from the start.

**Fix.** A surface that must own keys registers `cx.intercept_keystrokes`,
which runs before binding dispatch, checks that its window and focus are the
ones it owns, and calls `cx.stop_propagation()`. The terminal routes every
key there (`domain::terminal_keys::KeyRouter` decides which few go back to
Explorer commands); Quick Open takes only Ctrl+Delete. GPUI still delivers
an intercepted key to `on_key_down` listeners on the focus path, so the
terminal handles keys only in the interceptor.

**Tests.** `tests/ui_terminal.rs` runs ten shells in parallel in one process;
`a_focused_terminal_owns_explorer_shortcuts_but_not_core_navigation`;
`tests/ui_workspace.rs::quick_open_downvotes_drop_a_result_from_the_recent_list`.
