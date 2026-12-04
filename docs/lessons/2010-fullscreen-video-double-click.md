# #2010 — Double-clicking a fullscreen video leaves fullscreen

**Symptom.** In fullscreen video preview, a double click did nothing (each of
its clicks toggled playback, #1926), so there was no pointer way out.
`PreviewPane`'s double-click handler skips `.video-preview` on purpose.

**Fix.** `VideoPreview` handles `dblclick` on the picture through
`videoDoubleClickAction` (`domain/video-preview.ts`): leave fullscreen only
when the click sequence *began* in fullscreen. The player records
`fullscreen` on the sequence's first click (`event.detail <= 1`). Docked, the
first click of a double click already enters fullscreen. Using the state at
`dblclick` time would immediately take it back out. The two clicks toggle
playback twice, so playback ends as it was (as in common web players).

**Tests.** `tests/domain/video-click-fullscreen.test.ts`;
`e2e/video-click-fullscreen.spec.ts` covers both double-click paths.
