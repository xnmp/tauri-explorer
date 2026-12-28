# AGENTS.md

`CLAUDE.md` is a symlink to this file. Feature rules live in `CLAUDE.md` files next to the code they govern (`src/lib/components/`, `src/lib/state/`, `src/lib/domain/`, `src-tauri/`, `e2e/`, `e2e-tauri/`, `.github/workflows/`, …); read the one for the directory you are working in.

## Stack

**The released app is the native GPUI shell, `src-tauri/crates/explorer-gpui`** (ADR 0032; its `CLAUDE.md` and `README.md` hold its rules and commands). User-facing work goes there. Both shells share `explorer-core` and `explorer-platform`.

The WebView shell below is no longer released. It stays as the browser demo and reference: Tauri v2 (Rust) + Svelte 5 runes + TypeScript + Vite. Package manager: `bun`, never npm, yarn or pnpm.

- `src/lib/`:
  - `domain/`: pure logic, where business logic goes.
  - `state/`: rune stores.
  - `api/`: IPC wrappers. `mock-invoke.ts` fakes the backend outside Tauri.
  - `composables/`, `components/` and `themes/`.
- `src-tauri/src/`: the Rust backend. Every Tauri command is an `async fn`.
- `src/routes/+page.svelte` composes the layout and owns global shortcuts.

## Commands

| Task | Command |
| --- | --- |
| **App: run / test / lint** | in `src-tauri/crates/explorer-gpui`: `cargo run -- [FOLDER]` / `cargo nextest run [--test ui <suite>::]` (one process per test, which the UI suites need) / `cargo clippy --all-targets -- -D warnings` |
| **App: release build / Linux packages** | `scripts/build-app.sh` / `scripts/linux-packages.sh` |
| WebView dev (frontend / full) | `bun run dev` / `bun run start` |
| Type check / unit tests | `bun run check` / `bun run test` (one file: `bunx vitest run <file>`) |
| Browser E2E | `bun run test:e2e`; all view modes `ALL_VIEW_MODES=1 npx playwright test`; WebKit `WEBKIT=1 npx playwright test --project=webkit` (Arch: prefix `PLAYWRIGHT_SKIP_VALIDATE_HOST_REQUIREMENTS=true`) |
| Native E2E | `bun run test:e2e:tauri`. Build the binary with `VITE_E2E_HOOKS=1 bun run tauri build --debug --no-bundle --features e2e-hooks`: plain `cargo build` dials a dev server on :1420, and without both hook gates every spec times out (`e2e-tauri/README.md`) |
| Rust | `cd src-tauri && cargo test`. For `cfg(windows)` code, also `cargo xwin check --target x86_64-pc-windows-msvc --lib --tests` |
| Bundle budget | `bun run check:bundle`. Even internal refactors can push the main chunk over its cap (#1357), so unit tests do not prove this |
| Other suites | `test:perf`, `test:load` (`e2e-load/README.md`), `perf:sweep` (A/B against an old checkout by copying `e2e-sweep/` and comparing `taskMs` from concurrent runs), `bench:rust`, native soak (`e2e-tauri/README.md`) |

Port 1420 belongs to the main session. Agents use their own port and config. Check `df -h` before heavy builds, and delete your own target dirs, binaries and worktrees when done.

## Rules that bite

- Three view modes (Details, List, Tiles), dispatched by `FileList.svelte`. A display feature must land in all three.
- Refresh policy is split: WHEN is `refresh-manager`, WHETHER is `pane-watch`, HOW is `pane-refresh`. Don't add a fourth gate or a component-private refresh stack (#431, #432).
- State machines and caches go in importable modules with tests, never in component-local scope (#444).
- Investigation scaffolding carries `Retire-when: #NNN closed`. When you close that issue, delete or promote what it marks.
- **Fix by deleting or reusing, not by adding mechanisms.** Before fixing a bug or a review finding, ask whether a simpler design makes the failure impossible rather than handled: one owner instead of reconciliation, an existing shipped path instead of new code, or a rare case dropped from scope. If the finding is about a mechanism added earlier in the same change, question that mechanism first. Guards, retries, sequence numbers and flags have their own edge cases, so add them only when the failure is inherent (real OS concurrency, hostile input). Report net lines added for every fix.

## Docs

- `docs/code-map/` maps features to files. When you add or move a source file, update `map-folder.md` (and the `map-feature.md` cluster), then run `python3 docs/code-map/validate.py --coverage`; CI checks it. Merge conflicts there are usually both-append: take the union. For a small change you can name, just grep.
- Lessons: one file per issue, `docs/lessons/<issue>-<slug>.md`, written when you fix a bug. `docs/lessons_learnt.md` is a frozen archive: search it, never append to it. Search both before debugging.

## Workflow

- Work happens off `dev` on `feat/` `fix/` `refactor/` `docs/` `test/` `chore/` branches. Each branch name must match an open issue whose title contains its slug (a hook checks this). `gh issue-ext` handles blocking and sub-issues. Squash-merge back to dev; never edit dev directly.
- **Skip issues labelled `backlog`**: do not fix, comment on or close one, in any session, unless the owner asks for that issue by number. This holds even when your instructions say to work through every open issue.
- Issue bodies need a `## Screenshots` section with checkboxes. Files go in `screenshots/<branch>/`, and the merge hook checks they exist. Use "None required" only when there is no user-visible effect. Browser specs write evidence PNGs only under `CAPTURE_EVIDENCE=1`. `evidence/` holds committed PR proof: don't ignore it.
- The merge hook does not close issues: run `gh issue close N` yourself.
- Agent worktrees start from `main`. Branch from `origin/dev`, check `git merge-base`, and use relative paths only.
- In WSL, push after committing: the Windows side builds from the remote.
- Releases: in a `chore/release-vX.Y.Z` PR, add a dated `## vX.Y.Z — YYYY-MM-DD` entry to `CHANGELOG.md`, then run `bun run bump-version X.Y.Z` (never hand-edit versions). Once dev-push CI and GPUI platforms are green, merge a `dev` → `main` PR when `release-gate` passes. Minor versions are for large features; everything else is a patch.

## Verification

- **Vitest** (`tests/`) is the default home for a fix's regression test.
- **Browser Playwright** (`e2e/`) runs against the mock backend. It is blind to watcher, git and IPC timing, and it is circular for new backend features.
- **Native E2E** (`e2e-tauri/`) or a Rust temp-repo test is needed for anything involving races, watchers, git state or cache staleness.
- **Repro first:** the test fails for the reported reason before the fix and passes after it.
- **E2E tests assert outcomes**, not that something rendered.
- **High-risk changes** get an independent verifier that tries to falsify each claim. This covers concurrency, caching, perf claims and structural changes. Large diffs also get a subtractive review that asks what can be deleted.
- **CI selection** is described in `.github/workflows/CLAUDE.md`. Before ending a session that merged UI work, run `ALL_VIEW_MODES=1 npx playwright test`.
- **Timeouts:** suite-wide ~5 s timeouts under load are a known flake. Rerun the failing file alone before treating it as a regression.
