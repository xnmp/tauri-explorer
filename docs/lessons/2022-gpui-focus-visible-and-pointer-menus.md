# #2022 — GPUI focus: `:focus-visible` from captures, and menus that lose their keys

**Symptoms.** The native shell drew the 2px keyboard ring round the first
row from start-up, in every view; the WebView shows a soft selection until
the keyboard moves the cursor. Separately, a context menu opened with the
pointer drew, but Up/Down moved the file list's cursor behind it.

**Causes.**

1. The ring state was "last input was a key", on from start. The WebView's
   ring is the browser's `:focus-visible`, plus #1729's restore rule; the
   captures (`scripts/parity`) show what that adds up to: no ring at start,
   on after keyboard cursor moves, off after a pointer press, on when focus
   comes back after keys (palette), none after a view switch until the next
   key, and a new tab restores the last state. `domain::focus_ring` encodes
   exactly those observations.
2. GPUI focuses an element with `track_focus` on mouse down, in a listener
   it registers *before* the element's own `on_mouse_down` listeners, and
   dispatch runs them in reverse. The pane's right-press listener opened the
   menu and focused it; GPUI's auto-focus then focused the pane again.
3. A `capture_key_down` listener never sees a key that a key binding
   consumed (Ctrl+T, Ctrl+Shift+P, Enter in the palette), so the keyboard
   modality missed every shortcut.

**Fixes.** The ring is `RowFocusRing`, fed by the pane (keyboard moves, view
switches, presses) and the workspace (focus hand-backs, restores). The right
press listener ends with `window.prevent_default()`, which GPUI's auto-focus
checks. Key presses reach the ring through `cx.intercept_keystrokes`, which
runs before any handler.

**Tests.** `tests/ui_chrome.rs`:
`the_first_entry_starts_selected_and_the_ring_follows_the_keyboard`,
`the_ring_after_the_palette_a_view_switch_and_a_new_tab_follows_the_webview`
(fails if a key press lights the ring by itself). `tests/ui_workspace.rs`:
`the_menu_focuses_open_and_rings_it_as_the_webview_does` (fails without
`prevent_default`: Down moves the list).

**Rule.** Two `on_mouse_down` listeners on one element have no useful order
against GPUI's own focus-on-press; a handler that moves focus elsewhere must
`prevent_default`. Track keyboard modality with an interceptor, not a key
listener.
