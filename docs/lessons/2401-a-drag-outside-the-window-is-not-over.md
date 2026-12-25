# A drag outside the window is not over

`cx.active_drag_value::<T>()` is `None` once a drag has ended, but on Wayland
also while the pointer is outside the window: GPUI hands an in-app drag to the
compositor there and takes it back when the pointer returns. State that must
last for a whole drag cannot use the active drag to learn that it ended.

Tie such state to the drag's own value instead: `TabStrip::lifted` holds a
`Weak` to the dragged tab's `floating` cell, which lives as long as the drag,
handed over or not.

The test platform refuses the hand-over by default, so tests stay green
without it: call `cx.set_start_external_drag_result(handle, true)`, drag past
the window's edge, then send `FileDropEvent::Entered` and `Exited`.
