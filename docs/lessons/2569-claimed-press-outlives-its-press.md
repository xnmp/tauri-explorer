# A claimed press outlived the press it was for

A control in the pane marks a press as claimed (`press_claimed`) so that the
background, which sees the press after it, does not start a selection box. Only
the background cleared the mark. A control that also stops the press from
bubbling left it set, and the next press on empty background was skipped.

The pane now clears the mark in its capture phase, before any child sees a
press, so no control can leave one behind. A control that stops the press does
not need to claim it.

A List card's grip and "+N more" had the same fault for another reason (#2571).
They hang past their card over the next row, and that row was painted later, so
it got the press first: it selected itself and claimed the press. They are now
painted after every row. In GPUI the last element painted gets a press first,
whatever stops it further down.

Tests: `the_first_drag_after_a_groups_badge_selects`,
`a_cards_grip_and_button_leave_the_next_row_and_drag_alone`.
