# #2646 — Miller folder peek: clicking an already open folder didn't collapse its tree

- **Symptom:** Clicking an already expanded folder in the Miller folder peek tree only collapsed it if that folder was already the pane's active directory; clicking an open ancestor or open sibling left it expanded.
- **Root cause:** `PaneView::press_miller_row` in `src-tauri/crates/explorer-gpui/src/ui/pane/miller_tree.rs` only called `toggle_miller_row` when `path == self.state.path()`, and otherwise called `self.state.miller_open.open(path)`.
- **Fix:** Call `self.state.miller_open.toggle(path)` before `commit_navigation(path, Move::Browse, cx)` so clicking any already-open folder always collapses it (and `parents_below` only expands strict ancestors, keeping `path` collapsed).
- **Regression test:** `miller::tree::clicking_an_already_open_folder_collapses_it_from_any_child_or_sibling` in `src-tauri/crates/explorer-gpui/tests/ui/miller/tree.rs`.
