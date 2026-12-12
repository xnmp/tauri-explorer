# Platform unit tests trashed fixtures into the user's trash (#2114)

`explorer-platform`'s `git::tests::trash_untracked_moves_file_to_system_trash_and_leaves_worktree_clean`
trashes a `tempfile` fixture through `git_trash_untracked`, which uses
`freedesktop_trash::Context::new()` and so the process's real `XDG_DATA_HOME`.
Freedesktop trash uses the home trash only when the file is on its filesystem;
otherwise the mount's topdir trash (`/tmp/.Trash-$UID` when `/tmp` is its own
filesystem), which the app's Recycle Bin lists. Nine `scratch.txt` entries had
accumulated that way. Same root cause as the GPUI suites' #2022 lesson.

Rule: a test that can trash needs a private data home AND fixtures on that
home's filesystem. `src/test_sandbox.rs` (Linux, `cfg(test)`) gives the lib's
unit-test process both: a `ctor` sets private `XDG_DATA_HOME`,
`XDG_CONFIG_HOME`, `XDG_CACHE_HOME` and `XDG_STATE_HOME` in a per-process
0700 dir inside the temp dir before `main` (one thread, so `set_var` races no
`getenv`), and aborts if that dir is not on the temp dir's filesystem.

Guard: `test_sandbox::assert_trashed_privately(fixture)` requires the
`.trashinfo` in the private home trash and fails if the inherited home trash or
the topdir trash of the fixture's volume or `/tmp` names the fixture (read-only
checks). Revert check: with the `set_var` calls removed and `TMPDIR=/dev/shm`,
the test fails ("no entry ... in the private home trash").

Other platform and app tests that trash already isolate themselves
(`Context::for_data_home`, or a child process with its own `XDG_DATA_HOME` in
the fixture root); only the git test used the process-wide home. A new test that
calls `Context::new()` or `move_multiple_to_trash` in the lib's test process is
covered by the sandbox; call the guard after it trashes.

The sandbox keeps an XDG variable that already names a directory inside the
temp directory. The installed-plugin model tests re-run themselves under
`xvfb-run` with a private `/tmp/te-lifecycle-native.*` profile and assert that
path ("Never use the user profile"); overwriting it in the child's
constructor failed both tests on CI.
