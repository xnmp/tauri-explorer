# #2316 — Switchable app icon; the icon looked small on the Windows taskbar

**Symptom:** on the Windows taskbar the folder icon was 28 px wide beside 30 px
(terminal) and 32 px (Chrome) icons.

**Cause:** #1553 cut the ICO zoom from 1.11 to 1.0 because the folder read
oversized. The art spans only 86% of its own canvas, so 1.0 went too far the
other way. The right span is about 93 to 95% of the frame; `tests/app-icon.test.ts`
bounds the generated frames themselves rather than the script's constant.

**What each OS lets a running app change:**

- Windows: every window's own icon (`WM_SETICON`, big and small). The executable's
  icon, and so shortcuts and a pinned button while the app is closed, stays.
- macOS: the Dock image while the app runs (`setApplicationIconImage`; nil goes
  back to the bundle's).
- Linux: nothing on Wayland. Desktops look up the `tauri-explorer` icon by the
  window's app id, so a choice is an override in `$XDG_DATA_HOME/icons/hicolor`.
  It must cover every size the packages install, since a lookup takes an exact
  size in the system folder before a near one in the user's.

**Gotchas:**

- Fine detail does not survive 16 px. Frames of 24 px and below use their own
  drawing (`icon-small.svg`).
- Reset All writes the WebView's default keys only, so a preference only this
  shell has must be added in `domain::settings::reset_defaults`.
- The classic artwork and its scripts moved to `src-tauri/icons/classic/`; paths
  in the #1553 and #1732 lessons predate that.
