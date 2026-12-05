# explorer-gpui

The native GPUI shell for tauri-explorer (#2022, [ADR 0032](../../../docs/adr/0032-gpui-native-shell.md)).
It lives only on the `feat/gpui-migration` branch for user testing. It is
not merged to `dev` and not released. The Tauri shell remains the product.

## Run it

```sh
cd src-tauri/crates/explorer-gpui
cargo run --release -- [FOLDER]        # opens FOLDER, or $HOME
```

Toolchain: Rust 1.100.0, pinned by `rust-toolchain.toml`. `gpui-pre` macros
need it, so rustup installs it on first build. Linux needs Vulkan; a GPU-less
machine works on lavapipe (`VK_DRIVER_FILES=/usr/share/vulkan/icd.d/lvp_icd.json`).

Settings, bookmarks and recent folders persist to
`$XDG_CONFIG_HOME/tauri-explorer/gpui-state.json`. This file is separate from
the Tauri app's storage, so the two shells do not share state.

## What works

This shell is a file manager core, not the whole app. The authoritative
spec-by-spec status is [docs/gpui-parity-ledger.md](../../../docs/gpui-parity-ledger.md).
In short:

- **Views:** Details, List and Tiles.
- **Selection:** click, Ctrl-click and Shift-click, keyboard navigation (with yazi keys), type-ahead.
- **File operations:** inline rename and new file/folder, trash and permanent delete with confirmation, copy/cut/paste with conflict prompts, drag and drop.
- **Tabs and panes:** split panes with directional focus, copy/move to the other pane.
- **Chrome:** sidebar (bookmarks, drives, recent), breadcrumbs with path editing and autocomplete, filter bar, status bar.
- **Search:** Quick Open (Ctrl+P), command palette (Ctrl+Shift+P).
- **Preview pane:** Space toggles it (Space still types in inputs and type-ahead). It docks right, bottom, top or auto (Alt+Shift+P cycles), resizes by dragging its edge, and persists its position and size. Formats: images (contained fit, pixel size), text and code (monospace, the first 200 lines of files up to 512 KB, binary detection), Markdown and HTML (gpui-component `TextView`), CSV tables, folders and ZIPs (with single-folder descent), and an info section (Size, Pixels, Modified) that can be hidden. Click an image or double-click text for fullscreen, where the arrows step through sibling files and Escape exits.
- **Other:** zoom, light/dark theme, directory watching.

Not ported yet:

- **Developer tools:** git and SCM, terminal.
- **Content views:** thumbnails, Folder Peek, Miller columns. The preview pane has no PDF, video or audio viewer, no syntax highlighting, no math rendering and no image zoom or pan.
- **Selection and history:** marquee selection, undo/redo.
- **Extensions and integrations:** plugins, AI features, settings UI and keybinding editor, themes beyond light/dark, OS file-clipboard interop.
- **Windowing:** multiple windows sharing a session.

Shortcuts are generated from the same command ids and defaults as the WebView
registry (`src/lib/state/commands/*.ts`). Every command present in both
shells has the same default.

## Layout

| Layer | Rule |
|---|---|
| `src/domain/` | Pure rules ported from `src/lib/domain` (formatting, naming, fuzzy ranking, navigation resolution, selection, command registry, theme tokens, the wire-path boundary). No GPUI. |
| `src/model/` | Stateful, GPUI-free models: `PaneState` (over `explorer-core`'s `PaneModel`), `Workspace` tab/split topology, fs operations, the persisted store, the Quick Open walker, directory watchers. Unit tested. |
| `src/ui/` | GPUI views that render the model and turn input into model calls. Window-level routing lives in `workspace.rs`, and each file list is a `pane.rs` entity. |

Seams that tests depend on (in `ui/app_state.rs`):

- `AppState::watcher` holds a `DirWatcher`. It is `NotifyWatcher` in the app and `ManualWatcher` in tests, because GPUI's deterministic test scheduler panics on wakeups from inotify's thread.
- `AppState::launcher` opens files with the default app. Tests record the calls instead, so a test can never run `xdg-open`.

Paths are wire strings end to end (ADR 0031). Filesystem calls go through
`domain::wire::native`, text goes through `wire::display`, and native paths
come back only through `wire::to_wire`. The repo's `clippy.toml` bans lossy
conversions, so this stays enforced.

## Test it

```sh
cargo test                                   # 132 unit + 46 headless UI tests
cargo clippy --all-targets -- -D warnings
```

The UI tests in `tests/ui_workspace.rs` and `tests/ui_preview.rs` open the real workspace over temp
directories and drive it with simulated keys and clicks. They assert results
on disk and in the listing. No display is needed.

Paste and drop safety (`model/fs_ops.rs`, `model/transfer.rs`): each item
is checked again when it runs, because the plan can be stale by then (the
conflict dialog was open, or the clipboard is old). The checks:

- A missing source, a target that is the source, or a target folder that
  contains the source is refused.
- A target that appeared after planning is never overwritten.
- Replace copies or moves the new entry into a hidden sibling first, then
  swaps it in. A failure leaves the old entry in place.

Transfers run one at a time, across all windows. Each one plans only
when its turn comes, and its items run off the UI thread. Moves and the
Replace swap rename with `RENAME_NOREPLACE` on Linux. Elsewhere they
check first, which leaves a window of a few instructions against other
processes. Pipes, sockets and devices are refused rather than opened.
Dismissing the conflict dialog in any way counts as Cancel. A Cut
clipboard keeps only the items that did not move. A cross-device move that
cannot remove its source reports this as a warning.

Known limitations:

- `domain/paths.rs` handles only Unix path spelling (`/` separators and a
  `/` root), so the address bar and Up are not Windows-ready.
- If the app quits during a Replace, hidden `.explorer-incoming-*` or
  `.explorer-replaced-*` entries can be left in the destination. Nothing
  recovers them yet.
- A transfer's result toast goes to the pane that started it. If that pane
  closes first, errors are not shown. The clipboard is still trimmed.
- A cross-device move of a folder that contains a mount point copies and
  then removes the mounted contents.

GPUI facts that cost time:

- Key bindings dispatch before `on_key_down` listeners. Input's Enter and Escape propagate after it handles them, so the inline editor wrapper must own them, or the list's OpenSelected and ClearSelection also fire.
- On Wayland, deactivating the window blurs the focused input. Blur handlers check `window.is_window_active()`.
- Test modules must not `use gpui_kit::*`, because it shadows `#[test]` and the build fails with a recursion-limit error.
- `.test_support()` makes an element addressable by `window.find(id)`. It needs an `.id()` and must come before `.track_focus()`.
