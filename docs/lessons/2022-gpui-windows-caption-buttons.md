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

Open risk, older than this batch: tabs sit inside the caption area and call
`prevent_default` but not `stop_propagation`, so on Windows a tab press may
fall through to the native caption move loop.

Verification: the headless test platform's minimise, zoom and window move are
`unimplemented!()`, and it has no non-client hit test, so this needs a run on
Windows. Pending.
