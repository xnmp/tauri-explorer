# #1974 — CI ran everything for inert changes

PR #1973 changed a release script, docs, `arch_install.sh`, `website/app.js`
and a `//!` paragraph in `update_check.rs`, and PR CI ran every browser spec
and both Rust suites: the browser selector did not know the install scripts or
`website/`, and the Rust selector selected a crate for any file in it.

- Before ignoring a path for browser tiers, prove nothing loads it: grep `e2e/`,
  the Playwright and Vite configs, `src/` and the e2e build. `website/` was
  already excluded from turbo's `ci:e2e` inputs, which is a strong hint.
- A Rust comment-only proof must lex the whole old and new file; a hunk alone
  cannot tell a `//` comment from a line inside a multi-line or raw string.
- Rust `NONE` skips `cargo fmt --check` and clippy too, so "comment-only" also
  has to mean "same layout" (blank lines, comment chunks, indentation) and no
  clippy doc-lint triggers (`////`, `///!`, Markdown structure, empty docs).
  Doc comments are attributes: doctests, and derives like clap read them.
- Unit tests that name a `website/` file must name one turbo's `ci:unit` hashes
  (`tests/test-cache.test.ts` checks), so use a fixture-only path.

Adversarial review found two edits the first proof called inert that fail
`clippy -D warnings`: moving a doc line (a multiset diff sees no change, but
it can create a lazy list continuation) and editing setext headings (`===`
underlines, or the "Safety" text above one, read by `missing_safety_doc`).
The proof now requires unchanged lines to keep their order and treats setext
underlines, thematic breaks, HTML and setext heading text as structure. If a
restriction lint that reads comments (`undocumented_unsafe_blocks`) is ever
enabled, `// SAFETY:` edits must stop counting as inert.
