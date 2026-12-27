# Threads for file trees: one pool each, and count the descriptors (#2433)

Copying and deleting folders on several threads made them 3 to 7 times faster.
The first version passed every test and still had these faults, all found by a
reviewer who ran operations side by side and at awkward shapes.

- **A shared rayon pool serializes operations.** `ThreadPool::install` queues
  behind whatever the pool is doing, so a five-file delete waited for a whole
  large copy, and Cancel did nothing until it started. Each operation now has
  its own pool (`parallel_io::FanOut`); starting eight threads costs far less
  than a tree copy.
- **Work stealing multiplies depth.** A directory being copied holds two
  descriptors, and every thread can be at the bottom of a different branch. 16
  branches 200 deep needed over 1,600, past the usual limit of 1,024. Past
  `MAX_OPEN`, one thread at a time goes on, as the copy did before.
- **"Reported later" is not reported.** The delete threads dropped their error
  because the walk after them would meet the same entry. It does not when the
  error was "this directory was swapped": the walk sees the new one afresh.

Two more from the same change:

- **Cache by what the value reads.** The status bar's cached selection count was
  keyed by the rows' revision, which the "folder failed to load" path did not
  bump. Going through `rebuild_positions` everywhere removed the special case.
- **An unchanged view can still have moved.** A refresh that adds a dot-file
  leaves the visible order "unchanged", but arena indices behind it shift, so
  anything holding indices (`shown`, `meta_order`) must be rebuilt.

Measuring: two checkouts sharing a `CARGO_TARGET_DIR` mixed their crates, and
the "before" app had the "after" code in it.
