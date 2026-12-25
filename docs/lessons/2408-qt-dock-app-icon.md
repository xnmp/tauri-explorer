# #2408: Qt docks showed Sunset with App Icon on Classic

**Cause.** Classic was written over the packaged icon's name in the user's theme
folder. GTK takes the user's file; Qt keeps every PNG it finds and draws the last
one, the system's.

**Fix.** Never give two icons one name. Classic has its own, and a launcher entry
in the user's folder, copied from the packaged one at every start, names it
(`model::app_icon::sync_desktop`). The copy carries a checksum, so one the user
made or edited is never touched (Classic is then written over the packaged name, as before), and `TryExec`, so it hides once the package is gone.

**Checking it.** `QIcon::fromTheme` under `QT_QPA_PLATFORM=offscreen` with the
theme search paths set to the two `icons` folders shows both the bug and the fix.
