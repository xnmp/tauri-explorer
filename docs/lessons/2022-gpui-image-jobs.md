# GPUI image jobs: outcomes can beat the start reply (#2022)

**Symptom (by construction, caught in review of the port).** The platform's
`start_nano_banana_job` / `start_upscale_job` spawn the job and then return
its id. A job that fails fast (a missing CLI, a refused output target in the
worker, a test fake) publishes `{prefix}-complete`/`-error` through the
`PluginJobEvents` sink before the shell has the id, so a store that only
applies outcomes for ids it already registered drops the outcome and the row
spins forever.

**Fix.** `model::background_jobs::BackgroundJobs` buffers an outcome for an
unknown `(kind, id)` (bounded, 128) and applies it when `accept` registers
the id; an applied outcome is remembered (bounded, 1024), so a repeat or a
late second event changes nothing. This is the WebView's rule in
`state/plugin-jobs.ts` ("listener ownership precedes the backend
invocation"). Retry registers the replacement only after `end_retry` removed
the failed entry, so the two never show together.
`tests/ui_image_jobs.rs::an_outcome_that_arrives_before_the_start_reply_still_lands`
and `model::background_jobs::tests::an_outcome_that_beats_its_start_reply_applies_once_registered`.

**Ownership.** Each window has its own outcome channel (`ui::background_jobs::WindowJobs`).
Closing the window closes the channel for every sender, so a job still
running (the platform offers no cancel for the built-in image jobs, as
under the WebView) publishes into nothing instead of another window.

**Keys.** The dialogs only learn whether a key is stored; the key is read
from the shared plugin storage at each start (Retry included) and handed to
the platform as `model::ai::Secret`, never kept in a job or drawn.

**Related layout gotcha.** A view embedded in a dialog (`ui::plugin_keys`)
sized its rows to their content: a long help text made a 1,078px row in a
600px dialog, its Save button out of reach. Placed in Settings → AI it also
pushed the Appearance rows below the fold, breaking tests that click them;
the WebView keeps plugin sections in the Plugins dialog, and so does the
shell now. Give embedded views and their
rows `w_full()` and assert the row fits its container
(`without_a_key_the_dialog_points_to_the_key_field_and_starts_nothing`).

**Review findings (fixed).** The key field is write-only, so Save with it
untouched must not store an empty key (it erased the stored one); Clear is
explicit. A finished job refreshes its folder at once, as `plugin-jobs.ts`
does, rather than waiting for the watcher
(`generate_starts_the_job_with_the_stored_key_and_shows_its_progress`).
