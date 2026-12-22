# GPUI shell: trash, delete and drives come from the platform (#2022, #2028)

The first GPUI shell reimplemented the filesystem services the WebView app
had already hardened, and the audit (`docs/gpui-scar-tissue-ledger.md`)
traced its worst defects to them:

- Permanent delete was `symlink_metadata` then `remove_dir_all` by
  pathname, so a folder with a mount inside it lost the mounted contents
  (L:739).
- Move to Trash went through the `trash` crate, whose fallbacks ADR 0019
  rules out: a world-readable `$topdir/.Trash-$uid` and a cross-device
  copy into the home trash (L:1508, L:1550).
- The Recycle Bin was the raw `Trash/files` folder. File commands inside it
  re-trashed or renamed payloads and orphaned their `.trashinfo` (L:863).
- Drives came from `/run/media/$USER` read at render time (L:546, A:052).
- Copy failed on FUSE mounts that refuse chmod (L:1507).

The fix is to use the platform, not to port the fixes:

- **Trash, delete, restore and purge** call the platform orchestration
  (`files::trash::{delete, restore}`, `files::trash_inventory::{list_trash,
  delete}`), which #2028 made generic over `files::admission::Admit`. The
  shell passes `Unadmitted`. It prepares each selection once on the platform
  executor and, on Linux, validates its claim set. So the shell gets the same
  identity capture, ADR 0019 placement, trash-unavailable classification
  and restore refusals as the app. Without the app's admission coordinator,
  the shell serialises its own mutations instead. Delete, restore, purge
  and transfers take `AppState::transfers` in turn.
- **The Recycle Bin is a pane view at `trash://`.** Like the git graph, it
  replaces the file list. Every file command is intercepted while it is
  shown, and `fs_ops` refuses non-absolute destinations, so a stray
  `trash://` can never become a relative `trash:` folder. The trash has no
  watcher. Anything that changes it bumps `AppState::trash_revision`, and a
  pane showing the bin lists it again.
- **Drives** come from `files::drives::list`. On Linux the volume monitor
  (`linux_volumes::init_monitor`) wakes the list and the fallback poll is
  30 s; elsewhere it polls every 1.5 s, as the WebView sidebar does.
- **The platform's async work needs a Tokio runtime.** `model::platform`
  owns one and installs it as the platform executor. Its futures can be
  awaited from GPUI. Blocking listings and probes go to that runtime's
  growing blocking pool, not to GPUI's fixed-size background pool, which a
  hung mount could exhaust.

## Test gotchas

- Platform work completes on Tokio threads, off GPUI's deterministic
  scheduler. Tests that drive it call `cx.executor().allow_parking()` and
  wait with a bounded real-time poll (`wait_for` in `tests/ui_trash.rs`).
  `run_until_parked` alone returns before the work lands.
- Tests that only need blocking work to run set `AppState::blocking =
  BlockingPool::Executor`. That keeps listings on the test scheduler, so
  fake-time tests stay deterministic.
- The platform reads the trash location from `XDG_DATA_HOME` on each call.
  `tests/ui_trash.rs` sets a private one once, before any test touches the
  platform, and keeps its fixtures on the same filesystem so that their
  trash is the home trash. Never let a shell test reach the user's trash.

## Found on the release binary

- **A plain gpui-component `Dialog` renders no buttons from
  `button_props`.** The props only install the Confirm/Cancel callbacks,
  so the delete confirmation had no Cancel or Delete button: only Enter and
  Escape worked. Destructive confirmations now build their own footer
  (`dialogs::confirm_danger`). Its buttons are not tab stops, so Enter
  still confirms, as in `DeleteDialog.svelte`.
- **Toasts default to the top-right**, where they covered the Recycle Bin's
  Restore button for their whole lifetime. Clicks landed on the toast. The
  WebView stacks toasts bottom-right (`ToastOverlay.svelte`), and the theme
  now does the same. Only the parallel headless run caught this; a serial
  run happened to miss the overlap.
- **Rows in a `uniform_list` size to their content** unless a wrapper
  spans the list. The bin's cells did not sit under their headers, as
  Details rows once did not. `tests/ui_trash.rs` now checks the bounds.
- **gpui-component closes a confirmed dialog with an exit animation** and
  gives focus back when it ends. Under fake time, advance the clock after
  pressing Enter, or no later key or action reaches the workspace.
