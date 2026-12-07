# #2065: an app index write could hide a same-second, same-size edit from git

**Symptom.** After the app stages (or otherwise rewrites the index), `git status`, `git commit -a` and the git badges could report a file as clean although it was still edited. The file had been edited in the same second as the previous index write, and the edit kept its size. It was found as a 1-in-5 flake in the GPUI shell's SCM commit test (#2022, `docs/lessons/2022-gpui-libgit2-racy-index.md` on `feat/gpui-migration`).

**Cause.** Racy git is judged at two granularities.
- `git_index_lock` copies the index for libgit2 and keeps its mtime, so that libgit2 smudges racily clean entries (#1617).
- libgit2 is built with `GIT_USE_NSEC`. An entry a few milliseconds older than the index is not racy for it, so libgit2 writes the entry back with its stat data intact.
- git's CLI is built without `USE_NSEC` and compares whole seconds, so for the CLI that entry was racy.
- Once the app's rewritten index is a second newer, the CLI trusts the stale stat data, because size and mtime second match, and reports the file clean from then on.

**Fix.** The private copy gets the index's mtime floored to the whole second (`whole_second`). libgit2 then treats every entry from the index's second as racy, compares it with the work tree and smudges the edited ones, which matches the CLI. This only ever adds content checks.

**Test.** `git_index_lock::tests::writing_the_index_keeps_a_same_second_same_size_edit_visible_to_git` sets the mtimes explicitly. It fails without the fix.
- `core.trustctime=false`, because ctime cannot be set from a test.
- Assert with `git --no-optional-locks status`. A plain `git status` refreshes and rewrites the index itself, smudging the entry the CLI way, which hides the bug.
