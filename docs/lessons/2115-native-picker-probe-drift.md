# #2115: Replacing a surface's DOM must update the native specs that probe it

The file picker overhaul (#2087, ee9da0a2f) replaced the picker's private
`.column[data-path]` / `.entry-label` markup with the shared FileList
(`.entry-item[data-path]`). The browser picker spec was rewritten, but
`e2e-tauri/specs/window-transfer-rejection.spec.ts` ("rejects a real picker
target") still looked for `.column[data-path=<folder>]` and failed at its first
picker assertion on Linux and Windows. The transfer rejection itself never ran.
Native smoke had not run on the picker PRs, and the dev-push runs for
4cf5be44b and 153640d2b were cancelled, so dev went red at 2a4272447.

**Rule:** When you replace a component's markup, grep `e2e-tauri/` as well as
`e2e/` for its old class names. A native spec should probe the picker by row
identity: an `.entry-item` whose full `data-path` is a child of the requested
folder. Layout classes change with view mode and Miller state, and the picker
restores both from persisted prefs.

**Misleading log line:** `drop highlighted its folder but did not move the file`
(`file-drag.spec.ts:179`) appears in every smoke log, green ones too. It comes
from the `--negative-control` run of `qualify-native-dnd.ts`, which must fail
and is followed by `Native DnD negative control ...: PASS`. Find the real
failure through `FAILED in` and `Spec Files:` lines, not through `Error:`.
