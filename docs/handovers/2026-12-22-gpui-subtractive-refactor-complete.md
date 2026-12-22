# GPUI subtractive refactor: waves 1 to 6C complete

Branch `feat/gpui-migration`. Never merge it to `dev`, release it or open a PR
without the user asking. Pushing needs their approval each time.

## State
- Production code 149,793 → 134,439 lines (−10.25%). The plan's ~27% assumed cuts
  that would have removed behaviour or safety bounds; each skip is in its commit.
- Skipped on the user's word: 6C.3 (the sliding split-pane animation stays) and all of 6D.
- Start-up, launch to first frame, software Vulkan on a quiet machine: 304 → 154 ms.
  What is left is driver loading (Vulkan, then Mesa's OpenGL, which tries Vulkan
  again when there is no GPU) and the first frame's drawing. Loading OpenGL earlier
  and listing its adapters on its own thread were measured and gained nothing.
- All 80 suites: 3,405 passed, 2 failed, both older than the refactor:
  `ui_terminal::exit_offers_restart_which_starts_a_new_shell` and
  `webview_settings_drift::settings_rows_search_by_the_webviews_terms`.
- `explorer-platform`: 2,773 lib tests passed; two `model_tests` need `xvfb-run`.

## Not verified
- Windows (needs `clang`, `lld` and `llvm-rc`) and macOS builds.
- On a live desktop: a real GPU, IME, audio, OS drags, tab tear-off.
- KDE: KWin grants client decorations, so its launch probably configures the
  surface twice (`vendor/gpui-pre-linux/.../wayland/window.rs`, `transparent:`).

## Known issues, not fixed
- Sorting a folder of more than 4,096 videos by Length may repaint without end
  (`refresh_meta_order` against a 4,096-entry cache; reasoned, not reproduced).
- A key pressed during a drag hides the sidebar bookmark's drop ring until the
  pointer moves; a release in that state never landed, before or after.
- Markdown: maths in table cells shows a placeholder, table-cell links do nothing,
  many unclosed `\(` parse in quadratic time.
- `PdfViewer` probably leaves its last page's picture in the GPU atlas.
- After an inotify overflow a restored watcher is not re-registered, and partly
  watchable repositories are walked again every 500 ms.
- The theme parser lowercases `var()` names. Toasts are lost if the SCM panel
  closes during an operation.

## Finding more to delete
Make `src/main.rs` the only crate root for one `cargo check` (`mod domain; mod
model; mod ui;`, `explorer_gpui::` → `crate::`): rustc then lists everything the
app never reaches. About 200 entries remain, nearly all probes the tests read.
