# #2627: Set as Wallpaper cropped the picture on hyprpaper 0.8

Writing `fit_mode = fill` to `hyprpaper.conf` had stretched the picture for a long time. Once
the IPC request worked again (#2088, #2249) it was used instead, and the picture was cropped.

Two fixes to the IPC request failed, and both were accepted with exit code 0:

- `,fill`: `hyprctl` knows only `stretch`, `fit`, `contain` and `tile`, and sends `cover` for
  any other word.
- `,stretch`: `hyprctl` sends the right mode, but the daemon turns it into the string `"fit"`
  (`fitModeToStr`, `src/ipc/IPC.cpp`) and then does not know that string (`toFitMode`,
  `src/ui/UI.cpp`), so it draws `cover`. Still so in 0.8.5 and on its main branch.

**Fix.** From 0.8 on, the app writes `fit_mode = fill` to the config and restarts hyprpaper,
which reads its config only at startup. That now happens on every change, so the rewrite keeps
the config's other settings. IPC is used only before 0.8 (the only version that accepts
`preload`) and when the config cannot be written, as on NixOS.

**Lesson.** A request that is accepted is not a request that is honoured. Follow a value
through both the client and the daemon to where it is used, and look at the result.
