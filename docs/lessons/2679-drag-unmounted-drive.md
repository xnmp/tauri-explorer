# #2679 — An unmounted drive could not be dragged into a pane

- **Symptom:** On Linux, dragging a removable drive from the sidebar into a pane did nothing. Clicking it worked.
- **Root cause:** a drive that is not mounted has no folder, so its row was left out of dragging (`RowDrag::None`). Clicking mounts it first; a drag had no such step.
- **Fix:** the row drags as its device (`RowDrag::Unmounted`). The drop mounts it as a click does, then splits where it was dropped. `drives::mount` takes what to do with the folder, so both use one path.
- **Regression tests:** `sidebar_drag::every_sidebar_place_opens_in_a_pane_and_never_pins` and `sidebar_drag::a_drive_dropped_on_a_tab_since_left_opens_no_pane`.
