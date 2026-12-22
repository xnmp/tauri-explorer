# GPUI tests trashed fixtures into the user's Recycle Bin (#2022)

The user's Recycle Bin listed 144 `<tempdir>/beta/zeta.md` files from the
GPUI shell's headless tests, one for each run of
`tests/ui_windows.rs::an_os_drop_of_our_own_drag_is_shared_with_its_window`.
Undoing a copy trashes the copy (WebView parity), and that test copies
`zeta.md` into `beta/` and undoes it.

Why it reached a real trash: the fixture came from `tempfile::tempdir()`,
in `/tmp`, and the binary inherited the user's `XDG_DATA_HOME`. Freedesktop
trash puts a file in the home trash (`$XDG_DATA_HOME/Trash`) only when the
file is on the home trash's filesystem; otherwise it uses the topdir trash
of the file's own mount (`$topdir/.Trash-$UID`, ADR 0019 never copies across
devices). On that machine `/tmp` is its own filesystem, so the copies went
to `/tmp/.Trash-1000`, which the Recycle Bin lists. On a machine where
`/tmp` shares the home filesystem they would have gone to
`~/.local/share/Trash` instead. A private `XDG_DATA_HOME` alone is not
enough either: `tests/ui_trash.rs` had one, but a fixture on another
filesystem than that private home still goes to the mount's topdir trash.
(The 9 `scratch.txt` entries in the same bin come from
`explorer-platform`'s `git_trash_untracked` tests, which this sandbox does
not cover; the 2 `junk.txt` from a test no longer in the tree.)

Rule: a test that can trash needs both a private data home and fixtures on
that home's filesystem. `tests/common/sandbox.rs` gives every binary that
includes `tests/common` both, in one place: a `ctor` sets private
`XDG_DATA_HOME`, `XDG_CONFIG_HOME`, `XDG_CACHE_HOME` and `XDG_STATE_HOME`
in a per-process folder inside the system temp directory before `main`
(one thread, so `set_var` races no `getenv`), and aborts unless that folder
shares the temp directory's filesystem, where `tempfile` makes every
fixture. The sandbox lives in the temp directory, not under
`CARGO_TARGET_TMPDIR`: the target directory sits inside this git
repository, so fixtures there are inside a repository (an SCM test's "Not a
git repository" state disappears), and their long paths overflowed the Back
history menu's layout check.

Guard: `common::sandbox::assert_trashed_privately(fixture_root)` fails
unless the trash entry for a file under the fixture is in the private home
trash, and fails if the inherited home trash or the topdir trash of the
fixture's volume or of `/tmp` names the fixture's random directory. It only
reads those trashes. `ui_trash::a_trashed_fixture_lands_in_the_private_home_trash_only`,
the `ui_windows` copy-undo test and `ui_scm_actions`' Move to Trash call
it; with the data home moved off the fixtures' filesystem, the first two
fail (checked with fixtures in a `/dev/shm` temp dir).
New suites that trash: `mod common;`, make fixtures with plain `tempfile`
(never `tempdir_in` another filesystem), and call the guard after the trash.
