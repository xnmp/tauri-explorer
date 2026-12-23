# Contributing

Thanks for your interest! Bug reports, feature requests, and pull requests are all welcome.

## Reporting bugs

The fastest route is from inside the app: **Command Palette → "Report Issue"**. The form includes your OS and app version when you submit it, and can include images you select. The resulting GitHub issue and images are public; local logs are not attached automatically. If in-app submission fails, the app saves your draft and opens GitHub's issue form when possible. You can also [open an issue directly](https://github.com/xnmp/tauri-explorer/issues/new/choose).

## Development setup

The app is the GPUI crate, `src-tauri/crates/explorer-gpui` (its [README](src-tauri/crates/explorer-gpui/README.md) covers running and testing it). It needs [Rust](https://rustup.rs/) and the [build packages](INSTALL.md#building).

```bash
cd src-tauri/crates/explorer-gpui
cargo run -- [FOLDER]        # the app
cargo nextest run --test ui tabs::    # one suite; without arguments, all of them
```

The older WebView shell (`src/`, `src-tauri/src/`) is no longer released, but still backs the browser demo and shares the `explorer-core` and `explorer-platform` crates. Working on it also needs [Bun](https://bun.sh/) and the [Tauri v2 prerequisites](https://v2.tauri.app/start/prerequisites/):

```bash
bun install
bun run start       # full Tauri app (dev)
bun run dev         # frontend only, in a browser with mocked backend
bun run check       # type check
bun run test        # unit tests (vitest) + perf tests
bun run test:e2e    # browser E2E (Playwright against the mocked backend)
cd src-tauri && cargo test   # Rust tests
```

Before opening a PR, please make sure `bun run check`, `bun run test`, and, in `src-tauri/` and in `src-tauri/crates/explorer-gpui/`, `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` pass — CI enforces all of them.

## Pull requests

- Development happens on the `dev` branch; `main` tracks releases. Target PRs at `dev`.
- Keep diffs small and focused; one concern per PR. This applies to release preparation too: a release-prep PR bumps versions and the changelog, and nothing else — do not bundle it with unrelated fixes or features.
- New business logic should come with unit tests; user-visible changes should update or add a UI test (`tests/ui_*.rs` in the GPUI crate) asserting the actual outcome, not just that something renders.
- There are three view modes (Details, List, Tiles) — UI changes to file display need to work in all three.

## Diagnostic scaffolding: `Retire-when`

Code and tests added only to investigate an open issue — an extra sampler, a failure artifact, a negative-control spec — are temporary. Tag every such file (or block, if it lives inside a longer-lived file) with a line naming the issue that justifies it:

```ts
/**
 * Process-only evidence for a native flake.
 *
 * Retire-when: #NNN closed
 */
```

- Put native-suite scaffolding in `e2e-tauri/diagnostics/` and persist artifacts through its shared writer (`diagnostics/artifact.ts`), which names files without trusting caller strings and never lets a failed write replace the error being documented.
- When you close an issue, run `grep -rn "Retire-when: #NNN closed" .` for its number. Delete what it tags, or promote it: if a piece now guards a real product or harness contract, remove the tag and keep at most one regression test for that contract. Record what the investigation learnt in `docs/lessons/<issue>-<slug>.md`.
- If the scaffolding still serves another open issue, retag it with that issue rather than leaving the closed one.

## Architecture

Start at [docs/code-map/](docs/code-map/) — `map-feature.md` for how a feature threads through the layers, `map-folder.md` for a per-file index. The short version: the app is `src-tauri/crates/explorer-gpui` (`domain/` is pure logic, `model/` is state, `ui/` draws), over `explorer-core` (listings) and `explorer-platform` (files, git, plugins, updates). The WebView shell mirrors it: `src/lib/domain/`, `src/lib/state/`, `src/lib/api/`, and `src-tauri/src/` for its Tauri commands.

## License

By contributing, you agree that your contributions will be licensed under the [MIT License](LICENSE).
