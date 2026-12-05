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

Process note: revert checks must restore from a backup copy, never with
`git checkout -- <file>`. Checkout throws away the uncommitted fix along
with the temporary revert.
