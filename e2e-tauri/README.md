# Tauri-binary E2E (WebdriverIO)

A smoke suite that launches the built Tauri binary and drives it via WebDriver. Complements the Playwright suite in `../e2e/`, which runs against the browser dev server with mocked IPC and cannot catch issues that only surface in the real WebView.

## Platform support

| OS      | Supported | Notes                                                              |
| ------- | --------- | ------------------------------------------------------------------ |
| Linux   | yes       | Uses `tauri-driver` + WebKitGTK                                    |
| Windows | yes       | Attaches `msedgedriver` to WebView2 through an E2E-only CDP port   |
| macOS   | separate  | Appium Mac2/XCTest pilot below; `tauri-driver` has no WKWebView driver. |

## One-time setup

```bash
# Linux only: tauri-driver (installs to ~/.cargo/bin/)
cargo install tauri-driver --locked

# Linux only: WebKitWebDriver
# (Ubuntu 26.04+ / Debian 13+: webkitgtk-webdriver; older: webkit2gtk-driver)
sudo apt-get install -y webkitgtk-webdriver || sudo apt-get install -y webkit2gtk-driver

# Windows only: download msedgedriver matching the installed WebView2 runtime
# and set TAURI_NATIVE_DRIVER to its full path.
```

## Running locally

```bash
# 1. Build the Tauri debug binary with the frontend + e2e hooks embedded
VITE_E2E_HOOKS=1 bun run tauri build --debug --no-bundle --features e2e-hooks

# 2. Run the smoke suite
bun run test:e2e:tauri
```

Linux tests that assert native window state need a window manager, not only an
X server. Tiling compositors can ignore maximize requests for grouped Xwayland
clients. Use an isolated display for reproducible maximize/restore acceptance:

```bash
# Debian/Ubuntu prerequisites: xvfb openbox x11-utils xclip dbus-daemon
env -u WAYLAND_DISPLAY GDK_BACKEND=x11 xvfb-run -a --server-args="-screen 0 1280x1024x24" \
  dbus-run-session -- bash e2e-tauri/with-window-manager.sh bun run test:e2e:tauri
```

