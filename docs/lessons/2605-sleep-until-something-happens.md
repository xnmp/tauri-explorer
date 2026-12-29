# #2605: threads that looked for work many times a second

Terminals, plugin writers, the search watcher and the config watcher woke on
timers, up to 100 times a second each, with nothing to do.

**Fix.** Each waits for what it was looking for:

- *Two locks in one.* The terminal polled `try_wait` because ending the shell
  needed the same lock on the child. One thread owns the child and blocks in
  `wait`; another ends it by its process group (`Shell`).
- *A blocked read that must be cancelled.* The PTY reader polls the PTY and a
  pipe whose other end lives in the terminal's registry entry. Removing the entry
  closes it, so no path can forget to wake the reader.
- *Several queues, one waiter.* The plugin writer has a fourth channel, of one
  place, that says "look again".
- *A flag set by a callback.* A fault in the search watcher sends a command as
  well (`Observation::wake_with`).

Timers that stay are backstops, seconds apart: links further along the way to a
config file (30 s), and a repository replaced by way of a folder nobody watches
(2 s: longer, and the graph shows a folder that is gone).

**Lesson.** Count `voluntary_ctxt_switches` in `/proc/self/task/*/status` to test
that a thread sleeps. Name the thread after its owner, since other tests in the
process have such threads too.
