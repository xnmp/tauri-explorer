# Slow platform plugin suites: fsync latency behind one process lock (#2047)

`cargo test -p explorer-platform` took 80–120+ minutes locally. Almost all of
it was `installed_plugins::lifecycle::mutation_matrix_tests` (19 tests), its
`model_tests` (`ai_operations_model_tests.rs`, 71) and
`installed_plugins::service_bridge_tests` (78).

## What made it slow

Two things multiplied each other:

1. **Every step paid a real journal commit.** Each fixture opens a production
   `Store` (SQLite WAL, `synchronous = FULL`) and drives production code that
   fsyncs files and directories at every durability barrier. On ext4 each
   barrier waits in `jbd2_log_wait_commit`. One model test took 1.7 s on ext4
   and 0.12 s on tmpfs; a combinatorial test builds thousands of machines.
   A second test run on the same disk shares the journal and slows both.
2. **The suites run one test at a time.** Their fixtures hold
   `ai_operations::exclusive_host_profile()` (#1405), because production
   keeps process-wide AI gates (`ACTIONS`, broker and runtime statics in
   `backend.rs`) that assume one profile per process. So the wall time of
   the whole binary is at least the sum of these ~168 tests. While they wait
   for the lock they also occupy libtest threads.

The process-wide state is production's contract (one profile per process),
so the serialization stays. The fix removes the fsync cost from the tests
that cannot observe it.

## Why most of these tests cannot observe fsync

A test process that crashes or restarts in-process never loses written data:
the kernel page cache survives a process death. Power loss is the only event
that discards unsynced writes, and no in-process test causes one. The suites
model it through `service_state::test_fs::TestFs`: production calls the
oracle at each barrier (`file_synced`, `sync`, `before_mutation`), and
`TestFs::power_loss()` rewinds whatever the oracle did not see synced. What
survives is decided by the oracle, not by the disk. No in-process test can
observe whether bytes reached the platter. A test can observe whether the
sync call was *made*: `damaged_diagnostics_keep_the_previous_charge_until_their_barrier_succeeds`
makes a stream read-only so the real `sync_file` (which opens read-write)
fails with EACCES when not run as root, and the test fails when that call is
removed. Removing a barrier (syscall and oracle record) fails the
power-loss tests that cross it. Both kinds of evidence work on tmpfs too, so
the tier choice below is about the rule, not about observability.

## The rule

`service_state::test_fs::Profile::new(Tier)` creates every fixture profile in
these suites.

- `Tier::Durable`: the ordinary temp directory, exactly what every fixture
  used before. On a disk-backed `TMPDIR` that means real fsync and real
  FULL-synchronous commits (on hosts whose `/tmp` is tmpfs it never did).
  **Any test that can call
  `TestFs::power_loss()` uses it**, including every randomly generated
  schedule (`ai_operations_reference_state_machine`, the deep run and its
  coverage campaign), because a random schedule can draw `PowerLoss`.
- `Tier::Volatile`: `/dev/shm` on Linux (fsync is free there), the ordinary
  temp directory elsewhere. Only for state-machine cases whose crashes are
  process deaths (restart, injected checkpoint, rolled-back commit) and whose
  faults are oracle-injected (`faults`, `fail_next_*`).

The oracle of a volatile profile panics in `power_loss()`, so a power-loss
case cannot run on the volatile tier unnoticed
(`test_fs::tests::only_a_durable_profile_store_can_lose_power` keeps that
guard armed). The guard keys on the store root lying under the profile
directory, so keep every store a fixture opens inside its profile. The tier
is a policy boundary: survival after a modelled power loss is still decided
by the oracle on either tier. The model's `Machine::new()`
and the matrix `Fixture::new()` are volatile; `Machine::durable()` and
`Fixture::on(case, Tier::Durable)` are not. The other durable-store suites
(`service_state::tests`, `host_spools`, `artifacts`, `job_store`, `test_fs`)
still use plain temp directories on a real filesystem.

No production default changed: the store still opens with
`synchronous = FULL`, and both tiers run the same production code.

When you add a durable-store test, pick the tier by what the assertion
depends on. If it asserts what survives power loss, it is `Durable`. If it
asserts a state transition across restarts or injected faults, `Volatile` is
correct and keeps the serialized suites fast.
