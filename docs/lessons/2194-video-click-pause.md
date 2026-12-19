# #2194 — A click on a started video pauses it instead of entering fullscreen

**Request.** Docked, every click on the picture entered fullscreen (#1058), so
pausing a playing docked video took the Pause button or Space.

**Change.** `videoClickAction` (`domain/video-preview.ts`) takes
`{ fullscreen, started, sequence }`. A docked click enters fullscreen only
before playback has *started*; afterwards it plays/pauses, as in fullscreen
(#1926). `started` (set from `sync()` once the element plays; the component is
keyed per file revision, so it resets) rather than `playing`: with `playing`, a
second click after a pause would enter fullscreen instead of resuming.

**Double click.** `videoDoubleClickAction` toggles fullscreen when the
sequence's *first click toggled playback*: that covers leaving fullscreen
(#2010) and entering it from a started docked video. Its two clicks toggle
playback twice. A later click of a sequence (`detail > 1`) always plays/pauses,
otherwise the second click would see the paused state and enter fullscreen
before `dblclick` toggles it again. This replaced the old
`fullscreenAtFirstClick` flag with the first click's action.

**Tests.** `tests/domain/video-click-fullscreen.test.ts`;
`e2e/video-click-fullscreen.spec.ts` (#2194 cases).
