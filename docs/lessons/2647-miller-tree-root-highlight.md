# #2647 — Miller folder peek: current root header was not highlighted

- **Symptom:** The Miller folder peek column header (the tree's current root) looked identical to plain ancestor headers whenever browsing inside a child folder, and did not use the layout's active bar style in Terminal layout when at the root.
- **Root cause:** `PaneView::render_miller_column` in `src-tauri/crates/explorer-gpui/src/ui/pane/miller.rs` only highlighted the header when `Here::Root`, and used a faint wash without accent text or layout bar styling.
- **Fix:** Highlight the tree column header whenever `Body::Tree` is rendered (subtle accent wash + accent text when browsing a child; stronger wash or solid Terminal bar when `Here::Root`).
- **Regression test:** `miller::tree::the_current_root_header_is_highlighted` in `src-tauri/crates/explorer-gpui/tests/ui/miller/tree.rs`.
- **Follow-up:** A fill on the header must also turn the corners of Floating Islands' Miller island, as GPUI clips to rectangles (`layouts::floating_islands_hoists_a_lone_panes_miller_columns` caught it).
