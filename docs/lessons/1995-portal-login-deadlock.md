# Portal backend must own its name before GTK starts

xdg-desktop-portal activates its backends during its own startup, before it
owns `org.freedesktop.portal.Desktop`, and waits for each backend's name. Any
call a backend makes to the portal frontend before owning that name deadlocks
both until the 25 s activation timeout. Every portal client on the desktop
(terminals, browsers) stalls with them, typically at login.

Tauri makes such a call without any app code asking for one.
`tauri::Builder::build` registers the GtkApplication. GTK3's D-Bus application
startup then looks for an inhibit service: it probes the GNOME and Xfce
session managers without auto-start, and falls back to
`org.freedesktop.portal.Desktop` **with** auto-start. `GTK_USE_PORTAL=0` does
not gate this. So in portal mode the bus name is claimed and served before the
builder runs (`portal::claim_bus_name`), and requests wait for `setup()` to
publish the app handle.

Diagnosis that worked: `busctl --user monitor` shows the backend's connection
calling `StartServiceByName(org.freedesktop.portal.Desktop)` while x-d-p's
activation of the backend is pending. A gdb breakpoint on
`g_dbus_proxy_new_sync` (launch under gdb: Yama blocks attaching) names the
caller. `tests/portal_lifecycle.rs` reproduces it with a frontend that is
activatable but never answers.
