# GPUI: a drag between windows arrives as a file drop (#2022)

The WebView makes a drag between its windows undoable from both
(`62370dd2b`) by reading the drag's paths from shared storage
(`dragState.readCrossWindow()`) in the receiving window.

GPUI keeps an entry drag inside its window only while the pointer stays
there. When a drag with a file payload (`external_drag_payload`) leaves the
window, GPUI hands it to the OS (`promote_external_drag_to_platform`), and
another window of the same app receives a `FileDropEvent` with plain paths,
exactly as it would from another application. On X11 and Windows GPUI
cannot start an OS drag, and the pointer grab keeps every event in the
source window, so no other window sees the drag at all.

Rule: the receiving window recognises its own app's drag by its paths,
for the history only. `ui::mutations::drag_started` records the paths and
origin window (`AppState::app_drag`); a file drop whose paths are exactly
those (`claim_app_drag`) gets a shared history entry and the origin window
hears the outcome, but it copies like every OS drop
(`2022-gpui-external-drop-intent.md`). A path match grants no move: a drag
of ours that ended on the desktop leaves no trace GPUI reports (the button
stays held, so no plain pointer move clears the record), and a later drag of
the same files from another app would then have moved the originals. The
first version moved; the batch G review broke it, as the WebView's #1283
review broke its path-set capture borrowing. The record still ends at any
drop in the app and at a pointer move with no button held. A claimed drop
skips items already in the target folder, so a row dragged out of its
window and back into its own folder changes nothing (the recheck found a
"notes - Copy.txt" there).

A second trap: a window whose last input was a key ignores drops. GPUI
switches its input modality to the mouse on mouse events but not on
`FileDrop` events, and `on_drop` only hit-tests under mouse modality. On
Wayland a window receives no pointer events during a drag, so a drop right
after typing in the target window, before the pointer moved there, is
ignored. This is upstream GPUI; the headless tests move the pointer first.

Tests: `tests/ui_windows.rs::a_drag_between_windows_moves_and_either_window_undoes_it`
(in-app drag, undo from the source, redo from the destination; fails with
`shared: false`), `an_os_drop_of_our_own_drag_is_shared_with_its_window`
(the origin window undoes the copy), `a_path_match_never_turns_a_foreign_drop_into_a_move`,
`an_os_drop_on_a_folder_row_goes_into_that_folder` and
`a_drag_out_and_back_into_its_own_folder_changes_nothing`. All run on the
headless platform; the drag on a real compositor is unverified.
