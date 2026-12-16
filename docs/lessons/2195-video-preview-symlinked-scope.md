# #2195 Video preview refused symlinked and hidden folders

**Symptom:** every video in `~/Videos` failed with "Permission denied: This
location is outside the video preview scope" when `~/Videos` was a symlink to
another drive (`/data/Videos`).

**Cause:** the video commands gated admission on the asset-protocol scope
(`$HOME/**/*`, `/tmp/**/*`). Tauri's `Scope::is_allowed` canonicalizes before
matching, so a symlinked folder is judged by its target, and on Unix `**`
skips dot-folders (`requireLiteralLeadingDot`). A second, canonical-target
check in `admitted_path` was unreachable for the same reason.

**Fix (subtractive):** the gate was removed, not widened. It protected
nothing: the same renderer reads any path through `read_text_file`, image
previews fall back to `loadViaBackend` when the asset scope refuses, and the
media server already admits only the renderer's capability token.

**Rule:** the asset-protocol scope limits what `asset:` URLs can load. It is
not a file-access policy, so don't reuse it as one for IPC-mediated reads. Any
check on a user-selected path must hold up when the path goes through
symlinks or hidden folders.
