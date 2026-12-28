# #2517: a press on a pane's title did not focus the pane

The title only started a drag; one layout of three also activated its pane.
Activating it is not enough: after an element's own mouse-down handler, GPUI
gives the keyboard to the nearest focusable ancestor under the pointer, here
the workspace itself. The pane was marked active, but its list got no keys.

- A mouse-down handler that moves the focus must call
  `window.prevent_default()`.
- Test the keyboard, not only which pane is active: press an arrow after the
  click and check that the selection moved.
