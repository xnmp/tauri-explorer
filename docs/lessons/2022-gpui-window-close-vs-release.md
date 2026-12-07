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
`ui::mutations::retire` (file-history sessions) still follows `on_release`
only.

**Rule.** Tie a resource to the lifetime you mean. Entity release is "no
one references this any more"; a window's close is an event. Lifetimes the
platform enforces (owner checks, caller cancellation) follow the event.
