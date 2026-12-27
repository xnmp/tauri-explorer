# libgit2 2.0 writes the index when it only looks (#2448)

git2 0.22 (libgit2 2.0) saves fresh file times in `.git/index` during a status
or a diff against the working tree, unless `update_index(false)` says not to.
Nothing fails to compile and every status test passes, but:

- the watcher takes the write for a change to the repository, so a refresh
  causes the next one;
- it holds `index.lock` for a moment, which the user's own `git` may want.

`collect_status_inner`, the empty-diff check beside it and `git_diff` now opt
out, and `looking_at_the_changes_leaves_the_index_alone` compares the index
before and after. A new status or `diff_index_to_workdir` call must opt out too.
`Repository::status_file` cannot; it is only used while acting on a file.
