# CI trigger policy

Only `ci.yml` and the Linux matrix entries of `e2e-tauri.yml` and (for changes
under `src-tauri/crates` or `src-tauri/vendor`) `gpui-platforms.yml` run on PRs
into dev; PRs into main run only `release-gate.yml`.
`ci.yml` and `gpui-platforms.yml` (the released app's suites and packages on
every OS) gate releases and run on every dev push without path filters. The
non-gating suites (`pathScoped` in `tests/ci-trigger-policy.test.ts`: Rust
platforms, Windows installer, Linux package repositories) run on a dev push only
when it changes their inputs (push `paths`), plus a nightly `schedule` on dev
and manual dispatch (#1801). The WebView shell is no longer released (#2281), so
its suites (`manual`: macOS Smoke, macOS Native UI, Windows soak, native
recovery, perf, image-crop codecs) run by hand only, and `e2e-tauri.yml` only on
PRs that change that shell; other PRs report its required context at once (#2306). Their build caches also evicted the native app's from the
repository's 10 GB, which made every dev push compile it from scratch.
A filter lists what the suite builds, drives or reads: its own workflow and
the scripts and actions it runs; the full app build (`src/**`, `src-tauri/**`,
`static/**`, `scripts/**`, `package.json`, `bun.lock`, root configs) for a
suite that builds the app; and for Rust suites the files Rust sources
`include_*!` from outside `src-tauri` plus `package.json`, which
`tauri.conf.json` reads for its version. Err wide: a missed input lets a
regression wait for the nightly. The contract test checks representative
inputs, every repository path a step's `run` names, and every outside-crate
Rust include. A push whose changes miss a suite's filter creates no run and
therefore cancels nothing: an older dev push's run that did match keeps
running. GitHub evaluates only the first 300 changed files of a push against
`paths`; the nightly run covers a larger push that slipped through.
A release-prep push (`bun run bump-version`) changes `package.json` and the
Cargo manifests, so it still starts these suites; `paths` cannot match only a
version line. Accepted: release bumps are rare, and the next dev push cancels
any of their runs still in progress.

Every workflow that runs on dev pushes (ci.yml, gpui-platforms.yml and the path-scoped suites) declares the same workflow-level concurrency (#1798):
PRs group by workflow and full PR ref, dev pushes share one
`<workflow>-dev-push` group, both with `cancel-in-progress: true`, and every
other event (main pushes, the schedule, dispatch) gets a unique run-ID group.
A newer dev commit therefore cancels the older commit's runs: two pushes close
together used to saturate the runners, and queueing, not test execution,
dominated the release wait. Cancelling makes supersession explicit (a
`cancelled` run); a shared group with `cancel-in-progress: false` would instead
silently replace a pending run, which is why dev pushes once had no shared
group at all. A superseded commit gets no dev-push run of its own: the newer
commit's run covers its tree. Main pushes must never share a group (each one
may release). release.yml keeps its own `concurrency: release`.

Trigger changes and required-check changes must be coordinated. Before
publishing removal of macOS Smoke's PR trigger, remove `launch-smoke` from dev's
required contexts, preserving every cheap required check. The branch endpoint
exposes required contexts to push credentials even when the protection endpoints
return 404 because administration permission is missing. A workflow edit cannot
change branch protection.

Run `bunx vitest run tests/ci-trigger-policy.test.ts` to validate admission.

PRs into `main` run no CI (#1367): their code already passed its dev push.
`release.yml`'s `dev-ci-gate` (`scripts/release-ci-gate.mjs`) refuses to
tag or build unless a dev commit with the released commit's exact
tree has a successful dev-push `ci.yml` run and `gpui-platforms.yml` run. Merge
to main only after dev CI for that tree is green (the gate waits up to three hours
for a run in progress); a commit made directly on main cannot be released.
Another dev push during that wait cancels the run (#1798), and the gate then
fails with a "superseded" reason: release dev's newest tree instead. A
cancelled older commit never blocks a newer commit carrying the same tree.
A macOS job of `gpui-platforms.yml` that GitHub never gave a machine does not
refuse the release (#2304); the gate names it, and it must be rerun later.
The gate runs only when a release would happen (the version is not yet
tagged), and retries transient API 5xx responses before failing closed.
`release-gate.yml` runs the same gate on PRs into main as the `release-gate`
check, against the PR's merge commit (the tree a merge commit will release).
A workflow cannot make it required: an admin adds `release-gate` as a required
check on the "Main branch" ruleset.
Pushes to main still run `ci.yml`. `ci.yml` also runs nightly (`schedule`,
default branch dev) with the test-result cache bypassed.

After a release is published, `release.yml`'s `homebrew` job writes
`Casks/tauri-explorer.rb` to `<owner>/homebrew-tap`, rendered by
`scripts/homebrew-cask.mjs` from the published aarch64 DMG (#1876). It needs
the `HOMEBREW_TAP_TOKEN` secret (a fine-grained token with Contents
read/write on the tap only); without it the job warns and the tap stays on
the previous release. It is its own job so a tap failure never touches the
release, and "Re-run failed jobs" retries only the tap write.

`shared-ai-services.yml` is dispatch-only: `gh workflow run
shared-ai-services.yml --ref <branch> -f plugin_revision=<40-hex TraceExplorer
commit with both SDK3 packages>`. It checks out the private `xnmp/TraceExplorer`
with the `TRACE_EXPLORER_TOKEN` secret (a fine-grained token with read-only
Contents on that repo; the default token cannot read it, #2045). Its Linux
native fixtures each must run exactly one test: `--exact` with a renamed test
runs nothing and exits 0. Nothing runs it automatically, so dispatch it after
changing `installed_plugins` or `service_state` behaviour they cover.

`ci-auto-rerun.yml` (`workflow_run`, so the default-branch copy runs) re-runs a
failed first attempt's failed jobs once, only when every failed non-gate job
stopped at an install/setup step (`SETUP_STEP` in `scripts/ci-jobs.mjs`). Gate
jobs print each upstream shard's result and failing step first; the report is
`continue-on-error` and never decides the gate. A pull_request run is re-run
only while it is the newest run of its workflow for the branch and the open
PR's head is still its `head_sha`, and a dev push run only while it is the
newest dev push run of its workflow and dev's head is still its `head_sha`
(`staleRunReason`): a re-run joins the PR's or dev's cancel-in-progress group
and would otherwise cancel the newer run. A run cancelled by supersession
concludes `cancelled`, which the workflow's `failure`-only condition skips;
`staleRunReason` covers a run that failed before a newer push arrived.

ci.yml has no report-only jobs (#1802): each runner slot waits in the queue,
and a seconds-long job once waited 13 minutes for one. The required gates
(`frontend`, `webkit`, `rust`, `code-maps`; dev branch protection also
requires e2e-tauri.yml's `smoke (ubuntu-latest)`) carry the diagnostics:
the upstream-result report, their targets' test-result cache summary and, in
`frontend`, the dev-push impact map. Every step before a gate's final
decision step is `continue-on-error` with a step timeout, and the gate's job
timeout exceeds their sum, so diagnostics can never change a gate's verdict.
A gate's `needs` lists only the jobs it decides on; adding one to host a
report would delay that check. The required checks cannot merge into fewer
jobs: each context is a job name.

`e2e-shard-timings.yml` (weekly) pushes nothing: the repository does not let
GITHUB_TOKEN open PRs. It uploads the regenerated timings as the
`e2e-shard-timings` artifact and writes the drift to the job summary; apply it
in an ordinary PR. It fails with an error when no successful dev run exists;
superseded (cancelled) dev runs are not successful and are skipped.

# Tauri Linux apt packages (#1371)

Every job that needs Tauri's Linux system libraries installs them through
`.github/actions/tauri-linux-deps` (a step with `timeout-minutes` and an
`install` name, so ci-auto-rerun treats a failure as setup), never a bare
`apt-get`. Each apt attempt is bounded (`apt.sh`: 120 s per index refresh,
240 s per install, 3 attempts) and downloaded `.deb`s are cached under
`tauri-apt-v1-<ImageOS>-<package list>-<install plan>`; PRs restore but do not
save. apt fetches whatever the refreshed index selects and only reuses a
cached `.deb` whose filename (package_version_arch) matches, so a stale entry
only costs downloads. The step timeout (25 min) covers the worst case of all
attempts (~19 min) plus cache restore. `rust-suite` refreshes the index in its own step
before the test-result probe (the hashed candidate versions) and passes
`update-index: "false"`. `bounded` runs `sudo timeout …`, never
`timeout sudo …`: the runners' `use_pty` sudo shields its command from
timeout's group signal, orphaning apt/dpkg with the lock held (#1520).
`ubuntu-latest` moves between Ubuntu releases (24.04 → 26.04 in Nov 2026),
and packages get renamed: write a renamed package as `new|old`
(`webkitgtk-webdriver|webkit2gtk-driver`), and `apt.sh` installs the first
alternative with a candidate, so one list works on both images while GitHub
rolls the new one out. Probe candidates from captured output, never
`apt-cache … | grep -q`, which returns SIGPIPE (141) under pipefail. The 26.04
image's `/usr/bin/sleep` is uutils coreutils and does not run under another
name, so process fixtures link the Node binary instead (#1666).
Playwright refuses 26.04 hosts outright, so every Playwright job, including
perf.yml's Tiles guard, runs in the pinned Playwright container.
Contracts: `tests/ci-apt-install.test.ts`.

# Browser jobs in the Playwright container (#1367)

`chromium`, `chromium-view-modes` and `webkit-tests` run in
`mcr.microsoft.com/playwright:v<version>-noble@sha256:<digest>`, whose tag must
equal bun.lock's `@playwright/test` (`tests/ci-playwright-container.test.ts`).
Bumping Playwright means bumping the three `container.image` references, plus
`e2e-impact-map.yml`'s coverage job (tag
and digest, from `docker buildx imagetools inspect`) and `ImageVersion`
(`<version>_<digest hex>`, the cache identity) in the same PR. The image has browsers, GStreamer, fonts and xvfb but no
unzip, jq or gh: bun comes from the `@oven/bun-linux-x64` npm package at
`CONTAINER_BUN_VERSION` (ci.yml's workflow env, the single pin; e2e-impact-map.yml repeats it and a test keeps them equal), installed with
`--ignore-scripts` and checked with `bun --version` (setup-bun needs unzip), the test cache extracts artifacts with `python3 -m zipfile`, and paths
an action reads must come from `$RUNNER_TEMP` inside the container (exported
to `GITHUB_ENV`), not `${{ runner.temp }}`, which names the host path. Git
needs `safe.directory` because the container runs as root.
Chromium runs 2 shards and view modes 1, each with `PW_WORKERS=2`; WebKit
runs 8 shards with one worker, because two workers per WebKit runner
overran the 40-minute shard budget with new failures (#1368, run
40068235372); eight shards plan ~18 minutes each (#1798; six planned ~24
and ran 21-36, the dev-push critical path). The planner
(`scripts/e2e-shards.mjs plan`) balances any count from
`strategy.job-total`. Changing a Chromium matrix also changes
`EXPECTED_REPORTS` in the `frontend` gate's impact-map merge step (WebKit records no
coverage).
`ImageOS`/`ImageVersion` are set to the container so cached results are scoped
to it. Each shard bounds Playwright with `E2E_GLOBAL_TIMEOUT_MINUTES`, below
the step `timeout-minutes`, below the job cap.

# Shared browser-test bundle (#1381)

The `e2e-build` job builds the frontend once per run with
`E2E_BROWSER_BUILD=1 bun run build` and uploads `build/` as the
`e2e-browser-build` artifact (1 day). Every browser shard downloads it and sets
`E2E_BUILD_DIR=build` before its test-result cache key (the variable is hashed
in `turbo.json`, so a result is replayed only for the same kind of server);
Playwright then serves it with `scripts/serve-e2e-build.mjs` instead of
`bun run dev`. A shard without the artifact serves the dev server, as before;
shards run even when `e2e-build` fails (`!cancelled()`).

It is the production bundle with E2E hooks off, as on the dev server, plus a
chunk at the exact URL of each `/src/...` or `/node_modules/...` module that a
spec imports in the page, so those specs share the app's module instance as
they do under Vite (`scripts/e2e-browser-build.mjs`). Write such URLs as string
literals in specs: a URL built at runtime is not emitted and 404s. Specs that
intercept requests (directly or through a local helper), and specs carrying an
`e2e-app-server: dev` marker with a `Retire-when` tag, run on a dev server
beside the bundle (`e2e/app-server.ts`); no spec currently carries the marker. Code gated
on `import.meta.env.DEV` does not run in CI shards; gate test-visible
diagnostics on the dev server or hooks explicitly. Local runs and
`e2e-impact-map.yml` keep the dev server.

# Dev-push impact map (#1386)

On dev pushes (only: not PRs, main pushes, the schedule or dispatch, none of
which publish) both Chromium jobs run with `E2E_COVERAGE=function`: CDP precise coverage without block counts, about 5%
slower. On the bundle, `e2e/impact-coverage.ts` attributes each chunk through
its hidden source map (`sourcemap: "hidden"` in browser-test builds) and
`build/e2e-chunk-modules.json`, which lists every repository module a chunk
contains, including CSS and constants-only modules, so an evaluated chunk
marks all of them loaded (`scripts/impact-bundle.mjs`). A chunk without map
data makes the test's record incomplete. Rollup's chunk lists omit modules
tree-shaken away entirely; `build/e2e-unbundled-modules.json` lists the
build graph's other `src/` modules, and every test that evaluated a chunk
counts as loading them, so an edit that brings one into the bundle
over-selects (#1391). Requests are attributed to each spec's own app server
(the `baseURL` fixture), so specs on the dev server beside the bundle record
their assets too, and every record names its `server`. Each shard uploads its records and
Playwright JSON report; the `frontend` gate's impact-map steps (#1802; each
`continue-on-error` with a step timeout, their sum below the gate's job
timeout and the gate's decision the last step: an advisory artifact must never
fail the required check or the dev push whose conclusion gates releases)
merge them with
`--commit $GITHUB_SHA` and publishes `e2e-impact-map` only when all
`EXPECTED_REPORTS` (3, the two matrices) are present: a shard replayed from
the test-result cache records nothing, and the previous map then stays the
newest. The nightly `e2e-impact-map.yml` run (block coverage, dev server,
checked out at `github.sha` so map commit and coverage agree) is the backstop.

PRs pick the map with `scripts/impact-map-source.mjs`: the newest unexpired
`e2e-impact-map` artifact whose producing run is a push, schedule or dispatch
of ci.yml (preferred) or else e2e-impact-map.yml on `dev` in this repository.
The map records the app server kind it ran on (`server`: `bundle` for
ci.yml, `dev` for the nightly, `mixed` when a dev-push shard fell back to the
dev server; absent on older maps, read as `unknown`), the
`changes` job publishes it as `impact-server`, and a browser shard whose own
server differs (a missing `e2e-browser-build` artifact, a nightly map, an old
map) plans ALL for its tier: module boundaries differ between chunks and
per-module scripts, and the equivalence is unverified (#1391). Shards
therefore download the bundle and choose their server before planning. The artifact name
alone is not trusted, since any run (including a PR from a branch named `dev`)
can upload one. Newest is by artifact `created_at`, not commit order; that is
safe because drift is a two-way tree diff between the map's commit and the
merge base, whichever is newer.

# PR test selection (#1175)

On `pull_request`, ci.yml's `changes` job narrows each tier from the PR merge
diff (`HEAD^1...HEAD`) and nothing else: `scripts/e2e-affected.mjs` (browser
specs), `scripts/unit-affected.mjs` (`vitest related` inputs) and
`scripts/rust-affected.mjs` (`cargo test -p` members via `cargo metadata`).
Each publishes `ALL`, `NONE` or a list plus a reason, and every test step logs
which it ran and why. Browser selection is per engine (#1367); with a test-impact map the three
tiers select by coverage instead (#1368, below). Without one: `e2e`
(`--strict`, Chromium: every spec for any `src/` change), `webkit` (`--webkit`:
the Chromium selection when narrow, else cluster-mapped plus the curated
`browserName`/`@webkit` specs, or ALL for a `WEBKIT_SENSITIVE` path, component
styling, or anything the clusters cannot place) and `view-modes`
(`--view-modes`: specs iterating `VIEW_MODES` reached through a view-mode
component or spec, run with `ALL_VIEW_MODES=1`; ALL = every such spec, also
selected by stylesheets, themes and global markup). A
browser job whose selection is `NONE` is skipped and its gate accepts that
only for `NONE`. A version-only diff (`scripts/version-only.mjs`) selects e2e
NONE, rust NONE and only the unit tests that read the bumped files.
`map-feature.md` changes select the union of the base and head maps. Pushes and manual runs always use `ALL`. Any doubt is
`ALL` for that tier: a selector failure, an unknown file type, an unusual path,
or more than `TEST_SELECTION_MAX_FILES` (50, set on the `changes` job) changed
files. A Rust `NONE` skips both `rust-suite` jobs (the `rust` gate accepts
that only for `NONE`); the
dorny/paths-filter docs-only gate runs first. It treats only `docs/**`,
root-level `*.md`, `output/**`, `screenshots/**` and `evidence/**` as
documentation: Markdown under `e2e/`, `src/`, `tests/` or elsewhere can be a
fixture or text contract and counts as code.

`vitest related` follows imports only. Tests that read files as text are found
by the selector's text scan (path or basename, or the directory for tests that
list directories); a test reading a path it builds dynamically from neither is
invisible to it, so name such inputs literally. Rust inputs outside `src-tauri/`
count only when a string literal ends in their basename (`include_bytes!`,
fixture joins), not when a comment mentions them.

Inert changes (#1974). Browser tiers ignore the root install scripts
(`arch_install.sh`, `mac_install.sh`) and all of `website/` (marketing site and
report relay): no spec, Playwright config, dev server or e2e build loads them
(turbo's `ci:e2e` inputs already exclude `website/**`); a spec naming one is
still selected by the text scan, and `website/api` stays a unit-tier input.
A modified `.rs` file whose edit `commentOnlyEdit` (rust-affected.mjs) proves
comment-only touches no crate. The proof lexes the whole old and new file
(strings, raw strings, char literals vs lifetimes, nested block comments), so a
`//` inside a multi-line string is code. It requires every code line
(including block-comment lines and lines with a trailing comment) unchanged;
each run of non-code lines keeping its shape (same blank lines, same comment
chunks and kinds: no comment added, removed or turned into a doc comment);
changed lines without tab, trailing whitespace, `////` or `///!` and with their
chunk's indentation (rustfmt, clippy); and changed `///`/`//!` lines to be
prose: no Markdown structure or list context, no removed blank doc line,
identical fenced code blocks (doctests), no emptied doc run, and no
doc-reading derive (clap, schemars, displaydoc...) in the file. A Rust NONE
skips fmt and clippy, which is why the layout and lint conditions exist.
Anything else, a new/deleted file, or a file a Rust source names in a string
literal (`include_str!`) keeps selecting its crate. Residual risk accepted:
line numbers shift (no `line!()` use today) and clippy doc-prose lints outside
those rules; dev-push CI runs everything.

# E2E test-impact map (#1368)

`e2e-impact-map.yml` (nightly on dev, and manual dispatch) runs every Chromium
spec with `E2E_COVERAGE=1 ALL_VIEW_MODES=1` in six shards and merges the
per-test V8 coverage records into the `e2e-impact-map` artifact (14 days).
Test failures do not fail the coverage job; a spec with an executed test that
left no record is marked incomplete, and PR selection always runs it. The map
is never committed.

On PRs the `changes` job installs dependencies with `--ignore-scripts`
(TypeScript finds each hunk's function and proves comment/type-only hunks
inert), downloads the newest map
from a successful dev run, fetches the map's commit (`--depth=1`) for line
translation, and passes `--impact-map=` to the three browser selectors. Each
step is `continue-on-error`: no map, a failed download, a malformed map or one
older than `MAX_MAP_AGE_HOURS` (72) selects exactly as before the map existed.
With a map, Chromium runs the specs whose tests entered the innermost
function around each changed hunk, or every spec that loaded the file for a
hunk at module level, in markup or styles, or on a function's header or
closing line (`scripts/impact-select.mjs`); plus the drift: tests that executed code
changed between the map's commit and the merge base, and specs edited since
then, because their coverage in the map is out of date (an unavailable map
commit means no map). WebKit is the selection without a map united with the
coverage and curated engine-specific specs (Chromium coverage cannot see a
WebKit-only caller), and still runs in full for `WEBKIT_SENSITIVE` paths,
component styling, engine detection or a change no Chromium test executed;
view modes keep the view-mode specs among the Chromium selection. A new file,
a file no spec loaded, an asset no spec fetched, the mock backend, config,
lockfiles, selection inputs and the map's recorder or source (`impact-collect.mjs`,
`impact-lines.mjs`, `impact-bundle.mjs`, `impact-map-source.mjs`,
`e2e/impact-coverage.ts`, this workflow) still select ALL.
Dev pushes, the nightly CI run and dispatch still run every spec.

# Test-result cache (#1176)

ci.yml runs the unit tests, each Rust suite (fmt, clippy, tests) and each
browser shard through `scripts/test-cache.mjs run --task ci:<target>`, which
runs the matching `turbo.json` task. Turborepo hashes the task's inputs (every
git-tracked file minus the task's `!` exclusions), the root `package.json` and
`bun.lock` (always, for every task), the task definition, and the env vars it
lists: the selection (`UNIT_SELECTION`, `RUST_SELECTION`, the shard's
`E2E_SHARD_SPECS`), feature flags, `RUNNER_OS`, `RUNNER_ARCH`, `ImageOS`,
`ImageVersion` and `TEST_CACHE_TOOLCHAIN` (bun/node, or rustc/cargo plus the
apt candidate versions of `TEST_CACHE_APT_PACKAGES`). An unchanged hash
replays the passing log and reports `<target>: passed from the test-result
cache`. Turborepo never stores a failed task, so a failure always re-runs.
Browser and Rust jobs probe first and skip browser, apt and build-cache setup
on a hit; the Rust job installs bun dependencies only to get Turborepo.

Inputs stay `$TURBO_DEFAULT$` plus exclusions: explicit include globs also hash
git-ignored files such as `src-tauri/target`, which rust-cache restores between
the probe and the run. The unit target reads ADRs, the README, workflows,
`website/api` and Rust sources as text contracts, so those are its inputs; the
Rust target excludes the frontend, browser specs, docs and the website; the
browser target excludes Rust, the website, docs, workflows and unit tests.
The browser target hashes the root `package.json` with its version replaced
by a placeholder (`TEST_CACHE_NORMALIZE_VERSION=1` on the browser jobs
rewrites the checkout's copy before any hash), so a release bump replays
browser shards; `PKGBUILD` is excluded from its inputs.
Environment that is neither a file nor a listed env var (Playwright's apt
dependencies, the `python3`/`rustc` some unit tests call) is covered only by
`ImageVersion`.

Each exclusion must cover only files the target never reads.
`tests/test-cache.test.ts` asks Turborepo which files each target hashes and
fails when a file named in a reader's string literal, or a listed lockfile,
config or runner script, is missing; its scratch-repository tests check that
changing each dependency re-runs the target. A test that reads a file through
a path built at runtime is invisible to the scan, so name it literally or drop
the exclusion.

Trust: GitHub's artifact service, rather than a workflow boolean or an
outside-checkout directory, enforces ownership. Only `ci.yml` push
attempts on protected `dev` in this repository are eligible producers. Each
artifact carries a target-specific passing result, checked before replay. Restore
queries those runs and downloads an artifact by its API ID from that run;
PRs cannot create artifacts in a dev run with their runtime credentials.
Even if a PR enables saving or uploads a matching name, its artifacts never
enter the eligible producer set. Same-repo PRs are also read-only: permitting
their writes safely would require a protected producer outside PR code.
Do not switch back to `actions/cache` prefix restore: a PR can shadow a dev
key with a forged pass in its own merge-ref cache on a later run.

Artifacts use `trusted-test-cache-v3-<os>-<arch>-<image>-<image version>-<target>-<run>-<attempt>`.
Restore computes the requested target's hash with Turborepo, then searches
artifacts across the latest 30 dev pushes plus the current rerun if older.
A superseded (cancelled) dev run's completed attempt is still a producer:
targets that passed before the cancellation packed their records, and a
cancelled target packs nothing.
`UNIT_SELECTION` is job-wide so restore and execution hash the same selection;
browser shard selection and Rust feature/selection variables are also available
before restore. Keep these environments aligned.

A run becomes queued/in progress again during reruns, so verify the producing
attempt's provenance through GitHub's workflow-attempt API rather than filtering
by current conclusion. Completed attempts may have unrelated failed jobs: accept
the target's own `result.json` proof of a newly passing execution, not an overall
workflow-success requirement. `pack` refuses failed, cached or read-only results
and includes only that result's cache entry in `entries.tar`. GitHub's run-owned
artifact service is the authorization boundary for this record; PR artifacts
remain ineligible regardless of their contents or name.

Restore keeps looking across artifacts and attempts until the record's target,
task and hash match the request and its unexpired cache entry is present. A
newer archive for another hash cannot hide an older match, even when concurrent
dev runs restored the same initial cache. Invalid records and unavailable or
expired entries are misses. The v3 schema deliberately ignores older artifacts
without a per-target pass record; the first dev production starts cold.
PR-specific inputs with no dev-produced result run normally on every attempt;
this trades cache hit rate for an enforceable write boundary without new secrets
or repository administration. The local Turborepo directory remains outside
the checkout to ignore committed cache files.

Each saved artifact contains `result.json` and `entries.tar` to preserve entry creation times
through zip transport. Entries expire 30 days after creation, including on
read-only runs. Prune before the probe so an expired hit cannot skip setup;
`GITHUB_ENV` carries `TEST_CACHE_PROBED_AT` into execution so crossing the TTL
between probe and run cannot invalidate a hit after dependencies were skipped.
The artifact retention is also 30 days. Keep cache data names outside the
`test-cache-*` report-artifact pattern.

Reading the cache: every cached job's step summary has one line per target,
and each required gate (`frontend`: unit and both Chromium jobs; `webkit`;
`rust`) summarises its own targets' hit rate, the targets served from the
cache, the time saved and the time executed, in continue-on-error steps
(#1802: these replaced a separate `test-cache` job). Each record (hash, hit, duration)
is uploaded as the `test-cache-<target>` artifact.

Suspected stale hit: check out the commit and run
`node scripts/test-cache.mjs explain --task ci:<target>` with the job's env
(`UNIT_SELECTION`, `RUST_*`, `E2E_ENGINE`/`E2E_SHARD_SPECS`, and the
`RUNNER_*`/`Image*` values from the job log). It prints the hash, the toolchain
fingerprint, and every hashed file and env var, computed exactly as CI does; a
file the target reads but that is missing there means the task's inputs are too
narrow. Fix `turbo.json` (the changed task definition invalidates that task),
or bump `CACHE_VERSION` in the script to discard every entry.

Bypassing: dispatch CI manually with `test_cache` unticked to re-run every
target once. That run is read-only, so it does not replace a stale entry. Set
the repository variable `TEST_CACHE=off` to stop reads everywhere; dev pushes
then re-run every target and store fresh results, which replaces stale
entries. Remove the variable afterwards. Locally, run the suite directly
(`bun run test`, `cargo test`); that never uses the cache.

# macOS signing (#1671)

`release.yml`'s macOS entry and the manual `macos-signing-check.yml` both build
through `scripts/macos-release-build.sh`, which owns Developer ID signing,
notarization of the `.app` and DMG, and the verification that gates them (the
Tauri CLI only warns when it skips notarization). The `APPLE_*` secrets are
all-or-none: none builds an unsigned DMG with a warning (an error once the
repository variable `MACOS_REQUIRE_SIGNING` is 1), a partial set fails. The
check workflow uses its own cache key so a dev run cannot seed the release
job's cached tauri-cli binary.
The script runs under macOS's stock bash 3.2 (no `mapfile`). Runbook and
secret list: `docs/macos-signing.md`.

# Windows signing (#1978)

`release.yml`'s Windows build signs the MSI and NSIS installers through
SignPath Foundation only when the repository variable `WINDOWS_SIGNING` is 1
(`scripts/windows-signing.mjs` decides before the build and fails closed on a
missing setting). SignPath fetches the `windows-unsigned` run artifact, so the
workflow needs `actions: read`. Every request waits for manual approval in
SignPath. `scripts/windows-signed-installers.ps1` verifies the result and
regenerates the updater `.sig` files, which must cover the Authenticode-signed
bytes. The release notes credit is appended after the updater manifest is
built. `windows-signing-check.yml` runs the same path manually, by default
against SignPath's `test-signing` policy, with its own cache key. Runbook:
`docs/windows-signing.md`.

# Native E2E target cache (ADR 0022)

Per ADR 0022, the native E2E target cache (`e2e-tauri.yml`) is keyed by the
exact Rust compiler identity as well as target inputs. Keep its restore and
save actions separate: save only after the native contracts and embedded build
succeed, but allow a later GUI failure to retain those safe build products.
Contract/provenance diagnostics upload before GUI execution so a failed
contract remains inspectable while independent native checks run (#694).
GitHub's explicit Bash shell enables `-e -o pipefail`; disable errexit only
around a piped diagnostic command, capture `PIPESTATUS[0]`, then restore
errexit before writing its timing artifact and returning that exact status
(#697).
