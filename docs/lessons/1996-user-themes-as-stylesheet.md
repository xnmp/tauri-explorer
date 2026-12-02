# #1996 — user themes vanished when one IPC load failed

**Symptom.** A running window's theme picker listed only built-in themes, and
the selected user theme fell back to Light while `settings.json` still named it.
Rewriting any `themes/*.css` brought them back; a fresh launch of the same
binary with the same config was fine.

**Cause.** User themes reached the page through one async step at window start:
`list_user_themes` over IPC, then one injected `<style>` per file. Its failure
was swallowed into an `ApiResult` that nothing logged, and nothing ran it again
until a theme file changed. The underlying transient failure was never
identified, because that path left no trace.

**Fix.** Removed the path rather than retrying it. Rust serves the themes over a
`usertheme:` URI scheme (`user_theme_protocol.rs`) and the page links them as an
ordinary stylesheet: `app.html` before the bundle, `state/user-theme-sheet.ts`
on every reload. A new `<link>` replaces the old one only after it loads, so a
failed load keeps the themes the window already has, and the failure is logged
(`user-themes-load-failed`).

**Gotchas kept by the design.**
- One theme per imported sheet (`/` is an `@import` index), not one
  concatenated sheet: an unclosed brace in one file must not swallow the next
  file's rules, which separate `<style>` elements had guaranteed.
- Discovery reads the sheets' rules, so the link is `crossorigin="anonymous"`
  and the scheme answers `Access-Control-Allow-Origin: *`; it also has to
  recurse into `CSSImportRule.styleSheet`.
- The pre-paint link is appended, not `document.write()`n: a parser-inserted
  sheet would block the app's boot on the scheme handler.
- A new scheme must be added to the CSP `style-src` in all three URL forms
  (`usertheme:`, `http://usertheme.localhost`, `https://usertheme.localhost`).

Layout themes (`layouts/*.css`, `list_user_layouts`) still use the
IPC-and-inject pattern.
