# A view's release is not its window's close (#2022)

**Symptom.** The GPUI shell's AI requests carry an owner check that must
trip when their window closes (the platform stops the request at its next
check, and the window's caller is cancelled). Hooked to the workspace
view's `cx.on_release`, the check never tripped in a test that closed the
window: the test fixture held a strong `Entity<WorkspaceView>`, so the view
outlived its window. The same holds for any strong handle in the app (a
spawned task that upgraded it, a global that stores one).

**Fix.** Work that belongs to a window ends on `cx.on_window_closed` for
that window id as well as on `on_release`, whichever comes first
(`ui::workspace::ai_filter::WindowAi`, as `ui::terminal` already does for
its PTY owner). `tests/ui_ai_filter.rs::closing_the_window_cancels_its_requests_and_trips_their_owner_check`
closes the window while the fixture still holds the view.

**Related.** A test that checks a dialog's release (the Language models
test generation cancelled when Settings closes) must drop its own handle
to the dialog first, or it observes the test's reference, not the app's.
`ui::mutations::retire` (file-history sessions) followed `on_release`
only, so the rename box's suggestion took the window's AI owner
(`AppState::ai_owners`) instead of the session's: the review found its
check never tripped on close (`ui_plugins::the_rename_suggestion_request_stops_when_its_window_closes`).
Batch H made `retire` follow `on_window_closed` too
(`ui_windows::closing_a_window_retires_its_session_while_its_view_is_still_held`),
and the image jobs' outcome channel closes with the window
(`docs/lessons/2022-gpui-image-jobs.md`).

**Same shape, wider scope.** Per-window state kept in a process global
leaks across windows: the row focus ring's `:focus-visible` modality was one
global, so a key press in one window showed the ring in all of them. It is
keyed by window now (`ui_windows::a_key_press_shows_the_focus_ring_only_in_its_own_window`).

**Same shape, different trigger.** The filter bar's AI filter ended only
when a pane was activated by the mouse; keyboard pane and tab switches
(`FocusPane*`, `NextTab`) changed the model first, and the old pane kept a
filter with no bar. The bar now records its pane and every switch that
returns focus closes it there (`ui_ai_filter::a_keyboard_pane_switch_ends_the_ai_filter_of_the_pane_it_leaves`).

**Rule.** Tie a resource to the lifetime you mean. Entity release is "no
one references this any more"; a window's close is an event. Lifetimes the
platform enforces (owner checks, caller cancellation) follow the event.
