# 1945 — sidebar section menus misplaced under zoom

**Symptom:** at non-100% zoom the Recent header's "Show recent items" menu
(and the Bookmarks "Restore default folders" menu) opened far from the
pointer — down/right above 100%, up/left below.

**Cause:** `SidebarSectionMenu.svelte` wrote raw `event.clientX/Y` into
`position: fixed` left/top. CSS `zoom` on the root scales fixed offsets, so
the menu landed at pointer × zoom. It predated / missed the #993/#1053
placement pattern.

**Fix:** the mounted menu places itself with `fixedMenuPosition` +
`probeSingleScaleFixedOffset` (same as ContextMenu, Details column menu,
WindowTabMenu), which also clamps it inside the viewport.

**Rule:** any new pointer-anchored `position: fixed` popup takes client
coordinates and converts them through `fixedMenuPosition` on mount. Grep for
`style="left: {` on fixed popups when adding one.

**Tests:** `e2e/recent-count-menu.spec.ts` zoom cases (120%, 80%) fail
81–250px off without the fix.
