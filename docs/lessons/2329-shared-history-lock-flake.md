# #2329: a history write failed with "database is locked"

The two-process history test failed on a slow Windows runner. SQLite does not
queue its waiters: each one polls with a growing sleep, so a process that writes
in a row can take the lock again before the other wakes. With slow commits the
other ran past the store's 2 s limit, and its write was lost. The app would lose
a recent file the same way.

The limit is now 5 s, as the recovery journal's. Every caller runs off the UI
thread. Test: `a_write_waits_for_a_lock_held_for_seconds`.

Found beside it: `a_filesystems_worker_ends_once_it_watches_nothing` counted
threads by name right after `watch` returned. A Linux thread names itself once
it is running, so the count was sometimes 0. The test now waits for the name.
