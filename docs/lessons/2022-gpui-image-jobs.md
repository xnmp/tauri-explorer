# GPUI image jobs: outcomes can beat the start reply (#2022)

**Symptom (by construction, caught in review of the port).** The platform's
`start_nano_banana_job` / `start_upscale_job` spawn the job and then return
its id. A job that fails fast (a missing CLI, a refused output target in the
worker, a test fake) publishes `{prefix}-complete`/`-error` through the
`PluginJobEvents` sink before the shell has the id, so a store that only
applies outcomes for ids it already registered drops the outcome and the row
spins forever.

**Fix.** The race is real under one process too: the outcome and the start
reply cross from the platform's runtime by different routes. So each job gets
a channel of its own (`ui::jobs::launch`), and the task that reads it starts
only once the job is listed (`ui::jobs::register`): an early outcome waits in
its channel, and no store has to match outcomes to ids, buffer unknown ones or
remember settled ones (the WebView's `state/plugin-jobs.ts` must, because its
events share one bus). Retry registers the replacement only after `end_retry`
removed the failed entry, so the two never show together.
`tests/ui/image_jobs.rs::an_outcome_that_arrives_before_the_start_reply_still_lands`
and `an_outcome_settles_only_the_job_it_belongs_to`.

**Ownership.** `model::jobs::Jobs` holds every job; an image job names its
window and owns the task that waits for its outcome. Closing the window drops
its image jobs, which closes their channels, so a job still running (only
Cancel stops it) publishes into nothing instead of another window.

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
