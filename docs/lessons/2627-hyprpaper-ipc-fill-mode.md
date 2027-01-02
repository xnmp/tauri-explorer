# #2627: Set as Wallpaper cropped the picture on hyprpaper 0.8

The fallback that rewrites `hyprpaper.conf` had said `fit_mode = fill` (stretched) for a
long time. Once the IPC request worked again (#2088, #2249) it was used instead, and it
named no fit, so hyprpaper took its own default, `cover`.

An initial fix appended `,fill` to the IPC request, matching `hyprpaper.conf`. However,
`hyprctl`'s IPC parser (`doWallpaper`) does **not** recognise `fill`: it only maps
`stretch` and `fit` to `HYPRPAPER_CORE_WALLPAPER_FIT_MODE_STRETCH` (0), `contain` to 2,
and `tile` to 3, silently falling back to `cover` (1) with exit code 0 for any other word.

**Fix.** The 0.8 IPC request ends in `,stretch`: `wallpaper MONITOR,PATH,stretch`. The
config-rewrite fallback keeps `fit_mode = fill`, which is the name `hyprpaper.conf` reads.
The pre-0.8 request omits the field.

**Lesson.** Verify the IPC client's accepted tokens directly against the actual `hyprctl`
binary/source rather than assuming config-file keywords match IPC arguments — especially
when the CLI silently defaults unknown keywords to another mode with exit status 0.
