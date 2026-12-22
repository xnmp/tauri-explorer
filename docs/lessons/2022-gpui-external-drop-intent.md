# GPUI: a drop from another app copies (#2022)

The WebView moves on a plain drop and copies with Ctrl (Alt on macOS),
for in-app and external drops alike. It can do that for external drops
because the toolkit negotiates the drop action with the source
application (GTK on Linux: `native_file_drag`, #1806).

GPUI gives a drop from another application only its paths and position
(`FileDropEvent`, `ExternalPaths`). It reports no negotiated action. The
only keyboard state it has is the window's own, which a drag from
another app does not update: on Wayland the window has no keyboard focus
while the other app owns the drag, so it never sees Ctrl. The first port
read `window.modifiers()` there. A user who held Ctrl to copy a file out
of another app had the original moved away.

Rule: when the copy intent cannot be read, copy. A copy never loses the
original, and the user can delete it; a wrong move can take a file off a
removable drive or out of another app's folder. Drops that start in this
window still follow the modifiers, because GPUI sets `window.modifiers()`
from the mouse-up that ends the drag.

Test: `tests/ui_workspace.rs::a_drop_from_another_application_copies`
simulates `FileDropEvent::Entered` and `Submit` and asserts that the
source stays. It fails if the external drop reads the modifiers again.

Revisit this when GPUI exposes the platform's drop action.
