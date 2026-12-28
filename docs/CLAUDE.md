# Documentation rules

Code-map and lesson conventions are in root `CLAUDE.md` § Documentation.

Install instructions have executable contracts:
`tests/portal-filechooser-documentation.test.ts` (the FileChooser setup in
`INSTALL.md`, the README's link to it, and the AUR post-install message's
link) and `tests/windows-install-script.test.ts` (the Windows command in the
README). Run both when moving onboarding content. Keep install details in the
root `INSTALL.md`: `turbo.json` excludes `docs/*.md` from `ci:unit` inputs, so
a test reading a file there would be served stale cached results.

## Architecture passes (`architecture-pressure.md`)

A weekly scheduled session keeps the ledger current, starting from its `Covered
through` commit. It covers the native app and its shared crates. Entries need
evidence read in the current code and a trigger someone else can check.
`scripts/architecture-scan.py` measures the same things each time.
