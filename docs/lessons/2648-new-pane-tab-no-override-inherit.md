# #2648 — New pane/tab inherited per-pane Miller columns and address bar overrides

- **Symptom:** Opening a new tab or splitting a pane while Miller columns were toggled on in the active pane gave the new tab/pane Miller columns too, instead of following Settings.
- **Root cause:** `Workspace::new_tab_seeded` (`src-tauri/crates/explorer-gpui/src/ui/workspace.rs`) and `PaneState::split_at` (`src-tauri/crates/explorer-gpui/src/model/pane.rs`) copied `miller` and `address_bar` overrides from the source pane.
- **Fix:** Stop copying `miller` and `address_bar` in `new_tab_seeded` and `PaneState::split_at` (while preserving them in `PaneState::moved` when moving an existing pane to another window) so new tabs and splits follow Settings.
- **Regression test:** `windows::new_tab_and_split_do_not_inherit_per_pane_miller_columns` and updated `windows::the_address_bar_toggles_in_one_pane_only` in `src-tauri/crates/explorer-gpui/tests/ui/windows.rs`.
