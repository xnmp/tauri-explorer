# ADR 0032: Native GPUI shell alongside the Tauri shell

Status: Accepted 2026-12-23. The GPUI shell is the released app from v0.50.0 (#2281); see "Release" below

Governs: `src-tauri/crates/explorer-gpui/`, `src-tauri/crates/explorer-platform/`,
`scripts/check-core-purity.mjs`

## Context

#2007 moved directory scanning, sorting, filtering and pane reconciliation
into the Tauri-free `explorer-core` crate (`DirArena`, `PaneModel`). That
already fixed large-folder latency and Rust-side memory on the Tauri shell, so
a native shell can no longer be justified by scan or sort speed. What remains
is the cost of the WebView itself:

- **Idle memory.** `docs/performance.md` (#1416) measures 528–533 MB PSS idle
  on Linux across the app, the shown web-content process, the parked
  `warm_pool` window and the network process. The web processes alone are
  ~330 MB of that.
- **Three-engine maintenance tax.** WebKitGTK, WKWebView and WebView2 diverge
  in drag and drop, compositing, focus and crash behaviour. Recent examples:
  WebKitGTK 2.54.4 silently broke HTML5 `file://` drag (#2020); WebKitGTK
  2.46 dropped `COMPOSITING_MODE` and left stale paints; renderer-loss
  recovery (`renderer_owner/`) and `warm_pool.rs` exist only to hide WebView
  start and crash costs.
- **Startup.** A new window needs a pre-warmed web process to open quickly.

## Decision

1. Build a native shell, `explorer-gpui`, on GPUI through `gpui-kit` 0.12
   (`gpui-pre` 0.3.15, `gpui-component`, `gpui-base`; all Apache-2.0). Zed's
   editor, terminal and UI crates are GPL and are not used. It reads
   `explorer-core` in process: no IPC, no wire serialization, `PaneModel`
   rows are borrowed straight into the renderer.
2. Shared backend services move into `explorer-platform`, a crate with no
   `tauri`, `wry`, `tao`, `gtk`, `webkit2gtk`, `webview2-com` or `gpui`
   dependency (enforced by `scripts/check-core-purity.mjs`). Both shells call
   the same implementations; nothing in `files/recovery/`, `git2` status, the
   plugin registry or the three SQLite stores is rewritten.
3. `explorer-gpui` is its **own Cargo workspace** (`exclude`d from
   `src-tauri/Cargo.toml`) until it replaces the Tauri shell. GPUI's
   dependency graph and upstream revision churn then cannot change the Tauri
   lockfile or break the `--workspace` clippy/test jobs that gate Tauri
   releases. It has its own CI job.
4. The Tauri shell remains the shipped product. It is not frozen until the
   Stage C product decisions (CSS themes → typed tokens, plugin SDK v4
   declarative toolbox, static native previews, marketing demo) are signed off
   by the maintainer.

### Go / no-go gates (from the migration plan, Stage B)

| Gate | Pass condition | Result |
|---|---|---|
| B.1 idle memory | GPUI idle PSS ≤ 1/3 of Tauri idle PSS on the same host | **Pass, narrowly:** 145–167 MB vs the 528–533 MB baseline (0.27–0.32×) |
| B.1 software GL | Starts or fails cleanly (no crash loop) without a GPU | **Pass:** renders correctly on lavapipe (software Vulkan), 179–191 MB PSS |
| B.3 text input | Rename / path input with selection, undo, clipboard, IME through MIT/Apache crates | `gpui-component` `Input` (Apache-2.0) |
| B.7 headless tests | Behavioural tests run headlessly in CI | **Pass:** 28 `#[gpui_kit::test]` workspace tests + 83 unit tests, no display needed; watcher and launcher behind seams so the deterministic scheduler never sees OS threads |

Gates B.2 (native drag out/in on four targets), B.4 (screen readers), B.5
(two upstream rev bumps), B.6 (vibrancy/Mica), B.8 (signed packaging and
updater) and B.9 (static preview stack) need hardware, time or accounts this
change does not have; they stay open and block Stage D6 (retiring Tauri), not
this spike.

### Maintenance budget

GPUI is pre-1.0. `gpui-kit` pins one upstream snapshot per release. Budget:
one rev bump per quarter, at most two engineer-days each; a bump that costs
more than that twice in a row reopens this ADR.

## Measurements

Host: Arch Linux, Hyprland (Wayland), NVIDIA GPU, 2026-12-05. GPUI shell:
`cargo build --release` of `explorer-gpui` at this ADR's commit, one window
1920×1080 on a headless Hyprland output (rendered, not visible), Details view
of a 44-entry folder, sampled after 15 s idle from `/proc/<pid>/smaps_rollup`.
Settings were isolated with `XDG_CONFIG_HOME`.

| Configuration | PSS | RSS | Threads |
|---|---|---|---|
| GPUI, NVIDIA Vulkan (four runs) | 145–167 MB | 334–364 MB | 64 |
| GPUI, lavapipe software Vulkan (`VK_DRIVER_FILES=…/lvp_icd.json`) | 179–191 MB | 354–366 MB | 109 |
| Tauri shell, idle baseline (`docs/performance.md`, #1416) | 528–533 MB | — | — |
| Tauri shell v0.37.3, the maintainer's running session (6 processes, two WebKit renderers; not idle-equivalent) | 755 MB | — | — |

Reading: the shell is a single process. Most of its PSS is the GPU driver and
font/atlas state, not the file model, so the margin under the 1/3 gate is
small (0.27–0.32× of the baseline). Profiling the GPU stack is the first
place to look before adding features. The Tauri reference was not re-measured
idle on this host because a second instance would join the maintainer's
running session; re-measure both shells together before the Stage C decision.

Not measured here: startup latency, input latency, large-folder scrolling
frame times, and memory growth under tab churn. Each needs a harness
comparable to `bun run perf:sweep` before it can count as evidence.

## Release (2026-12-23, #2281)

The maintainer accepted the switch with the open gates below as known gaps.

- One executable, built by `scripts/build-app.sh`, takes the WebView app's
  identity (`tauri-explorer`, `io.github.xnmp.tauri-explorer`), so installed
  copies update into it and keep their settings and bookmarks. Open tabs and
  saved workspaces lived in the WebView's storage and start afresh.
  Windows and macOS packages still come from `cargo tauri bundle`; Linux ones
  from `scripts/linux-packages.sh`, since Tauri's bundler always adds WebKitGTK.
- `gpui-platforms.yml` tests and packs it on all three systems on every dev
  push, and a release needs that run (`scripts/release-ci-gate.mjs`).
- Gate B.8 (signed packaging and updater) is closed: packages are signed as
  before and the app updates itself (`explorer_platform::self_update`).
- Still open: B.4 (screen readers) and IME input, which nobody has verified.
- The WebView shell stays in the tree, unreleased. It backs the browser demo,
  and its suites still guard the shared crates. Points 3 and 4 of the decision
  above describe the time before this switch; `explorer-gpui` keeps its own
  workspace, and from #2554 `explorer-core` and `explorer-platform` are members
  of it so their gating CI suites (`rust-suite (shared)`, `rust-platforms.yml`)
  run against `src-tauri/crates/explorer-gpui/Cargo.lock`, the lockfile the
  released app ships with. `src-tauri/Cargo.toml` stays a standalone
  single-package manifest for the unreleased WebView shell.

## Consequences

- Two shells exist during migration. Product behaviour is specified once, in
  `explorer-core` / `explorer-platform` tests and the parity ledger
  (`docs/gpui-parity-ledger.md`), not in either shell.
- User CSS themes, Svelte plugin UI and WebView previews have no GPUI
  equivalent until Stage C decisions are implemented; those surfaces are listed
  as gaps in the ledger rather than silently dropped.
