# #2102: Root-level surfaces must use `height: 100%`, never `100vh`, under CSS `zoom`

`+page.svelte` applies user zoom via `document.documentElement.style.zoom = "${zoomLevel}%"`, while `body` is pinned to the viewport with `position: absolute; inset: 0; overflow: hidden`.

When `.picker` in `FilePicker.svelte` used `height: 100vh`, `100vh` resolved against the unzoomed viewport and was then scaled by `zoom`. At `zoomLevel > 100` (e.g. 125%), `.picker` became 125% as tall as the window, pushing `.picker-actions` (`Cancel` / `Select`) completely off-screen, truncating the sidebar's scrollable Recent list, and slicing the bottom rows of `ListColumnsView` where `body { overflow: hidden }` clipped them.

**Rule:** Full-window root shells (`.explorer`, `.picker`, etc.) must use `height: 100%` (matching `body`), never `100vh`.
