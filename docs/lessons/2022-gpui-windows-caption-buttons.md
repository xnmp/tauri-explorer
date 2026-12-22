# GPUI on Windows: a handled caption press never reaches the native button (#2022)

The shell draws its own minimise, maximise and close buttons and marks them
with `window_control_area(Min / Max / Close)`, so Windows hit-tests them as
`HTMINBUTTON` / `HTMAXBUTTON` / `HTCLOSE` (that is what gives the maximise
button its snap-layout flyout). The first version also attached
`on_mouse_down` (with `stop_propagation`) and `on_click` on every platform,
returning early on Windows.

GPUI's Windows backend hands a non-client mouse-down to the element tree
first (`gpui-pre-windows` `events.rs`, `handle_nc_mouse_down_msg`). When the
tree reports it handled, the backend returns before it records the pressed
non-client button, so the native minimise / maximise / close on mouse-up never
runs: the buttons did nothing. A double-click handler on the caption had the
same shape: Windows already toggles maximise on a caption double click, so
handling it again toggles twice.

Rule: on Windows, give caption controls only their `window_control_area`
and leave the press to the OS. Listen for presses and clicks on Linux, where
the app performs the action itself, and for the caption double click on
Linux (`zoom_window`) and macOS (`titlebar_double_click`). gpui-component's
`TitleBar` follows the same split.

Second trap: the caption area itself. GPUI registers control areas while it
paints, a parent before its children, and the Windows hit test answers with
the first registered area under the pointer. A title row marked
`WindowControlArea::Drag` therefore answers `HTCAPTION` over the buttons it
contains, and they never act. Put `Drag` on a sibling of the buttons (here the
tab room), as gpui-component's `TitleBar` puts it on its "bar" beside
`WindowControls`.

Third trap: `Drag` on the tab room covered the tabs, New tab and tab search
too. Windows took each press for a window move and swallowed the release, so on
Windows no tab could be clicked, while keyboard shortcuts worked. `prevent_default` does not
stop it; only the area does. `Drag` now sits on the empty room after the
buttons (`title-caption`), and `start_window_move`, a no-op in GPUI's Windows
backend, runs the native move for a window dragged by its only tab.

Verification: the headless test platform has no non-client hit test, so
`the_window_caption_covers_no_tab_or_button` checks the geometry. A click on
the real title bar needs a run on Windows.
