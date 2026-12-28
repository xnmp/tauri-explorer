# #2494: the mouse's Back and Forward did nothing

GPUI delivers them as `MouseButton::Navigate` on every platform; the app had
no handler. A handler on the workspace's root element is not enough: anything
that occludes it (the large preview, and the card in that) hides the press
from it. One `window.on_mouse_event` sees every press, and finds the pane with
`PaneDrop::pane_at`, as a drop does.

In tests, a Details row can be wider than its pane, so the centre of a row may
lie over the pane beside it.
