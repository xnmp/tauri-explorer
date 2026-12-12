# hyprpaper 0.8 rejects `preload` (#2088)

hyprpaper 0.8 reworked its IPC and config: wallpapers load on demand, so
there is no `preload` request, and `hyprctl hyprpaper preload <path>` answers
`error: invalid hyprpaper request`. Set as wallpaper sent `preload` first and
aborted on its error, so on 0.8 every attempt fell through to rewriting
`hyprpaper.conf` and restarting hyprpaper.

- Detect the protocol by the daemon's answer, never by machine or version
  string: `set_hyprpaper_via_ipc` sends the 0.8 request
  (`wallpaper <monitor>,<path>`) first and sends `preload`, then retries,
  only when that is rejected, which is what pre-0.8 hyprpaper does for an
  image that is not preloaded.
- The request sequence goes through an injected `hyprctl` closure, so
  `wallpaper::tests` cover both protocols and the double failure without a
  real `hyprctl`.
- The config fallback writes 0.8's `wallpaper { monitor, path, fit_mode }`
  blocks and no longer a `preload =` line.

Not verifiable in CI: the real 0.8.5 daemon's answer to the `wallpaper`
request. Check the app log after Set as wallpaper on Hyprland: no
"hyprpaper IPC failed" warning means the IPC path succeeded.
