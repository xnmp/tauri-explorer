# #2677 — Ctrl+F did nothing with the address bar hidden

- **Symptom:** With the address bar hidden (in Settings or for one pane), Ctrl+F appeared to do nothing, and pressing it again was swallowed.
- **Root cause:** the filter opened and took focus, but it was only drawn inside `render_nav_bar` (`src-tauri/crates/explorer-gpui/src/ui/workspace.rs`), which is skipped when the pane shows no address bar.
- **Fix:** the filter box is its own view (`ui/workspace/filter_box.rs`). The address bar draws it when shown; otherwise it floats at the top right of the active pane, below the window buttons' notch in Frame.
- **Regression test:** `layouts::the_filter_floats_over_a_pane_without_an_address_bar` in `src-tauri/crates/explorer-gpui/tests/ui/layouts.rs`.
- **Lesson:** state that can take focus must not depend on an optional bar to be drawn.
