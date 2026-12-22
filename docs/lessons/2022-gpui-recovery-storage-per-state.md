# GPUI: one recovery storage per app state in tests (#2022)

**Symptom.** After batch E routed deletes through the platform recovery
runtime, `tests/ui_trash.rs` passed one test at a time and timed out when its
tests ran in parallel: every delete but one reported nothing and the item
never left its folder.

**Cause.** Each test builds its own `AppState`, and each built a recovery
runtime over the same per-process storage folder. The runtime's admission
claims cover the trash folder an item is moved into, and every test trashes
into the same private home trash. Two deletes under one storage at the same
moment are therefore one claim conflict, and the platform refuses the second
("Another operation or unresolved recovery owns these files") instead of
waiting. A probe with two runtimes on one storage, and with one runtime,
both showed the refusal; neither hung.

**Rule.**

- In-memory app states (tests) get a private recovery storage each
  (`AppState::new(None)`); the app keeps one runtime per process, over the
  Tauri app's storage, so the two shells arbitrate through the journal's OS
  admission lock.
- The shell serialises its own forward mutations (`AppState::transfers`), so
  it never refuses itself; an operation racing the Tauri app on the same
  entries is refused, never raced. That is the platform's contract, not a
  shell bug.
- Platform mutations run on Tokio, off GPUI's test scheduler, so a test must
  wait for them in real time: `tests/common/mod.rs::settle` loops until
  `ui::mutations::settled`, which counts in-flight work minus work waiting on
  a conflict prompt (a transfer queued behind a prompt is counted only from
  its turn, or the wait never ends).
