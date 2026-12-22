# GPUI watcher refresh: port the cadence, not the debounce (#2022)

The first GPUI pane refreshed on every watcher burst after a fixed 150 ms
debounce. Each refresh replaced the in-flight listing task, which dropped
it. A folder that changes faster than it lists (`/tmp`, a build output
directory, a big folder on a slow mount) therefore never showed a new
listing, while the CPU kept rescanning it. The WebView solved this years
ago in `state/refresh-manager.ts` (#482, `7abe389c5`, `820757a29`).

The rules, now in `domain/refresh.rs` (`Cadence`, one per pane):

- **One rescan in flight, one pending.** Events during a rescan only mark
  that another one is needed. It starts after the current one settles. An
  in-flight rescan is never dropped for a newer event.
- **A minimum interval.** Watcher rescans start at least 2 s apart.
- **Back off from slow listings.** A listing more than 3x slower than the
  folder's healthy baseline stretches the interval (up to 8 s). The slow
  sample is not learned, so the next healthy listing restores the normal
  cadence.
- **Other loads cover pending events.** Navigation, F5 and a mutation's
  own refresh observe every change before they start, so they clear the
  pending state and supersede a running watcher rescan.

One deliberate difference: the WebView restarts the 150 ms debounce on
every event, so a folder that never stops changing never refreshes from
the watcher. Here the first event of a burst fixes the deadline, as the
WebView already does for mutation-origin requests.

The same pass fixed a related gap. When the open folder vanished (deleted
in a terminal or from the other pane), the watcher reload left an error
screen. A non-navigation load whose folder is missing now falls back to
the nearest existing ancestor (`model::pane::vanished_fallback`). History
replaces the dead entry, so Back does not return to it.

Tests: `tests/ui_workspace.rs::a_busy_folder_is_rescanned_at_most_every_two_seconds`
drives `ManualWatcher` with the fake clock. The `domain::refresh` unit tests
cover the in-flight, interval and backoff rules. Each fails with its rule
reverted.

Review follow-up (2026-12-06):

- With a microsecond clock, scheduler noise alone looked 3x slower than
  a microsecond baseline and stretched the interval to 8 s. A listing
  under 100 ms now never counts as slow.
- The first UI test could not tell whether the pending rescan ran after
  an in-flight one: removing that reschedule left every suite green.
  `AppState::listing_latency` (zero in the app) makes listings take fake
  time, so `a_change_during_a_slow_rescan_is_picked_up_after_it` can land
  an event during a rescan.
- Blocking filesystem probes run on GPUI's background pool, which has a
  fixed thread count. A probe stuck on a hung mount holds one thread. The
  history prune and the address-bar listing now keep one probe in flight
  (`domain::coalesce`), so repeated requests cannot park the pool. Folder
  listings themselves still take one thread per load, as before. A
  dedicated blocking pool, like tokio's `spawn_blocking` in the Tauri
  shell, is the general fix.

Process note: revert checks must restore from a backup copy, never with
`git checkout -- <file>`. Checkout throws away the uncommitted fix along
with the temporary revert.

## Watch before the first read (PV-a2 review round 2)

The pane used to read a folder and register its watch only once the
listing had landed. A file made between the read and the registration was
in neither, and nothing ever listed it. The WebView observes first and
scans second (`resolve_observed_directory_for_pane` in `dir_listing.rs`;
`pane-watch.ts` holds changes that arrive meanwhile). The pane now does
the same: `load` registers the watch (a no-op when that folder is already
watched) before it spawns the scan. A change heard while any load runs
waits for it, because a scheduled rescan does not start while the pane is
loading. Once the listing lands, `serve_held_changes` rescans. A quiet
folder is read once. The tests are in `tests/ui_workspace.rs`:
`a_change_while_a_folder_is_first_read_is_picked_up` and
`a_quiet_folder_is_read_once`.

Round 3 moved the registration off the UI thread. A watch registration
runs `stat`, then inotify or ReadDirectoryChangesW, and a hung NFS, sshfs,
autofs or SMB mount blocks it. Registering inside `load` therefore froze
the window, where before only the scan stalled. The WebView awaits
`observe_directory` instead.

- **The registration.** `DirWatcher::registration` returns the work for
  the blocking pool. The load task awaits it, starts listening, then
  starts the read.
- **A newer load.** A later load replaces that task, so a registration
  that lands late is dropped together with its guard.
- **A refused registration.** The folder is still listed, and the next
  load tries the registration again.
- **The Recycle Bin.** It holds no watch (`load_bin`).

Tests: `a_hung_watch_registration_leaves_the_window_working`,
`a_file_made_while_the_watch_registers_is_listed`,
`a_refused_watch_is_tried_again_on_the_next_load` (`tests/ui_workspace.rs`)
and `the_bin_lets_go_of_the_folders_watch` (`tests/ui_trash.rs`).
