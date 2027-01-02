# #2672 — No hand cursor over draggable panes on Windows

- **Symptom:** On Windows the pointer stayed an arrow where Linux shows a hand.
- **Root cause:** Windows has no open or closed hand among its system cursors, and the vendored platform mapped both to the arrow.
- **Fix:** Both are drawn, as the zoom cursors already were (`zoom_cursor.rs`).
- **Regression test:** `zoom_cursor::the_grab_cursors_are_a_hand_at_every_cursor_size`. Making the picture a cursor only runs on Windows.
