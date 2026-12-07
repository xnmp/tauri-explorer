# #2045: the Linux shared-AI native fixtures rotted unexercised

**Symptom.** `shared-ai-services.yml` is dispatch-only and had never been dispatched. Its checkout of the private TraceExplorer repo failed with the default token. Behind that, three native fixtures failed every time and one failed about one run in four. All of them predate the move into `explorer-platform` (#2036/#2041).

**Lesson.** A dispatch-only workflow is not a regression gate. #1103 changed the auto-settle semantics and never ran these fixtures, so each failure below was introduced silently. Re-run the workflow after changing `installed_plugins` or `service_state` behaviour that it covers (`.github/workflows/CLAUDE.md`).

## Workflow

- The checkout passes `token: ${{ secrets.TRACE_EXPLORER_TOKEN }}`: a fine-grained token with read-only Contents on TraceExplorer. `persist-credentials: false` stays.

## Fixtures

- **`native_startup_recovery_holds_readiness_and_shutdown_for_actual_io`: a stale test and two product bugs.**
  - *Stale assertion.* The test expected `lifecycle::drain_idle` to refuse a package while its claim was recovering. Since #1103, `drain_idle` is the single admission boundary where AI work never vetoes repair or removal: it admits the change and cancels the live work. The test now asserts the unrecovered claim keeps both packages `busy`. Calling `drain_idle` would itself fence the recovery that the test observes.
  - *Exit waited on ledger IO (product).* #1103 added a durable generation fence (`retire_generation`) at the top of `Broker::stop`. `backend::shutdown` stopped brokers one at a time, so a busy ledger kept every later plugin process alive for up to the 3 s busy timeout each. Shutdown now kills and reaps every process first (`Broker::terminate`), and it writes no fence. Closing already refuses new admissions and death recovery, and the next process treats this one's generations as dead, as after a crash. Lifecycle retirement keeps `stop`'s order: fence first, then kill.
  - *Exit waited out poll sleeps (product).* The job reconciler and the automatic-settlement loop slept a fixed 2 s between passes, and `job_bridge::shutdown` joined them. They now wait on a condvar that shutdown notifies (`idle_between_passes`).
- **`native_jobs_the_consumer_never_accepted_settle_and_free_their_package`: product bug.** A consumer that crashes inside `jobs.start` should have its job settled `Error`/`not_accepted` straight away, through `job_bridge::rejected` and the replacement consumer. #1103 made `settle_unaccepted` compare the job's durable revision with the caller's snapshot. The death handler (`disconnected`) had already moved the job to `Recovering`, which raised the revision, so `rejected` could never settle it. The job waited for the reconciler's 30 s dispatch grace instead. `rejected` now re-reads the durable row through `recovery_job`, as the reconciler does. The revision check between the fence and the settlement still applies.
- **`native_unreadable_ai_storage_keeps_legacy_backends_and_retries`: stale test.** The test expected `backend::ensure(LEGACY)` to fail once an interrupted package change appeared. LEGACY was already running at that point. Since #1103, `ensure` returns an active broker without startup admission, so its controls stay usable while an idle fence is held. The degraded-mode gate therefore holds only starts. The test now checks the gate on a legacy package that has not started (`fixture.cold-legacy`), and checks that the running one keeps serving. A mid-session journal cannot appear for a running broker in production: this process writes one only after draining that package.
- **`native_consumer_kill_while_provider_runs_settles_each_gate_order_once` (flaky): a race between two settlers (product).** With `CancelBeforeSuccess`, the provider's confirmed cancel lets two actors settle the job. One is the restarted consumer's own report (`Cancelled`). The other is the automatic sweep, through `reconcile_terminal_job`. The sweep presented every terminal operation with no output as `Discarded` ("ended without a recoverable output"), so the outcome depended on which settler ran first. `settle_dismissed_job_in` now presents a provider-confirmed cancellation as `Cancelled` on every host path, so both orders agree. It keeps the `stopped` observation fence, and the unit test `host_settlement_presents_a_confirmed_cancellation_as_cancelled` covers it.

## End-to-end spec (`e2e-tauri/specs/shared-ai-services.spec.ts`)

Once the fixtures passed, the workflow's real-app steps failed on drift from TraceExplorer at `plugin_revision` 6d9f9cc (Trace 0.4.6, Image Generation 0.1.1). The spec had been written against Trace 0.2.x/0.3.0. All of these were test updates:
- **Stylesheet count.** The spec counted every loaded stylesheet whose href contains "plugin", so the host's own `plugin-dialog.*.css` chunk counted too. It now counts each package's sheet by package id.
- **Configure button.** TraceExplorer #82 renamed the form's "Configure connections" button to "Configure". The spec finds it by its aria-label, "Configure image connections".
- **Connection select.** The native `<select>` became a select-only combobox, which carries its value in `data-value`.
- **Focus return.** Trace disables Configure while it reloads connections after the child closes, so focus cannot land on that button. It lands in the caller's dialog instead, and the spec asserts that. Returning focus to the opener would be a TraceExplorer change.
- **Screenshot hang (CI only).** On the ubuntu-22.04 runner's WebKitGTK, the WebDriver screenshot taken right after the connections child closes never returned, and it consumed the case's 60 s timeout. In-page diagnostics showed:
  - the page was visible, with no running animations or open popovers;
  - `requestAnimationFrame` ran at about 60 fps;
  - other WebDriver commands kept working while the screenshot was pending.

  It never reproduced on Arch's WebKitGTK. The app keeps rendering, so this is a driver/WebKitGTK capture problem, not a frozen UI. The spec's evidence screenshots, which are never assertions, are now bounded to 15 s. A missed capture is recorded under `missedScreenshots` in the outcomes JSON.

## Reproducing locally

The Rust fixtures need no TraceExplorer build: they script their own Python payloads. Run each one by exact name, in a fresh private XDG root under `/tmp/te-lifecycle-native.*` (or `te-service-native.*`), with `env -u DISPLAY -u WAYLAND_DISPLAY xvfb-run -a dbus-run-session -- cargo test -p explorer-platform --lib <path> -- --ignored --exact`. The runner in the workflow shows the exact setup. Under zsh, `$var` does not word-split. A loop that passes `"name log"` as one variable runs zero tests and still exits 0.

The recovery fixture's 500 ms bound after the ledger is released is sensitive to fsync latency. On a loaded desktop it can fail when the recovery actor's post-release commits are slow. Judge it on CI.

The spec runs locally too, against a private clone of TraceExplorer (never the user's checkout) built as in the workflow:
1. Build the host binary with `VITE_E2E_HOOKS=1 bun run tauri build --debug --no-bundle --features e2e-hooks`.
2. Run `env -u DISPLAY -u WAYLAND_DISPLAY TAURI_NATIVE_DRIVER_PORT=<free> TAURI_NATIVE_BACKEND_PORT=<free> bash e2e-tauri/run-shared-ai-services.sh <binary> <trace.teplugin> [<image.teplugin>]`. Everything runs under the script's own Xvfb.
3. The run rewrites `evidence/shared-ai-native/*.png`. Restore those files with `git checkout -- evidence/` unless you mean to update the evidence.
