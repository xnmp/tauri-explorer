# hyprctl hyprpaper is silent on success in 0.8 (#2249)

hyprpaper 0.8's `hyprctl hyprpaper wallpaper <mon>,<path>[,<fit>]` is a
hyprwire client built into hyprctl: success prints nothing and exits 0, errors
print `error: ...` and exit non-zero. The pre-0.8 text IPC printed `ok`.
`hyprctl_hyprpaper` required `ok` in stdout, so every successful 0.8 request
counted as a failure (log: `failed: ` with an empty reason), then `preload`
was rejected, and the config-rewrite fallback ran `pkill hyprpaper` + respawn
on every attempt (#2088 only fixed the request order; its tests used a fake
that returned `Ok` and never judged real output).

The spawned replacement was never waited on, and the next attempt killed it,
so each attempt left a `[hyprpaper] <defunct>` child of the app.

- `hyprctl_reply` judges the reply: exit 0 with empty or `ok` stdout is
  success; anything else is a failure.
- `spawn_reaped` waits on daemons it starts (hyprpaper fallback, swaybg).

Verify by hand: Set as wallpaper on Hyprland logs no "hyprpaper IPC failed"
and the running hyprpaper keeps its PID.
