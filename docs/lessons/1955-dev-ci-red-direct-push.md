# #1955: dev red after commits pushed straight to dev

## What broke

04e02d86 and 3e98fa11 landed on `dev` without a PR, so none of CI's gates ran
first. Four independent failures followed:

- `cargo fmt --check` (rust-default).
- `clippy::large_enum_variant` on `installed_plugins::InstallOutcome` under
  `-D warnings` (rust-opt-in). Fixed by boxing the `Installed` payload.
- The file-size ratchet: `FileList.svelte`, `explorer.svelte.ts` and
  `plugins/api.ts` each grew past their limit. `api.ts` was split (type-only
  job contract moved to `plugins/plugin-jobs-api.ts`, so the runtime module
  graph and bundle budget are untouched). The other two were tightened rather
  than allowlisted.
- `e2e/image-generation-progress.spec.ts` asserted an exact elapsed label
  under a plain `page.clock.install()`, the known flake in `e2e/CLAUDE.md`
  (Clocks). Slow WebKit runners read "1m 2s". Now it installs a fixed time and
  pauses after readiness.

## Gotchas

- Every PR opened while dev is red inherits the failures, and branch
  protection blocks it. Fix dev first rather than admin-merging past them.
- Locally, the `avif` clippy feature needs system libdav1d (`dav1d-sys`
  build fails without it); run clippy without `avif` to check everything else.
