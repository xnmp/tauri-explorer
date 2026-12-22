# #2022 — libgit2's index writes can hide a same-second edit from git's CLI

**Symptom.** `tests/ui_git.rs::enter_commits_the_staged_changes_with_the_message`
failed about 1 run in 5: after staging `tracked.txt` and committing, the
`sub` folder's badge was gone although `sub/inner.txt` was still edited.
The failing runs were also slower (1.6 s instead of 0.2 s).

**Investigation.** Logging every badge load (ticket, `git status` result,
whether it was applied) showed the loads landed in order and none was
dropped or overwritten: hypotheses "a stale generation overwrites a fresh
one" and "the test reads before the refresh settles" were wrong. The last
load's own `git status` already lacked `sub/inner.txt`, and so did a plain
`git status --porcelain` run by hand afterwards. `git ls-files --debug`
showed the index entry still carried the original write's mtime
(`…880:671775212`, size 3), while the file's mtime was `…880:676891184`,
also size 3. The index itself had been rewritten two seconds later. No
`index.lock` failure was involved.

**Cause.** Racy git, judged at two granularities.

- The fixture commits `sub/inner.txt` ("v1\n") and rewrites it ("v2\n", the
  same size) within the same second as the commit's index write.
- git's CLI is built without `USE_NSEC` by default, so it compares whole
  seconds. It sees the entry's mtime second equal the index's mtime second,
  treats the entry as racy, and compares contents: modified.
- Staging runs through `explorer_platform::git_index_lock`, which copies the
  index keeping its exact mtime (#1617) so libgit2 can smudge racily clean
  entries. libgit2 is built with `GIT_USE_NSEC`, though, and the entry is a
  few milliseconds older than the index it read, so libgit2 does not count it
  as racy and does not smudge it (`file_size = 0`).
- The rewritten index is a second newer than the entry. git's CLI now
  trusts the stat data (same second, same size, same inode) and reports the
  edited file clean. So does every later `git status`, `git commit -a`, and
  the badges.

The flake rate matched the odds that the test's ~0.2 s window crossed a
second boundary. Slow runs (system load) crossed it more often.

**Repro.** `model::git::tests::staging_keeps_a_same_second_same_size_edit_modified_for_git`
sets the mtimes explicitly (with `core.trustctime=false`, because ctime cannot
be set), so it fails on every run. It is `#[ignore]`d until the shared fix
lands; run it with `cargo test --lib staging_keeps -- --ignored`.

**Fix (shared crate, not done here).** In
`explorer-platform/src/git_index_lock.rs`, give the private copy a
whole-second mtime (floor `meta.modified()` to the second). libgit2 then
treats every entry from the index's second as racy, checks it against the
work tree, and smudges the edited ones, exactly as git's CLI would. With
that one change the repro passes and the UI test passed 30 of 30 runs;
without it the UI test failed 5 of 30. The WebView app stages through the
same code, so it has the same bug.

**Shell side.** The UI suite's fixture now edits files to a different size,
so it tests the shell rather than the race.

**Gotcha for tests.** A plain `git status` refreshes and rewrites the index
(smudging racy entries the CLI way), which hides this bug. Assert with
`git --no-optional-locks status`, as the badge loader does.
