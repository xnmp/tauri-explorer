# #1980: the portal setup contract followed the README after #1977

**Symptom.** Dev CI went red at 4efe16b. `tests/portal-filechooser-documentation.test.ts` expected `## Use as system file picker` in `README.md`, but #1977 had moved that section verbatim to `docs/install.md`.

**Fix.** The test now requires the README to link `docs/install.md` and the install guide to hold the setup. The AUR post-install message links to the install guide's anchor instead of the README's.

**Gotcha: text contracts are cache inputs.** Unit tests that read a document must have that document in the `ci:unit` Turborepo hash. Otherwise CI serves a cached pass after the document changes. `turbo.json` allows only negations after `$TURBO_DEFAULT$` (`tests/test-cache.test.ts`), and a later positive glob does not re-include a negated file. So the blanket `!docs/*.md` became `!docs/[!i]*.md`. Any future top-level `docs/i*.md` is over-hashed, which only costs a cache miss. The test-cache fixture seeds `docs/install.md`, and "hashes every file ci:unit reads" catches the next document a unit test starts reading.

**Do not** restore the long README to satisfy the contract. That reverts the onboarding rewrite.
