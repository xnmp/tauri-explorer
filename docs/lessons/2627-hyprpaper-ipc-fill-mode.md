# #2627: Set as Wallpaper cropped the picture on hyprpaper 0.8

The fallback that rewrites `hyprpaper.conf` had said `fit_mode = fill` (stretched) for a
long time. Once the IPC request worked again (#2088, #2249) it was used instead, and it
named no fit, so hyprpaper took its own default, `cover`.

**Fix.** The 0.8 request ends in the fit: `wallpaper MONITOR,PATH,fill`. The request for
versions before 0.8 does not: they have no such field, and no stretched fit.

**Lesson.** When a preferred path starts to work and its fallback goes quiet, compare
everything the two ask for. The fallback had been carrying a setting that nobody missed
until it stopped running.
