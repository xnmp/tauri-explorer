# #2019 — Bookmarks "Drop to pin" badge shifted the sidebar

**Symptom.** Dragging a folder over Bookmarks showed the `Drop to pin` badge in
the section header, and every bookmark row jumped down while the pointer was
over them (reported on GNOME / WebKitGTK; reproducible in Chromium too).

**Cause.** `.drop-hint` was an in-flow flex child of `.section-header`. Its
`2px` vertical padding plus 11px text made it taller than the header's label
line, so the header grew from 26px to 30px whenever `isDragOver` mounted it.
The rows below moved under the pointer mid-drag, changing which row was the
drop target.

**Fix.** The header is `position: relative` and the badge is absolutely
positioned at its right edge (`pointer-events: none`), so mounting it changes
no layout box. The drag-over highlight already used `outline`, which does not
affect layout.

**Rule.** Transient drag/drop feedback (badges, hints, highlights) must not
take part in layout: overlay it, or reserve its space permanently. Moving a
drop surface under the pointer changes the target the user is aiming at.

**Test.** `e2e/bookmark-drop-hint-layout.spec.ts` drags a folder over the last
bookmark row and asserts the header and every row keep identical bounding boxes
while the hint is shown. Browser E2E under a hidden checkout path
(`.claude/worktrees/`) hits the Vite "Tsconfig not found" optimizer failure
from #1553; run it from a non-hidden copy.
