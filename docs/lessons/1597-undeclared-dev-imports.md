# #1597 — undeclared test imports and an unfrozen CI install

`e2e-tauri/` imported `@wdio/globals` and `expect-webdriverio`, and a unit
test imported `postcss`, without declaring them. They resolved only because
other packages pulled them in, so a dependency bump that dropped or moved
them would break the suites with a missing-module error unrelated to the
change. `perf.yml` was also the only workflow that ran `bun install` without
`--frozen-lockfile`, so it could test a dependency tree no commit recorded.

`tests/repo-hygiene.test.ts` now fails on any bare import from tests, e2e,
scripts or configs that `package.json` does not declare, and on any workflow
or action `bun install` without `--frozen-lockfile`. Declare a package at the
version `bun.lock` already resolves so the lockfile only gains the manifest
lines.
