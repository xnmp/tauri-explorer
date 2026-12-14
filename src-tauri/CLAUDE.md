# Native crate rules

All Tauri commands must be `async fn` (root `CLAUDE.md`). Most modules sit flat
in `src/`, so rules for some of them live with their feature:

| Module | Rules |
| --- | --- |
| `git.rs`, `git_*.rs`, `github.rs` (here and in the platform crate) | `src/lib/components/git-graph/CLAUDE.md` |
| `search_cache.rs`, `search.rs` (both in the platform crate), `files/fs_watcher.rs`, `files/recycle_bin.rs` (platform crate; `system::open_recycle_bin` forwards) | `src-tauri/src/files/CLAUDE.md` |
| `renderer_owner.rs` | `src-tauri/src/renderer_owner/CLAUDE.md` |
| `user_report.rs`, `user_report_github.rs` | `website/api/CLAUDE.md` |
| `main.rs` (`processEntryMs`), startup logging | `e2e-tauri/CLAUDE.md` § Native qualification |
| `archive.rs` (SCM archive) | `src/lib/components/CLAUDE.md` § SCM |

Window creation paths (Rust main, fresh child, parked warm window: `main.rs`,
`window_launch.rs`, `warm_pool.rs`) must seed the requested title before
visibility; the page's reactive `window-title` sync then follows the active
explorer path (`src/lib/state/CLAUDE.md`).

## Unclean-exit marker (`crates/explorer-platform/src/session_marker.rs`, #1686)

Every orderly exit path must run `release_process_resources` (it disarms the
session marker first): `RunEvent::Exit`, the updater's Windows `on_before_exit`,
and the Unix signal path in the platform's `termination_signals.rs` (#2170); an unprevented
`ExitRequested` disarms already, so a teardown hang killed by the user is not
reported. A new path that exits without it makes the next launch report "did
not exit cleanly". Only the main process of a release build arms or reviews
markers (`session_marker::enabled`: debug builds opt in with
`TAURI_EXPLORER_SESSION_MARKER=1`; `e2e-hooks` builds never, since their
drivers SIGKILL the app); `start` sits after the portal branch in setup.
Liveness is the OS file lock, never a PID; markers also record the installation
(`build`), so two installs of one version never judge each other. Only
foreground windows take the crash report (`claimLaunchCrash`). In-process tests
release a marker with `abandon`, not `drop`: a sibling test's fork can share
the descriptor, and so the lock, until it execs. The marker lives in the
platform crate, but the exit paths that disarm it, `release_process_resources`
and its real-process signal test (`src-tauri/test_support/session_marker_test.rs`)
are the app's.

## Shared platform crate (`crates/explorer-platform`, #2023)

