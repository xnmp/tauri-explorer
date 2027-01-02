# #2680 — Opening a peek scrolled the list back to the top

- **Symptom:** Pressing a caret far down a list jumped to the selected entry, usually the first.
- **Root cause:** `PaneView::toggle_peek` revealed the cursor after every toggle, though a caret press does not move the cursor to the folder it opens.
- **Fix:** It reveals the cursor only when the toggled folder is where the cursor is, which covers the keyboard and a click on the row.
- **Regression test:** `peek::a_caret_pressed_off_the_cursor_does_not_scroll_the_list`
