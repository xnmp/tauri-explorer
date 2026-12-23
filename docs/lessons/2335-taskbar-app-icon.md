# #2335 — The Windows taskbar ignored the App Icon setting

**Symptom:** with Sunset chosen, an installed copy's taskbar button stayed Classic.
`WM_GETICON`, the executable and the shortcut all gave Sunset.

**Cause:** two things, each reproduced with a throwaway app on Windows 11 (26300).

- When a Start Menu shortcut opens the window's executable, the taskbar draws the
  shortcut's icon and ignores `WM_SETICON`. #2316 was only tested on `WM_GETICON`,
  and a build with no shortcut does show the window's icon.
- A shortcut with no icon of its own means `exe,0`. Explorer caches that by path
  and index, so an update that changes the executable's icon leaves the old picture,
  even after a relaunch.

**Fix:** the app sets the icon of the user's own shortcuts to it, to a resource id
the cache has not seen (`explorer_platform::app_shortcuts`).

**What does not work:**

- Redrawing an open button. `SHChangeNotify` (the shortcut, the executable,
  `ASSOCCHANGED`), `ITaskbarList::DeleteTab`/`AddTab` and
  `RelaunchIconResource` changed nothing. Setting and clearing the window's
  AppUserModelID worked in some runs and not others. The button reads the shortcut
  when the app's first window opens, so the setting's text says to reopen the app.
- An AppUserModelID no shortcut has. The window's icon then shows at once, but the
  window no longer joins a pinned button.

**Limits:**

- A machine-wide (MSI) shortcut needs an administrator, so it keeps its icon.
- The first launch after an update opens its window while the shortcuts are being
  changed, so the taskbar may follow only from the second.
- An older executable put back at the same path lacks the icon resources its
  shortcuts name until they are changed or recreated.

**Follow-up (#2353), on the owner's PC with the app pinned:** the button once kept
the old icon through several restarts although its pinned shortcut named the new
one. It was put right by `SHCNE_ASSOCCHANGED` followed by changing the shortcut's
icon away and back; which of the two did it is unknown, and it could not be made
to happen again. From then on every shortcut change reached the open, pinned
button within a second, with no notification. So "redrawing an open button does
not work" holds for a stale button, not in general, and the setting no longer
says to reopen the app.
