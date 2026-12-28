# A List card's grip gave its press to the row under it

The grip and "+N more" hang past their card over the next row in the column.
That row was painted later, so it got the press first: it selected itself, and
its claim (`press_claimed`) outlived the press, as in #2569.

In GPUI the last element painted gets a press first, whatever a control under
it stops. The controls are now painted after every row. The pane also clears
the claim in its capture phase, before any child sees a press, so no control
can leave one behind.

Test: `a_cards_grip_and_button_leave_the_next_row_and_drag_alone`.
