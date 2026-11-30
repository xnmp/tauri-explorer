# #1980 — README simplification broke the portal documentation contract

The README simplification in #1977 moved the Linux FileChooser setup to
`docs/install.md`, but `tests/portal-filechooser-documentation.test.ts` still
required the setup in the README. The Arch package's post-install message also
points users there. The first failing dev CI run reported that single failed
test; the same assertion failed locally before the fix.

Reverting #1977 restores the documented configuration at its tested entry point
without changing the tests or the preceding release-channel fix (#1973).
Any future documentation move should update both the consumer links and their
documentation contracts together. Run the portal documentation and Windows
installer tests when changing README installation content.

Re-landed in #1979 the way this lesson asks: the details moved to the root
`INSTALL.md` (not `docs/`, whose Markdown `turbo.json` excludes from the unit
cache inputs), and the portal test, the README link and the AUR post-install
message moved with them in the same change. #1977's own CI skipped the unit
tier because the PR was docs-only, so a docs move that a test reads is only
caught after merge; run the two contract tests locally.
