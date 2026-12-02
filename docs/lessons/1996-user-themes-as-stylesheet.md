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

**Gotchas.**
- Discovery reads the sheet's rules, so the link is `crossorigin="anonymous"`
  and the scheme answers `Access-Control-Allow-Origin: *`.
- Not an `@import` index of per-file sheets: WebKitGTK fetches `@import`s
  without CORS (no `Origin` header), so the imported sheets apply but their
  `cssRules` throw `SecurityError`, discovery finds no user theme and the store
  falls back to Light. The browser mock could not show this: blob URLs are
  same-origin. Only the real binary did.
- One concatenated sheet loses the isolation separate `<style>` elements gave:
  a file that leaves a block, bracket, string or comment open swallows the next
  file. The server skips such files (`is_self_contained`) with a warning.
- The pre-paint link is appended, not `document.write()`n: a parser-inserted
  sheet would block the app's boot on the scheme handler. It sits before the
  bundle's CSS, so a user theme overriding a built-in id (#585) wins only once
  the store's link (appended last) replaces it.
- A new scheme must be added to the CSP `style-src` in all three URL forms
  (`usertheme:`, `http://usertheme.localhost`, `https://usertheme.localhost`).

Layout themes (`layouts/*.css`, `list_user_layouts`) still use the
IPC-and-inject pattern.
