# Architecture pressure ledger

Where the design of the native app and its shared crates (`explorer-gpui`,
`explorer-platform`, `explorer-core`) is under strain, and which new
abstractions are being asked for but have not earned their place. A weekly
scheduled session keeps it current. The WebView shell is out of scope.

An entry is a watch, not a task: most stay here and never become an issue. One is
filed only for an obvious quick win or something that is hurting now, and a human
picks which `tech-debt` issues to work. Entries for the WebView shell and the log of
passes before 2026-12-28 are in this file's git history.

Covered through: 082dadc7aef82315877263d86c5723446075fd58

## Strained abstractions

Things that exist and are carrying more than they were built for.

| Abstraction | Evidence | Trend | Smallest relief | Trigger | Review by |
| --- | --- | --- | --- | --- | --- |
| `AppState`, one global for every service | 129 fields; every change wakes 9 observers, so each works out whether it was concerned (#2550) | new | Move out groups that change together, settings first | crossed: #2558 | 2027-03-31 |
| `PaneView` | 80 fields, 7,215 lines; changed by 24 commits in December, 4 of them fixes; `model/pane.rs` changes with it (12 times) | new | Give the editor, the columns and loading their own structs, as `peek` and `marquee` have | crossed: #2556 | 2027-03-31 |
| `WorkspaceView` | 62 fields, 6,151 lines; the most changes (27) and fixes (5) in December; `render_title_bar` is 848 lines, `render_nav_bar` 767 | new | Move out the address bar, the reveal and updates | crossed: #2557 | 2027-03-31 |
| Vendored GPUI | 7 crates, 177 marked patches; 7 pull requests changed them in the two weeks to 2026-12-28 | rising | Keep the patches as files that can be re-applied | crossed: #2544, then #2545 and #2546 | 2027-03-31 |
| Durable copy and move recovery | No release has enabled it; ADR 0020 sets the decision for 2027-01-01 | flat | Delete it | crossed: #2553 | 2027-01-31 |
| `AppError::Other(String)` | About 600 uses. Three places read the message to decide what happened: `ui/file_actions.rs` ("cancelled"), `ai/cli.rs` ("exceeded its limit"), `recovery/move_execution.rs` ("budget"). The first is a bug (#2547) | new | A variant for each case a caller needs to tell apart, and no more | crossed for `Cancelled`: #2547. For others: a fourth place that reads a message | 2027-03-31 |
| Layout tokens (`domain/layout.rs`) | `LayoutTokens::resolve` is 701 lines. Terminal (#2366) changed 23 files and Bevel (#2390) 70, most of them views that draw their own edges | new | One owner for edge and surface drawing, which views call | The next layout has to change more than 10 files under `ui/` | 2027-03-31 |
| `refresh_windows()` as a change signal | 45 calls, 16 in `ui/jobs.rs`. It redraws every view in every window for one job's progress | new | Observe the state that changed. Follows from splitting `AppState` | A slow frame traced to it, or #2558 lands | 2027-03-31 |
| `ui/button.rs` `Family` | Four variants; `paint` ignores it, `metrics` uses it for one offset, and callers pass only `Modal` and `GoUp` | new | Delete `Family`; pass the ring offset | Next change to `button.rs` | 2027-03-31 |

## Abstractions not yet earned

Code that repeats a shape nobody has named. One earns its place when **all
three** hold: at least three sites need it for the same reason, it deletes more
than it adds, and its absence has cost something (a bug, or one change repeated
at every site). The last column says what is still missing.

| Candidate | Asked for by | What it would replace | Still missing |
| --- | --- | --- | --- |
| **Delayed update held by its owner**: after a delay, update this view, and dropping the task cancels it | 15 sites, all read, that keep the task in a field: `pane.rs` (3), `pane/peek.rs` (2), `pane/photos.rs` and `pane/file_view.rs` (the same code), `pane/spring.rs`, `preview.rs`, `content_search.rs`, `git_graph/filter.rs`, `workspace.rs`, `keybindings.rs`, `layout.rs`, `sidebar/rail.rs` | 6 to 10 lines of spawn, wait, upgrade and update at each | A cost. Trigger: a timer that fires after its reason has gone, or two more sites. `preview.rs`'s info hold is the closest: it is detached, so it needs a counter to know it is stale |
| **Latest request wins**, shared: move `Tickets` out of `model/git.rs` | `Tickets` has 2 users. The same counter is written by hand in `model/preview.rs`, `ui/preview.rs` (`plugin_info_gen`), `ui/workspace.rs` (`suggest_gen`), `ui/ai/suggest.rs` | A counter, a pending slot and a comparison at each | A cost. Trigger: a stale result shown by one of these, or the next hand-written one |
| **Icon button** in `ui/button.rs`, which draws only text buttons | `jobs_panel.rs` (20px), `workspaces_dialog.rs` (28px), `scm.rs` (18px), read and alike: fixed square, tooltip, fill and colour on hover. About seven more look the same but were not read | About 25 lines at each | A cost. Trigger: one change to look, focus or accessibility that has to be made in three of them |

## Looked at and left alone

So that a later pass does not raise them again without new evidence.

- **One ticket type for every load.** `model/pane.rs`, `model/folders.rs` and
  `WorkingDiff` also count requests, but each does more: a load that carries its
  path, a floor per folder, a rerun once the current one lands.
- **`Settings`** (73 fields). It is a plain serialised struct with a default for
  each field, and a new setting is one field, one default and one row. Size is
  not strain here.
