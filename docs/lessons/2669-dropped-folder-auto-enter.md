# #2669 — A folder dragged into a new pane ignored Auto-Enter Single Subfolder

- **Symptom:** with the setting on, opening a folder goes past its lone subfolder, but dragging it to a pane's edge opened the folder itself.
- **Root cause:** the new pane is made at the folder's path, and only `PaneView::navigate` reads the chain of lone subfolders.
- **Fix:** a folder dropped to open is then navigated to, as one opened in a pane is. Back returns to the folder that was dropped.
- **Regression test:** `tests/ui/pane_drop.rs::a_dropped_folder_opens_past_its_lone_subfolder`.
