# #2199: Open With did nothing on Windows

The chooser lists applications from freedesktop `.desktop` files, so it only
ever existed on Linux. On Windows the menu item was permanently disabled.

Windows has its own chooser, `SHOpenWithDialog`, which also owns "Always use
this app" and the launch, so the Windows path opens that instead of building a
second application catalogue. Two things to know:

- It blocks until the user answers and needs a single-threaded apartment, so it
  runs on its own thread rather than one of the blocking pool's.
- Windows does not say whether the user cancelled. The documented
  `ERROR_CANCELLED` never came on Windows 11 26H2, where a cancelled dialog
  returned `S_OK`. So the app shows no error for either and records nothing in
  the file's open history. A first version trusted the result and marked
  cancelled files as opened; only the real dialog showed it.

macOS still has no Open With.