The wrapper waits for the owned manager to advertise readiness and retires it
after the test command exits. `dbus-run-session` supplies an isolated session bus
and terminates it after the wrapper exits; the suite does not depend on a desktop
session already being active. See the [D-Bus testing guidance](https://dbus.freedesktop.org/doc/dbus-run-session.1.html).
`GDK_BACKEND=x11` ensures GTK uses that X display even when the parent shell
has a Wayland session. Unset the inherited Wayland socket too, so clipboard
reads cannot escape the isolated X server. Run it under `xvfb-run`, not on your
working desktop.
CI uses the same fixture; unsupported compositor behavior must not weaken native
state assertions or be inferred merely from a failed assertion.

Build through the Tauri CLI, **not** `cargo build`. A bare cargo debug build
omits the `tauri/custom-protocol` feature, so the binary serves `build.devUrl`
(localhost:1420) and the suite silently depends on a Vite dev server running
alongside it. `--debug` embeds the frontend, so the suite exercises the shipped
asset path with no dev server in the loop. The suite's test hooks have one
gate per layer, and a hook build sets both (#884):

- Frontend: `VITE_E2E_HOOKS=1` at build time (`src/lib/api/e2e-hooks.ts`).
  Without it every spec fails with "dev e2e hooks never became ready". A Vite
  dev server does not enable hooks either; `import.meta.env.DEV` is not a gate.
  Probes live in `src/test-support/` and load only through `loadE2EHooks()`;
  a build without the flag fails if it bundles `src/test-support/`, and
  `bun run check:bundle` also fails on hook markers in the emitted scripts.
- Rust: the `e2e-hooks` Cargo feature. It honours test-only environment
  overrides such as `TAURI_EXPLORER_E2E_PLUGIN_JOB_TIMEOUT_MS`; without it
  `external-job-timeout.spec.ts` waits for the ten-minute production timeout.
  The GitHub services read `TAURI_EXPLORER_E2E_GITHUB_API` (API base URL),
  `TAURI_EXPLORER_E2E_GH` (the `gh` executable), `TAURI_EXPLORER_E2E_AVATAR_BASE`
  (both avatar hosts) and `TAURI_EXPLORER_E2E_CACHE_ROOT` (avatar cache root),
  so a run can serve PR badges and avatars from a loopback stub
  (`explorer-platform/src/service_endpoints.rs`, #2097).

`TAURI_EXPLORER_REPORT_URL` is not a test hook: release builds honour it for
the alpha smoke's controlled relay, but only for `https://` or loopback
`http://` URLs (see SECURITY.md).

Windows additionally builds with `--features e2e-webview2-attach`, sets
`VITE_E2E_NO_WARM_PRIME=1`, and runs with `TAURI_NATIVE_DRIVER` pointing to a
driver that matches the WebView2 runtime. That Cargo feature is intentionally
absent from release builds: it is the only path that exposes a CDP port.

When isolating Linux runs with XDG variables, keep `XDG_DATA_HOME` on the same
filesystem as the file-operation fixtures (which live under the user's home).
A profile under a tmpfs `/tmp` forces Freedesktop trash to look for a separate
filesystem-root trash directory, which may be unwritable. Use a disposable
profile under the home filesystem; never repurpose `HOME` to redirect tests.
The suites currently share persisted settings when they share one profile, so
use a fresh profile when qualifying a scenario that requires default settings.

`clipboard-image-progress.spec.ts` copies a three-megapixel PNG through an
external X11 `xclip` owner or Windows PowerShell/WinForms helper, then uses both
Explorer Paste paths and previews the actual output in all three views. Linux
runs require the private display/session/profile above; Windows automation is
restricted to a disposable hosted CI desktop. The WDIO runner defaults
`TAURI_EXPLORER_E2E_CLIPBOARD_IMAGE_DELAY_MS` to 2000 so a hook build can retain
accepted image work for its progress screenshot. Only hook builds honor that
bounded delay; the subsequent clipboard read, encoding and filesystem write
use the real platform backend. This proves pending presentation and final
output, not a measured percentage or encoding throughput.

## CI

See `.github/workflows/e2e-tauri.yml`. Runs on `pull_request` and `push` to
`dev`/`main` against both `ubuntu-latest` and `windows-latest`.
`docs/lessons/457-windows-tauri-smoke-hang.md` records why the Windows harness
must use the programmatic CDP attach path.

The separate `.github/workflows/macos-native-ui.yml` pilots native WKWebView
outcome testing through Appium Mac2 and XCTest on a hosted Mac. It builds a
production `.app`, launches it into a unique fixture directory, verifies that
the child listing appears in the native accessibility tree, clicks the app's
Up control, and verifies the parent listing replaces it. It retains source
snapshots, a screenshot and a provenance report in
`qualification-results/macos-native-ui/`. This route requires Xcode Helper
Accessibility permission; CI grants it only on its disposable runner. To run
the qualifier, dispatch that workflow on the branch to qualify. Interactive
input is admitted only on a disposable GitHub-hosted runner, never a developer's
active desktop. Appium 3.8.0 and Mac2 4.2.0 are pinned and recorded in the report.

The same production bundle also runs `macos-pdf-preview.ts`: real PDF page
pixels, centered magnification, trusted native panning, fullscreen, narrow
right/top/bottom docks at application zoom 150%, corrupt-file handling and an
image/PDF replacement. `macos-display.swift` measures the display's points and
physical pixels; `pdf_screenshot.py` uses Pillow 12.3.0 to measure the fixture's
solid color landmarks inside the native accessibility viewport. These checks
use no DOM evaluation or synthetic acceptance screenshots. The uploaded report
retains the source/binary identity, geometry, fixture hash and each actual image.
Production worker cleanup is not independently measured by this AX-only route.

## macOS visual capture (on demand)

Linux CI cannot show how the macOS material looks in real WKWebView with
`NSVisualEffectView` vibrancy. `.github/workflows/macos-visual-capture.yml`
builds the production `.app` from any ref on a GitHub-hosted Mac and captures
it:

```bash
gh workflow run macos-visual-capture.yml -f ref=<branch-or-sha>
# optional: only some scenarios (ids, or the presets matrix / extras)
gh workflow run macos-visual-capture.yml -f ref=<branch> -f scenarios=matrix
gh workflow run macos-visual-capture.yml -f ref=<branch> -f scenarios=islands-vibrancy-dark,settings-translucency
gh run download <run-id> -n macos-visual-capture -D <dir>
```

The app comes from `ref`; the tooling (`macos-visual-capture.ts`, its Swift and
Python helpers) always comes from the workflow's own commit, so refs that
predate it, or lack newer settings, still capture. The driver sets a
high-contrast wallpaper, then for each scenario seeds `settings.json` (theme,
layout, Translucency, integrated title bar,
`translucencyOpacity`) before launching through Appium Mac2. The `matrix`
preset covers every layout (Floating Islands, default) x Translucency
(on, off; the pre-#1757 Window Vibrancy + Native Blur keys are seeded too, so
older refs capture their material) x theme (dark, light) cell; the `extras` are
islands at `translucencyOpacity` 20 and 100, the Settings dialog filtered to
the material rows, and islands with the native title bar. Each still is saved three ways:
`screencapture -R` (the screen under the window: judge vibrancy here),
`screencapture -l` (window only; the WindowServer does not composite the
behind-window material into it, so it looks opaque) and XCTest's screenshot
cropped to the window. The matrix cells also record four actions (Cmd+T ×3; Ctrl+Tab/Ctrl+Shift+Tab/
Cmd+Shift+]/clicks; close the middle tab with Cmd+W; crowd to 12 tabs then
close five). ffmpeg extracts every frame cropped to the title/tab strip, and
Pillow builds an overview sheet per action plus one sheet of consecutive frames
per burst of motion. Each still also gets `inspect/` crops at 4x
nearest-neighbour (the active tab and its feet, the island/strip top corners,
the traffic lights and window controls) so single-pixel defects can be judged
without opening full frames. The artifact's `README.txt` lists every file;
`report.json` records blank-image checks, input times and notes.

The hosted macOS 26 image ships with Reduce Transparency and Reduce Motion on,
which make every material opaque and suppress animations (the page sees
`prefers-reduced-transparency` / `prefers-reduced-motion`); the workflow turns
both off and `report.json` records what macOS reports. The VM's display is
1024x768 at 1x with a paravirtualized GPU, so the window fills the screen and
pixel density is half a Retina Mac's.

It is evidence only: it never gates anything and must stay out of required
checks. The app bundle is cached by source tree, so re-running a ref skips the
build. Screen Recording and Accessibility permission are granted only on the
disposable runner; the driver refuses to run anywhere else.

## Session-loss failure evidence (`diagnostics/`)

Failure-evidence diagnostics live in `e2e-tauri/diagnostics/`. Modules
promoted when their flake issue closed (#710, #781) are permanent; new
investigation-only ones name their open issue with a `Retire-when: #NNN closed`
line (see CONTRIBUTING.md). `artifact.ts` is the shared best-effort writer: it
digests untrusted labels into file names (ADR 0021) and never lets a failed
write replace the error being documented. `process-timeline.ts` is the
process-only `/proc` sampler shared by the fresh-window and warm-claim records
(#781); `window-transfer.ts` retains per-window evidence for transfer and
clipboard failures (#710).

Launch, selection and first lookup of a fresh child are all sampled:
`monitorFreshWindowOpen` and a failed `switchToFreshWindow` keep the requested
label and a process timeline even when no page was ever selected. On success,
`switchToFreshWindow` records one atomic renderer sample (label, hook readiness,
`.file-list` count, status path, URL, ready/visibility state) plus a `/proc` scan
of the application, its WebKit auxiliary processes and the drivers, every time a
fresh child window is selected. `waitForFreshWindowElement` replays that record
with a bounded, rolling, timestamped `/proc` timeline while the first element lookup is
pending — by the time it fails, the WebDriver session may already be invalid,
so the sampler never issues another driver command. The newest selection-time
`WebKitWebProcess` is retained as the fresh child's inferred renderer identity
using both PID and process start time; the artifact reports the first process
sample where that identity is absent. Records land in
`e2e-tauri/logs/fresh-window/` (override with
`TAURI_NATIVE_DIAGNOSTICS_DIR`), and `tauri-driver`'s output — which
`WebKitWebDriver` inherits — is teed to `e2e-tauri/logs/tauri-driver.log`. CI
uploads both with the WDIO logs.
First-seen and first-missing renderer times remain in bounded identity summaries
even when old raw samples roll out; the artifact reports omitted observations
if its 256-identity cap is reached.

A renderer that first disappears before the driver timeout supports renderer
death; one that survives until session deletion points at the driver/session
path instead. See
`docs/lessons/703-native-webdriver-session-loss.md`.

`warm-window-lifetime.spec.ts` also starts a process-only timeline immediately
before closing the source of an abandoned warm claim. If claim expiry or a
WebDriver handle poll fails, `e2e-tauri/logs/warm-claim/` retains the exact
claimed label and handles, all pre-close `WebKitWebProcess` PID/start-time
identities, source-close and handle-retirement milestones, their first observed
disappearance times, and the final process
sample. It does not issue another WebDriver command after failure. Compare it
with `tauri-driver.log`; a disappearing process is not by itself proof that it
belonged to the claimed WebView (#781).


## Adding specs

Specs live in `specs/`. Keep this suite **small** — it's slow (full Tauri build per run) and has more platform-specific flake than the browser Playwright suite. Only add tests here that genuinely need the real binary (native shortcuts, WebView-specific rendering, IPC contract). Prefer Playwright for everything else.


`warm-window-lifetime.spec.ts` verifies real warm reuse, acknowledged navigation,
fresh fallback after rejected activation, and retirement after a claimer closes
without dispatching. Its abandoned-claim case exercises the production 30-second
lease expiry; retain that native outcome instead of replacing it with a browser
mock or shortened test-only timeout.


`git-watch-window-lifetime.spec.ts` acquires a raw acknowledged Git lease in a
child without a frontend cleanup owner, destroys that native window, and checks
the worker's reclamation diagnostic for the unique repository while the main
window remains functional. It needs the default app Info logging. Rust service
and mock-window tests separately cover observer drops, shared coverage, recycled
labels, queued acquisition and registration racing destruction. This is native
window destruction coverage, not renderer-crash recovery or OS watch-FD drainage.


`git-watch-renderer-crash.spec.ts` is Linux-only. It matches the exact application
executable and isolated `XDG_CONFIG_HOME`, kills only that process's descendant
WebKit renderers, then checks repository-qualified worker reclamation while the
native process stays alive. The blank phase issues no DOM or WebDriver commands.
WebKitWebDriver deletes its automation session when the renderer crashes, so this
spec cannot assert recovery of the same application. The normal reload scenario
in `git-watch-window-lifetime.spec.ts` separately exercises renewed ownership and
real mutation delivery; it must not be presented as crash-recovery acceptance.

## Linux renderer-recovery acceptance

This opt-in acceptance harness is the controlled test for renderer recovery. It
requires Python 3.9+ and Linux pidfd support, so renderer signals use pinned process
handles instead of reusable numeric PIDs. Build
the debug binary with the test feature and embedded hooks:

```bash
VITE_E2E_HOOKS=1 bun run tauri build --debug --no-bundle --features e2e-hooks,e2e-renderer-recovery
```

Run it under the existing isolated Xvfb/openbox wrapper:

```bash
GDK_BACKEND=x11 xvfb-run -a --server-args="-screen 0 1280x1024x24" \
  dbus-run-session -- bash e2e-tauri/with-window-manager.sh bun run test:e2e:recovery
```

The runner retains one native GTK WebView and one application PID while it drives
two actual WebKit renderer `SIGKILL` cycles. WebDriver cannot perform this check:
its session dies with the renderer. The controller never reloads the view; it
waits for the application's own `Renderer(recovery) … decision=reload` line and
verifies that the fresh JavaScript realm is the committed document with
`rendererRecovery=1` (#1138). After both cycles it ends the renderer through
`webkit_web_view_terminate_web_process` and requires the application's
`decision=none cause=terminated-by-api` line and no further reload. Acceptance requires fresh
repository-qualified Git leases, rejection of old-generation acquisition, and
preservation of the new lease after a stale release. A real watcher receipt must
contain the exact marker path and a backend observation time at or after the
filesystem write began; the expected repository listing verifies navigation.

Each run uses isolated runtime directories and writes the protocol state, native
application log, and final recovery screenshot there (the runner copies the
screenshot into the branch's evidence path on success). It is the acceptance
path for the shipped Linux crash recovery, not a Windows or macOS one.

## Native shared file-history acceptance

`file-history-lifetime.spec.ts` runs on Linux when `TAURI_E2E_HISTORY_GATE_DIR`
is set. It uses the same `e2e-renderer-recovery` build above, an isolated
`XDG_CONFIG_HOME`, and a writable, empty gate directory shared by the runner
and application. For example, with the isolated XDG profile already configured:

```bash
history_gate_dir=$(mktemp -d)
TAURI_E2E_HISTORY_GATE_DIR="$history_gate_dir" \
  GDK_BACKEND=x11 xvfb-run -a --server-args="-screen 0 1280x1024x24" \
  dbus-run-session -- bash e2e-tauri/with-window-manager.sh bun run test:e2e:tauri \
  --spec e2e-tauri/specs/file-history-lifetime.spec.ts
```

The runner records real precreated rename effects through the production history
port. A native gate pauses only after the history reservation is admitted and
before the actual filesystem inverse. External tokened release lets the test
close the invoking window while the accepted task remains held. Exact file
contents and passive peer history summaries establish the outcome. This isolates
inverse ownership; it does not establish forward mutation/history atomicity or
native-process crash recovery. The barrier and DOM probes are absent from normal
builds. A gate timeout fails the test instead of proceeding with an unobserved
filesystem operation.

`file-forward-history.spec.ts` uses the same opt-in build and gate directory.
It performs real pane renames: native Undo is visible while renderer result
publication is held, one Undo consumes that entry without a duplicate, and a
successful exact same-name rename preserves an existing Redo. A forward gate
(`next-forward.arm`, matched to its fixture parent) also admits a child rename
before native window destruction; external release then verifies exact committed
bytes and the survivor's actual listing. The child's local history intentionally
retires, so this is accepted forward-work lifetime coverage, not shared local
Undo persistence or recovery after native-process termination.


The `file-forward-history` acceptance suite additionally gates a complete
multi-file trash intent, destroys the native child before releasing it, and
checks both actual removals and the surviving main-window listing. Its paired
`native-delete-batch-before.png` / `native-delete-batch-after.png` screenshots
show that exact listing transition. It retains the local-owner retirement
policy; this is not evidence of process durability or transferable child Undo.

`file-recovery.spec.ts` requires both the `e2e-renderer-recovery` and
`durable-recovery` build features and
`VITE_E2E_HOOKS=1`. Run it with an isolated XDG profile and a fresh, existing
`TAURI_E2E_FILE_RECOVERY_DIR` directory, then select it using
`bun run test:e2e:tauri --spec e2e-tauri/specs/file-recovery.spec.ts` under the
Xvfb/window-manager wrapper above. Keep warm-window priming disabled in that
profile's settings. The test-only setup creates `replacement/` exclusively;
reusing the fixture fails rather than replacing prior evidence. Ordinary builds
contain neither the seed nor channel receipts.

The seed uses the real Coordinator, ownership reservation and replacement
executor to publish a copied file while retaining its original, then drops its
owner. The suite clicks Inspect/Restore in the actual dialog and reads both
payloads from disk. Raw probe subscriptions deliberately omit frontend cleanup.
Native registration IDs (not reusable JavaScript callback IDs) associate channel
send/drop receipts in `channels.jsonl` with exact window/session/token requests.
Two reloads and direct native child destruction must release those channels;
fresh subscriptions must receive the generation advanced by real inspection.
This suite does not establish renderer-crash cleanup, interrupted registration,
power-loss durability or other platforms.

The suite also creates a separate overwrite through the production ordered copy
session. It selects the newly journaled operation by its returned
ID, cycles actual Explorer Undo/Redo twice with recovery Inspect between every
effect, then restores through the dialog. It checks original, source and privately
retained copied bytes and the native completion toasts. The probe forces overwrite and bypasses clipboard/conflict
UI; it does not qualify those interactions. `native-production-copy-restored.png`
records the restored native result. The earlier fixture case additionally renames
its restored target and back through Explorer, verifying refreshed listing names.

The companion `test:e2e:recovery` retained-WebView runner also seeds that fixture.
It requires two externally killed renderers, observes each native recovery Channel
drop before reloading the retained WebView, rejects old-session requests, and
checks new durable-generation callbacks afterward. Its external verifier reads
both surviving payloads and the ordered native channel receipts. The final image
is `native-recovery-channel-crash.png`; logs establish cleanup, while the image
establishes post-crash navigation and selection. In-flight initial subscription
and action interruption at real IPC boundaries remain separate acceptance work.


For replacement command waiter-loss acceptance, also set
`TAURI_E2E_HISTORY_GATE_DIR` to a fresh existing directory in the isolated fixture.
The fifth recovery case arms the native history admission barrier for a child-local
overwrite Undo, destroys that child, confirms its raw Channel dropped, then releases
work externally. The surviving renderer must receive the exact operation's newer
recovery generation and show the restored 24-byte listing; target/source/private
copy bytes are checked directly. Its own Undo/Redo IDs must remain unchanged and
busy must clear: child-local history is deliberately retired, not transferred.
The case also inspects the retained operation after completion. Without the gate
directory this case is skipped. `native-production-copy-redone.png` shows the normal
Redo toast; `native-replacement-detached-undo.png` shows the refreshed surviving
listing. This does not prove power loss or same-label renderer reactivation.


The sixth and seventh recovery cases exercise the production ordered copy session
through `copyFiles` and the actual conflict dialog. A mixed ordinary/replacement
selection is undone/redone twice after its original sources are removed. A separate
prefix/conflict/suffix selection clicks Cancel, verifies only the prefix was copied,
and removes that prefix with one Undo. Both assert real filesystem bytes, with
`native-ordered-copy-redone.png` and `native-ordered-copy-cancelled.png` recording the
visible results. These cases qualify Linux session/UI integration; browser tests
separately cover clipboard selection across Details, List and Tiles.

The ungated `session-cancellation.spec.ts` cancels one production copy session
and one production move session while each backend is paused on a real
destination conflict. Both must settle as cancelled with an unstarted item,
retain the source and byte-exact existing destination, and leave the native
Undo/Redo summary unchanged. Each case then removes the conflict and completes
the same overlapping request, proving admission was released through rendered
listing plus native Undo/Redo outcomes. The Rust phase matrix separately parks
every shared orchestration boundary. Smoke executes these binary cases on Linux
and Windows.


`file-move-recovery.spec.ts` additionally checks Linux native move admission through
in-app cut/paste and two actual Undo/Redo cycles, asserting both source disappearance
and destination bytes in each direction. Its existing cross-filesystem case still
asserts retained readable source data and no unsafe inverse after source cleanup
failure. `native-admitted-move-redone.png` records the successful final Redo. The
Xvfb run may report an unavailable host clipboard provider; these operations use
the application's clipboard and do not qualify platform clipboard integration.

### Durable recovery release policy

Ordinary release builds leave `durable-recovery` disabled (ADR 0020). Staged
overwrite copies retain their previous replacement behavior and exact Linux
publication receipts; they do not retain the displaced original for durable
Undo. Existing journal discovery and explicit recovery stay available.

The recovery-copy acceptance build must explicitly opt in:

```sh
VITE_E2E_HOOKS=1 bun run tauri build --debug --no-bundle --features e2e-hooks,e2e-renderer-recovery,durable-recovery
```

Keep ordinary native smoke builds without `durable-recovery` so the default
shipping path is also exercised. `e2e-renderer-recovery` does not imply the feature.
## Extended native qualification soak

The hours-long qualification suite is deliberately opt-in and is not selected
by `test:e2e:tauri` or the pull-request smoke workflow. Start from a clean
worktree and build through the qualification wrapper so the source commit and
profile are tied to the exact binary hash in `qualification-results/native-build.json`:

```bash
bun run build:native:qualification
SOAK_DURATION_MS=14400000 \
SOAK_SEED=release-linux-four-hour \
SOAK_EXPECTED_DISPLAY_SCALE=1 \
bun run test:e2e:tauri:soak
```

Set the expected scale to the measured display scale for the runner. A
committed historical build manifest must use a suffixed filename such as
`native-build-817-pinned.json`: the unsuffixed path is the runner's live default
and must be regenerated for each new qualification build.

Run Linux qualification with fresh, isolated `XDG_CONFIG_HOME`,
`XDG_DATA_HOME`, `XDG_CACHE_HOME` and `XDG_STATE_HOME` directories. The soak
asserts the status-bar path; a saved `showStatusBar: false` setting in the
operator's regular profile makes it fail even when navigation succeeds. Keep
the same isolated profile for the entire run so warm and fresh windows share
their application state.

Omit `SOAK_MAX_CYCLES` to run for the full duration. A bounded harness check can
set `SOAK_MAX_CYCLES=1`; that still launches the real application and exercises
every scenario once. The deterministic seed rotates scenario/interruption order
and is written into the report so a failing order can be replayed.
For diagnosis only, `SOAK_DIAGNOSTIC_SCENARIO=window-workspace` with
`SOAK_MAX_CYCLES` runs one scenario repeatedly. The four-hour release gate always
requires all scenarios and does not accept this bounded diagnostic mode.
For the window-workspace diagnostic, `SOAK_DIAGNOSTIC_WINDOW_MODE=warm` or
`fresh` isolates one creation path; without it, cycles alternate between both.
`SOAK_DIAGNOSTIC_MAIN_ONLY=1` additionally requires `fresh` and drives native
creation, visibility and close through the main-page probe without switching
WebDriver into child pages. It waits for the child's native close-owner
registration, test-hook, initial listing and paint receipt through shared
app-origin storage before native close. It is
only a page-lifecycle discriminator, not
complete child-window usability evidence or a four-hour qualification pass.

Reports are written under `qualification-results/` and contain the exact commit,
verified build profile and binary SHA-256/size/mtime, OS/release/architecture,
WebView user agent, display scale, configuration, RSS baseline/final/peak,
scenario-duration p50/p95, and every scenario result. A failed assertion takes a
screenshot named with the seed-derived safe component, cycle, and scenario,
records it in the JSON report, and fails the command.
WebDriverIO's per-command worker log is in `qualification-results/wdio-<seed
component>/`; inspect it alongside the seed's `*-webdriver.log` when diagnosing
a session failure. Each run clears that worker-log directory before starting,
and failed reports link it as an artifact. The soak config enables file logging
because otherwise WebDriverIO retains unique log messages in memory throughout
a long run.
The required expected-display-scale value makes a DPI qualification leg fail
instead of silently running at the wrong native runner scale.

The report retains `SOAK_SEED` exactly for replay and ordering. Artifact names
use a bounded readable form plus a hash, and the runner rejects any resolved
report, log, or screenshot directory outside `qualification-results/`.

This runner supports Linux/WebKitGTK and Windows/WebView2. It makes no macOS UI
claim because WKWebView has no supported tauri-driver backend. The real macOS
process gate in `.github/workflows/macos-smoke.yml` builds with
`NATIVE_QUALIFICATION_PROFILE=release NATIVE_QUALIFICATION_E2E_HOOKS=0` and runs
30 foreground-only samples (`MAC_STARTUP_WARM_MEASURE=0`) followed by 30 separate
warm-probe samples (`MAC_STARTUP_WARM_MEASURE=1`). Both scenarios verify the same
binary hash, check post-startup survival, and upload reports/logs under
`qualification-results/macos-startup/{foreground,warm-probe}/`. The qualifier
enables release stdout logs explicitly and removes the native warm-probe variable
for foreground-only runs. These are fresh processes with uncontrolled OS caches;
native readiness timing does not establish a presented frame, first input or the
Dock half-bounce target.

## Move retirement acceptance (Linux, opt-in)

`specs/move-retirement.spec.ts` invokes production moves and uses the native
recovery dialog to discard retained files/directories. It verifies both private
roots disappear, destination bytes survive, storage counters decrease, and an
externally changed destination preserves both recovery copies after Reclaim space.
It requires `VITE_E2E_HOOKS=1` frontend assets and `durable-recovery` in a
custom-protocol native build. `e2e-renderer-recovery` is not needed unless also
running the seeded replacement/channel tests.

Set `TAURI_E2E_MOVE_SOURCE_DIR` and `TAURI_E2E_MOVE_TARGET_DIR` to existing scratch
parents on **different mounted filesystems**. The test checks their device IDs
and creates exclusive children; it never overwrites an existing fixture. Use an
isolated application profile (`XDG_CONFIG_HOME`, `XDG_DATA_HOME`,
`XDG_CACHE_HOME`, `XDG_STATE_HOME`) and run:

```sh
bunx wdio run e2e-tauri/wdio.conf.ts --spec e2e-tauri/specs/move-retirement.spec.ts
```

On Arch, select the WebKitWebDriver matching the application's WebKitGTK ABI
with `TAURI_NATIVE_DRIVER`. Captures go to
`screenshots/feat/durable-move-retirement/`. Retain the profile and fixture
parents alongside the log when collecting evidence, then remove the isolated
fixtures only after the native application has exited. The changed-destination
case deliberately leaves recoverable data in that profile.

The real missing-volume contract is an ignored Rust test because it requires
Linux user/mount namespaces and `mount`/`umount`. Run it from the repository root:

```sh
EXPLORER_MOUNT_TEST_PARENT_NS="$(readlink /proc/self/ns/mnt)" \
  unshare --user --map-root-user --mount --propagation private \
  cargo test --manifest-path src-tauri/Cargo.toml --lib \
    --features durable-recovery \
    unmounted_endpoint_preserves_both_roots_until_same_volume_returns \
    -- --ignored --nocapture
```

The test creates its own tmpfs and bind mount, removes the public mount after a
real cross-volume overwrite, and checks refusal plus preserved bytes through a
separate backing mount. Reattaching the same volume restores explicit discard.
It tests source and destination volume disappearance separately. All mounts live
only in the new private namespace; it refuses to run in the caller's namespace.
It does not model physical device failure, power loss or kernel I/O errors.

`bind_mounted_endpoints_on_one_device_are_refused_before_any_record` runs the
same way. It bind-mounts a directory of one filesystem, proves `rename(2)`
between the mounts fails with `EXDEV` although both share `st_dev`, and checks
that a durable move between them is refused before any record, artifact root
or effect exists (#760).
`mount_point_endpoints_are_refused_before_any_record` bind-mounts over a source
and over an existing destination, which keep their parent's device, and checks
that the move is refused before any record instead of meeting `EBUSY` after
journaling. `a_payload_that_crosses_into_another_mount_is_refused_before_any_record`
mounts a tmpfs inside a payload the move would retain, whose discard could never
traverse it, and checks the same refusal.

The shared tree removal (#875) has one bind-mount test per caller, all named
for what they never do: `a_bind_mount_inside_the_tree_is_never_entered`
(the primitive, under both mount-evidence policies and for a mounted file),
`deletion_never_descends_into_a_mount_inside_the_selection` (permanent delete),
`replacement_retirement_never_descends_into_a_mount_inside_its_root` and
`move_cleanup_never_descends_into_a_mount_inside_its_payload`. Each bind-mounts
a directory of the same filesystem, so only mount identity reveals it, and
checks the refusal plus every byte the mount exposes.
`a_mount_appearing_between_admission_and_entry_is_never_entered` bind-mounts a
directory onto itself after the walk observed it, which keeps its device and
inode, and checks that the walk never enters it. Run them with the command
above, replacing the test name with the filter `mount_inside` (which also
selects the two older move-retirement mount tests) and then `never_entered`.


## Native video playback (#970)

`specs/video-preview.spec.ts` covers six actual Linux decoder/transport outcomes:
play/pause and decoded red-to-blue seeking, focused controls/fullscreen, three
docks at 150% app zoom, selection/hide/revision retirement, invalid-container
failure, and an encoded file above 1 GiB. The large-file case measures startup,
distant seeking, over ten seconds of playback, a thirty-second paused soak,
transport reads and combined application/WebKit RSS against a 256 MiB growth
budget. `specs/video-preview-lifecycle.spec.ts` adds three outcomes: invalid
container cleanup, List/Tiles decoded selection and seeking, and actual Ctrl+N
activation followed by destruction of a playing native window. Retirement checks
include HTTP 404 for old capabilities, native counters and actual source handles.

Both specs opt in only on Linux with `TAURI_NATIVE_VIDEO_PROFILE`. Build with:

```sh
VITE_E2E_HOOKS=1 bun run tauri build --debug --no-bundle --features e2e-hooks
```

Generate silent VP8 WebM fixtures on the same filesystem as the qualification
fixtures, outside a live Vite watch root. The generator requires FFmpeg with
`libvpx`, writes fully allocated encoded packets above 1 GiB, and records hashes
and metadata; sparse padding does not qualify decoder performance.

```sh
python3 e2e-tauri/fixtures/video/generate-native-video.py "$TAURI_NATIVE_VIDEO_FIXTURES"
```

Use a fresh profile outside the watched worktree and a private Xvfb display with
Openbox, isolated D-Bus, `GDK_BACKEND=x11`, and no `WAYLAND_DISPLAY`. Set:

- `TAURI_NATIVE_VIDEO_PROFILE`: absolute private profile directory.
- `TAURI_NATIVE_VIDEO_FIXTURES`: absolute generated fixture directory.
- `TAURI_NATIVE_VIDEO_ARTIFACT_DIR`: absolute directory for JSON measurements.
- `XDG_CONFIG_HOME`: `$TAURI_NATIVE_VIDEO_PROFILE/config`; also isolate the XDG
  data, cache, state and runtime directories, plus `TMPDIR`.
- `TAURI_NATIVE_DRIVER_PORT` and `TAURI_NATIVE_BACKEND_PORT`: distinct owned ports.

The normal native driver dependencies plus `ffmpeg`, `ffprobe` and `xprop` are
required for decoded-pixel and process/resource checks. Verify the actual app,
WebKit helpers and driver inherited the private environment before qualification.
Run each spec in that private session with a fresh profile:

```sh
bunx wdio run e2e-tauri/wdio.conf.ts --spec e2e-tauri/specs/video-preview.spec.ts
bunx wdio run e2e-tauri/wdio.conf.ts --spec e2e-tauri/specs/video-preview-lifecycle.spec.ts
```

Keep warming enabled: the lifecycle test checks that a parked owner admits no
video lease before real activation. Captures, raw counters, buffered intervals
and owned-process RSS samples accompany outcomes. The lifecycle captures go to
`screenshots/feat/970-ability-to-watch-videos-in-the-preview-pane/`; preserve
existing proof before a rerun. Confirm the private processes and ports are gone
afterwards. Never run these interactions against the active desktop. These
fixtures qualify Linux VP8 WebM decoding; other codecs and platforms need their
own native qualification.