Tauri-free backend services live in `crates/explorer-platform`, which the
Tauri crate and the native GPUI shell (#2022) both use. `src/lib.rs`
re-exports each moved module at its old `crate::<name>` path, so call sites
stay unchanged. Tauri commands that wrap platform code must remain thin
`async fn` wrappers. The platform crate may not depend on tauri, wry,
webkit2gtk, webview2 or GPUI; `node scripts/check-core-purity.mjs` enforces
this. Its `cfg(test)` fault-injection hooks reach the app's tests through
the `test-support` feature, which the app enables in dev-dependencies.

The Tauri-free core of `files/` lives in `crates/explorer-platform/src/files/`
(#2024): identity-checked removal, trash/Recycle Bin dispatch, listing and
restore planning, the batch worker, the recovery models and SQLite journal
(`schema.sql` unchanged), drives and Linux volume discovery, launchers, plus
`os_recent` and `git_discard`. `src/files/mod.rs` and `src/files/recovery/mod.rs`
re-export them at their old `crate::files::` paths. The trash, permanent
delete, restore and Recycle Bin orchestration is the platform's too, generic
over `files::admission::Admit` (#2028): the app passes the recovery `Runtime`,
which admits Linux work through the coordinator, and a shell without the
coordinator passes `Unadmitted`. The recovery coordinator and runtime, undo
history, mutation receipts, the copy/move sessions and the transfer engine
are the platform's too (#2043), behind ports the shell implements: the runtime
reads budgets through `settings::Settings` (`SettingsFile`, the same
`settings.json`, unless a shell supplies another) and reports changed listings
through `recovery::DirectoryChanges`; the app builds its runtime with
`files::recovery::runtime`, which wires `files::fs_watcher`. Renderer
subscriptions follow a `lifetime::Owner` the shell retires (the app's
`renderer_owner::Owner`), progress crosses as `progress::ProgressSink`, and
`durable-recovery`/`e2e-renderer-recovery` are platform features the app's
same-named features enable. The app keeps the Tauri commands (recovery
`commands.rs` with its IPC channels, `file_ops` previews, crop capture and
save) and the native probe's channel receipts. Platform blocking work goes through
`explorer_platform::executor::spawn_blocking`, which always uses one global
runtime (Tauri's, installed at startup; an owned one otherwise) and never the
caller's: a test's current-thread runtime would otherwise wait for detached
cleanup on drop. Event emission crosses the boundary as closures or sinks
(`linux_volumes::init_monitor`). Tests that need the app's glue (its watcher,
listing cache, Tauri windows or channels) stay in `src-tauri/test_support/` and
import the platform paths explicitly; the rest move with their module and
drive the platform runtime (`Runtime::new`, test-support only) directly.

Search, content search, thumbnails, crop encoding, the clipboard and the
wallpaper backends live in the platform crate too (#2027). The app's
`search.rs`, `content_search.rs`, `thumbnails.rs`, `clipboard/mod.rs` and
`wallpaper.rs` keep only the Tauri commands, which forward to platform
functions of the same name; `image_crop` is re-exported at `crate::image_crop`.
Events cross the boundary as a sink or closure: Quick Open publishes through
`search::SearchResultsSink`, content search and clipboard publication take an
`emit`/`notify` closure. Quick Open caches a root's listing only while the
shell's recursive watch covers it; the app passes `files::fs_watcher` as
`search::SearchCacheCoverage`, and the streaming, #651 and #1404 tests that
need that real watcher stay in `src-tauri/test_support/`. The preview
renditions' asset-protocol scope (`thumbnails/preview_rendition.rs`) stays in
the app. `thumbnails` and `image_crop` sit behind the default `native-codecs`
feature, because libjpeg-turbo and the AVIF codec are C libraries built with
CMake: cross-checks of `-p explorer-platform` from a host without a target C
toolchain (`cargo xwin check`, macOS `CC=true cargo check`) pass
`--no-default-features`.
The app always enables the feature, so checking the app crate still needs the
target's C toolchain. Test fixtures under `src-tauri/` that platform tests read
are mapped to the platform crate by `scripts/rust-affected.mjs` through the
string literal naming them. The platform's `e2e-hooks`
feature is only enabled through the app's `e2e-hooks`.

The AI text/agent service (`ai/`, `ai_rename`, `ai_organize`, `gemini`) and
the installed-plugin runtime (`installed_plugins/`: package lifecycle,
brokers, job and service bridges, the AI operations queue, provenance, the
`--install-plugin` CLI) moved to the platform crate too (#2036), with
`plugin_job::JobControl`, `process_supervisor`, `recovery_actor`,
`config_paths` and `portal_mode`. The app's `ai/mod.rs` and
`installed_plugins/mod.rs` keep only the Tauri commands: they pass window
callers and window-closed owner checks in, and emit `plugins:changed` and
`ai:text-configuration-changed` themselves. Brokers reach the windows through
the `installed_plugins::PluginHost` sink the app installs at startup over its
`AppHandle`. The Linux `*_native_tests.rs` fixtures moved with the runtime and
initialize it with a recording `test_host::TestHost` instead of a Wry app, so
`shared-ai-services.yml` runs them with `-p explorer-platform`.

The git graph and SCM services moved to the platform crate under their app
module names (#2042): `git` (status, diff, stage/unstage, discard, hunk apply,
commit, `.gitignore`, untracked archive/trash, repo root and directory scope,
with the WSL `git` delegation and porcelain v2 parser), `git_actions` (graph
mutations and undo, fetch/pull/remote delete, local-branch sync),
`git_log` and `git_branch_status`. Each is an async service over the
synchronous cores (`git_scm`, `git_graph_ops`, `git_history`), owning its
`TaskRegistry` and running blocking work on the executor; the app's modules of
the same name keep only the Tauri commands, which forward to the platform
functions of the same name. `git_pull` takes a phase sink closure instead of an
IPC `Channel`; the app adapts its channel in `git_actions::phase_sink` and
tests that adapter. The raw-name status test stays in the app because its
oracle is the app's directory listing. `github.rs` and `git_avatar.rs`
followed in #2089 (below). The Windows contract loop in `e2e-tauri.yml`
filters `explorer-platform:git::tests::…`.

The terminal PTY core, the update-channel policy and the Details-column
metadata cores live in the platform crate too (#2040): `terminal` (registry,
owner checks, input sequencer, `on_window_destroyed`), `update_check`
(`eligibility` with its own `Bundle` enum, `release_order`, `restart_fds`, the
notify-only notice), `http_timeouts`, `media_duration` (behind `native-codecs`
with `thumbnails`, whose video detection and ffmpeg path it reuses),
`files::image_resolution` and `open_history`. The app's `terminal.rs` passes
`window.label()` as the owner and emit closures; `update_check.rs` keeps the
signed self-update (`self_update.rs`: `tauri-plugin-updater`,
`release_process_resources` on the Windows exit path), `gather_install_facts`
(it maps Tauri's `BundleType`), both commands, the `tauri.conf.json`
endpoint-pin test, and passes its own `CARGO_PKG_VERSION` to the notice.

The shared recent-files and folder-frecency history (`shared_history`, #2043)
owns its database path too (#2123): `store::default_path` is
`<data_local_dir>/tauri-explorer/history.sqlite`, so the app's commands
forward to the store on `store::default_path` and any other shell opens the
same file. Each collection family is one JSON document in its own table
(`store::transact`), so a binary predating a family never rewrites it. The
palette's command history (#2178) is the `command_history` table:
`store::list_command_history(path, seed)` returns `[{id, accesses}]` after
importing `seed` (a shell's legacy history) only into an empty table, and
`store::record_command_access(path, id, timestamp)` appends an access (100
commands, 10 accesses each, lowest frecency evicted). Ranking stays in each
shell; the store only persists accesses.

Settings, config watch, reports and load diagnostics moved too (#2044):
`config` (persistence, theme and layout listing), `config_watch` (watcher,
symlink handover, debounce; `start_config_watcher` calls back with each settled
name), `crash_report`, `user_report`, `user_report_github`, `report_redaction`,
`environment`, `recent_errors` (with `RingLog`), `diagnostics_cli`,
`session_marker`, the `load_diagnostics` cores, `progress` and the plugin-job
scaffolding. The app keeps the commands, the `<app log dir>` folders
(`crashes`, `slow-loads`), the panic hook, `report_window_scale`, the
`tauri_plugin_log` chaining, `release_process_resources`, the emitters and the
traced reply (`load_diagnostics/reply.rs`). Version-stamped output takes the
shell's version: `session_marker::start`, `crash_report::record_frontend_crash`,
`user_report::submit_user_report` and `diagnostics_cli::run_if_requested` as
an argument, `load_diagnostics::set_app_version` and
`environment::set_webview_version_probe` once at startup (before any summary or
listing), since `env!("CARGO_PKG_VERSION")` in the platform is the platform's.
Progress and plugin-job events cross as `progress::ProgressSink` and
`plugin_job::PluginJobEvents` (the app's `AppEvents` from #2043, and `TauriJobEvents`).

The shell seams the GPUI shell's batch C needed moved too (#2046). Quick
Open's recursive cache watch is the platform's `files::watch_observation`,
`files::search_observation` and `files::search_watch`: the app's
`files/fs_watcher.rs` keeps the directory leases and admits recursive coverage
per lease through `recursive_observation`, and a shell without leases uses
`search_watch::SearchCacheWatch` as its `SearchCacheCoverage`. The clipboard
exposes `FileClipboardSnapshot` accessors and a `FileClipboard` worker handle;
`fake_backend::FakeOs`, the injected `NativeHarness` watcher, change receipts,
the registration gate and the Wayland data-control test compositor are
`cfg(test)` or `test-support` only. `files::video_info`, `files::pdf_preview`
and the translucency material policy (`translucency`) are platform cores; the
app keeps their Tauri commands, the `WindowEffect` mapping, the init scripts
and `url_material`. Listing rows carry their sub-second modification time
(`modified_nanos`) so content versions see same-second rewrites
(`docs/lessons/2046-sub-second-content-versions.md`).

ZIP compress/extract and image palette extraction moved too (#2068).
`archive::run` selects the output, admits it through the recovery `Runtime`
(`files::admission::admitted_execute`), registers the job for
`cancel_compress`/`cancel_extract`, cancels when the shell's `lifetime::Owner`
retires and reports progress through an optional `archive::ProgressEvents`
sink; it returns the forward `MutationOutcome`. The app's `archive.rs` keeps
the commands and runs the job under `file_history::run_forward` with the
renderer owner and `progress::AppEvents`; its two run-path tests need that
history service and stay in `src-tauri/test_support/archive_admission.rs`.
The listing is `archive/listing.rs`. `palette` (median cut) sits behind
`native-codecs` with `thumbnails`, whose decode limits it uses.

The Report Issue dialog's two report cores moved too (#2070):
`clipboard::report` (attachment routing from the OS clipboard, built from
`user_report`: one copied video wins, several files are refused, else the
image with the copied file as fallback) with the async
`clipboard_has_report_attachment`/`clipboard_read_report_attachment`, and
`recent_actions` (the identifier-only, 30-action process trail: `record`,
`render`, non-blocking `render_for_crash`). The app keeps both Tauri commands
as forwards and re-exports `render_for_crash` at `crate::recent_actions` for
its panic hook and frontend crash files.

The built-in image providers moved too (#2076): `nano_banana` (Gemini CLI
edit), `upscale` (fal.ai SeedVR2), `fal` (upload, queue poll, download) and
`image_operation` (input snapshots, traced publication, attempt settlement),
with `plugin_job::CommitTraced`. `start_nano_banana_job` and
`start_upscale_job` take the shell's `plugin_job::PluginJobEvents` sink and a
request struct and spawn on the platform executor; `trace:changed` and the
`{prefix}-complete`/`-error` events go through that sink. The app's commands
pass `plugin_job::TauriJobEvents`. `fal`, `image_operation` and `gemini` are
no longer re-exported at `crate::` because nothing in the app uses them
(an unused `pub(crate) use` fails `-D warnings`). `ai_rename` and
`ai_organize` expose `build_prompt` and `text_prompt`, which splits the
same request into instructions and file input (`ai::TextPrompt`) for a text
service. `config_paths::ConfigRootOverride` (`cfg(test)`/`test-support`) gives
real-platform tests a private config root, since `dirs::config_dir` ignores
`XDG_CONFIG_HOME` on macOS and Windows; `config_dir` and the `settings.json`
reader resolve through `config_paths::config_root`. `OpenWithApplication`
has `id()` and `name()` accessors.

Additional GPUI shared seams moved too (#2079): `github_remote`
(`parse_github_remote`, `selected_remote`, `remote_url`,
`git_issues_url_for_root`), crop capture
and `SavePlan` execution in `files::image_crop` (behind `native-codecs`,
keeping `SourceRevision` and `verify_source` ungated for recovery;
`src/files/image_crop.rs` keeps `capture_image_crop`), the
`ImageJobRegistry`/`ImageJobGuard`/`cancel_image_job` cancellation registry
in `plugin_job` wired into `start_nano_banana_job` and `start_upscale_job`
(with the `cancel_image_job` Tauri command), and `nano_banana::redact_cli_stderr`
redacting secrets, tokens and paths from Gemini CLI exit errors.

The GitHub PR services and the avatar cache moved too (#2089): `github`
(PR reads over GraphQL/REST with the TTL cache and its revision, failed-check
listing and logs through `gh`, PR mutations with cross-window admission and
`PrContext`) and `git_avatar` (resolution, validation, disk cache and the
fetch semaphore). The app's `github.rs` and `git_avatar.rs` keep only the
commands, which forward to the platform functions of the same name; the PR
subprocess tests and their `gh` launcher moved to the platform's
`test_support/`. Pull, fetch and remote-branch delete were already cancellable
by any shell through `git_actions::cancel_git_network_operation` with a
caller-chosen id; the blocking worker now owns that id's `TaskRegistration`,
so a shell that drops the operation's future can still cancel the orphaned
child, and the id is released when the work ends.

The Recycle Bin launcher moved too (#2112): `files::recycle_bin::open_recycle_bin`
(Linux FileManager1 `trash:///` with the definite-unavailability graphical
file-manager fallback, the Windows/macOS shell launcher with scrubbed child
env and background reaping) runs on the platform executor, and the app's
`system::open_recycle_bin` command only forwards to it; the #660/#757 tests
moved to the platform's `test_support/`.

The FileChooser portal backend moved too (#2155): `portal` (Linux only; the
zbus interface, option parsing, URI replies, `claim_bus_name` with
`DoNotQueue`, `start_portal_service`, the `idle` policy and its effects, and
`parent_identifier`) serves requests through the shell's
`portal::PickerHost`: `open(PickerRequest, ServiceHold) -> PickerFuture`
shows a picker and resolves its verdict, dropping the `ServiceHold` once the
picker's window is gone, and `exit()` ends the process after the idle
service has released its name. Timers and the exit drain run on the platform
executor. `claim_bus_name` is async, so the shell drives it to completion on
its runtime before starting its GUI toolkit (#1995); the app blocks on it on
Tauri's runtime. The app's `portal.rs` keeps the picker window (`PickerWindows`,
the `picker_respond` token map, the query string) and `portal/parent.rs` (GTK
parent attach); the platform tests drive the interface with a fake host and no
bus, and `tests/portal_lifecycle.rs` still runs the real binary on a private
bus. `files::file_ops::path_matches_kind`/`check_paths_exist` are the
platform's too; the app's `check_paths_exist` command forwards.

The large-listing memory release (#1416) moved too (#2168): `memory_release`
is compiled only for glibc (`all(target_os = "linux", target_env = "gnu")`,
like the app's call sites). A shell calls `configure_allocator` once at
startup (fixed mmap/trim thresholds) and `listing_encoded(entries)` after
each listing; a 10k+ listing queues `malloc_trim(0)` on the platform executor
now and once more at the next listing. `listing_freed` releases on the
caller's thread after the app's `files::listing_reaper` frees a deferred
listing. The app re-exports it at `crate::memory_release`.

## Crate and test layout

- Rust test modules included with `#[path]` from production modules belong in `src-tauri/test_support/`, not Cargo's auto-discovered `src-tauri/tests/`. Keeping source-included modules under `tests/` makes `cargo clippy --all-targets` compile them again as standalone integration crates, where their `super`/`crate` imports are invalid.
- The native crate is a desktop application library with no Rust doctest examples; keep `[lib] doctest = false` so shared qualification target caches cannot feed a zero-test rustdoc harness mixed-feature Tauri artifacts. Unit and integration tests remain under ordinary `cargo test` targets.

## Portable tests

Unix subprocess fixtures must execute checked-in launchers and read generated
scripts as shell input. A concurrent fork can retain a freshly written script's
writable descriptor until exec, causing Linux `ETXTBSY` even after `fs::write`
returns. The companion-audio fixture uses a per-test symlink to a stable launcher
and tests extraction with its generated input held open for writing (#1838).

Cross-platform batch-worker tests must derive absolute paths from `tempfile`
instead of Unix literals such as `/drive/a`. Windows treats those literals as
root-relative, so batch admission rejects them before the behavior under test
runs (see `docs/lessons/1599-windows-native-contract-regression.md`).

Gate a platform-only Rust test module as a whole, including its imports and
helpers. Gating only its test functions can leave unused imports under Windows
`cargo clippy --all-targets -- -D warnings`. The child-env compiler regression
imports the production source; `CHILD_ENV_TEST_TARGET=x86_64-pc-windows-msvc bunx
vitest run tests/child-env-compile.test.ts` checks Windows metadata without a
linker when that Rust standard-library target is installed (#1179).

Tauri Rust listeners (`app.listen`) are not a lossless test oracle: an emit
contending with any other emit on the same app is parked until a later emit
with a listener flushes it. Inject a sink for completion events (#1215).

Use private XDG config/data/cache directories for the native library suite:
rename completion consults installed provenance plugins, so an inherited host
profile can change its warning result.

## PTY tests (`crates/explorer-platform/src/terminal.rs`)

PTY output and exit notifications come from independent threads. Native tests
that inspect the complete transcript must wait for the output channel to close
as well as for the child exit; an exit notification does not mean the last
output callback has run. Keep those waits bounded and retain terminal cleanup
on assertion failures.
When forcing output delivery to follow exit, gate a test-side forwarding
consumer, never the production PTY reader: read backpressure can prevent the
shell from exiting. Include output larger than the PTY buffer to catch this.
For cwd/lifecycle tests, observe initial shell output before writing input;
startup typeahead has separate regression coverage.

## Git discard tests (`crates/explorer-platform/src/git_discard.rs`, tests in `test_support/git_discard.rs`)

External-filter discard tests must check index/worktree cleanliness with native
Git. libgit2 does not run external clean filters, so its status can report a
restored smudged file as modified when metadata forces a rehash. Force a stat
cache miss in the fixture rather than relying on checkout timing (#1637).

## Config watch (`crates/explorer-platform/src/config_watch.rs`; #938, ADR 0004)

Config autoreload tests must write through the canonical target of any symlinked config file or theme directory; watching the link itself does not prove inotify observes the target.

Config-watch retargets must restore every surviving descendant after retiring a
recursive ancestor: notify's inotify backend removes descendant native watches
even if they were separately registered. Apply this restoration only to inotify;
exact-root backends such as Windows retain descendants and re-registering them
can leak native callback owners. Keep obsolete descendant cleanup obligations
until each removal succeeds, including after partial ancestor failures.
Include the permanent config-directory
watch when it is nested under that ancestor, and retain failed restorations for
retry. The Linux contracts in `src-tauri/crates/explorer-platform/test_support/config_watch_nested_roots_test.rs`
drive the production handover synchronously before writing canonical targets;
a receipt before ancestor removal can otherwise hide lost coverage (#938,
ADR 0004).
The public integration regression in `src-tauri/crates/explorer-platform/tests/config_watch_nested_root_test.rs`
also runs against the real refresh worker. It waits for native ancestor retirement
through `/proc/self/fdinfo`, then uses a first-ever bookmarks callback as an
inotify event-loop barrier before probing the canonical nested settings target.
Keep source-included Rust test filenames ending in `_test.rs` so the publication
gate recognizes them, and retain the public integration test when testing with
the entire implementation file reverted.
Run `bun run test:config-watch` from the repository root to execute both the
watcher ownership contracts and public nested-root/symlink integration tests.
The local harness command file is ignored and may disappear between checkouts;
keep the reproducible test entry point in `package.json`, and configure the local
harness to run it alongside `bun run test`. Frontend Vitest alone does not
exercise the Rust watcher acceptance criteria.
Pending config-watch removals are cleanup obligations, not confirmed coverage.
On a return retarget, complete uncertain cleanup before registering the root
again; otherwise an unregister error after native removal can leave that root
permanently unwatched, or an error before removal can duplicate native owners.
If cleaning the returning root removes the previous plan's descendants, restore
their coverage on registration rollback. The return/failure contracts live in
`src-tauri/crates/explorer-platform/test_support/config_watch_cleanup_return_test.rs` (#938, ADR 0004).
The app's `src-tauri/src/config_watch.rs` only starts the watcher and emits
`config-file-changed`; `bun run test:config-watch` runs both crates' tests.

## Config merge writes (`crates/explorer-platform/src/config_merge.rs`, #2093)

`settings.json` and `plugin.<id>.json` are written per key by every shell:
`config::merge_config_file` takes the directory's `.config-merge.lock` (orders
the shells; compare-and-retry alone lost keys between writers starting within
one fsync), re-reads the file, applies only the changed keys, and renames
through the canonical symlink target after a byte compare-and-retry (catches
editors and sync tools, which take no lock). Send the writer's whole document
as `seed` (used only for a missing or blank file); without one, an existing
empty file is refused. A file that is not a JSON object is refused, never
replaced. Whole-file writes use `config::write_atomic_at` (temp beside
the target, fsync, rename, directory fsync). Tests inject a concurrent edit
through `config_merge::hooks::set_before_commit`.

`keybindings.json` (#2176) holds the keybinding overrides every shell shares,
in the WebView's Export/Import shape: `{"$version": 1, "navigation.goUp":
"Alt+Up", "edit.paste": null}`. Each key but `$version` is a command id; a
string is its shortcut (`domain/keybinding-parser.ts` syntax, chords as
`"Ctrl+K Ctrl+S"`), null unbinds it, an absent id follows its default.
`$version` is the default-shortcut ledger stamp
(`src/lib/domain/keybinding-migration.ts`): a shell that loads a file stamped
below its ledger pins each changed command's previous default (only where the
file has no override; `fill`), then sets the stamp; it never lowers a newer
stamp. A missing file is a fresh install: write `{"$version": <current>}`.
Write per command through `merge_config_file` (set to change or unbind,
remove to reset), seeded with the whole document so a recreated file keeps its
stamp. A file that is not a JSON object is refused and never overwritten; the
shell keeps its current bindings and reports it. The config watcher reports
the file, and the WebView re-reads it (`state/keybindings.svelte.ts`).

## GTK drag receiver acknowledgement

Vendored Wry must acknowledge accepted filesystem URI receipt as well as later
motion: GTK delivers selection data asynchronously, potentially after the final
pointer motion. A stationary release then needs no further Over to negotiate
Copy. Keep non-file URNs on DOM transport and preserve context/time admission.
The production callback regression is in `tests/helpers/platform-drag-intent.ts`
(#1806); real native filesystem outcomes remain in `e2e-tauri/specs/file-drag.spec.ts`.
