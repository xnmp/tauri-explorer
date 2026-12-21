# Visual parity harness (#2022)

Captures the WebView app and the GPUI shell in the same states, on a private
invisible display, and writes a pixel-diff report.

```sh
src-tauri/crates/explorer-gpui/scripts/parity/run.sh              # build, capture, report
src-tauri/crates/explorer-gpui/scripts/parity/run.sh --no-build   # reuse target-parity/ binaries
src-tauri/crates/explorer-gpui/scripts/parity/run.sh --no-build --only settings,palette
src-tauri/crates/explorer-gpui/scripts/parity/run.sh --dry-run    # safety dry run only
...run.sh --no-build --compare-to path/to/old/scores.json          # also print each scene's delta
...run.sh --summary-to screenshots/feat/gpui-migration/parity/<d>  # also copy scores.json (+ findings.json)
...run.sh --copy-to DIR                                           # also copy the whole run, images included
PARITY_CLEAN=1 ...run.sh                                          # delete the build output afterwards
```

Output goes to `target-parity/reports/<timestamp>/` (gitignored; `PARITY_OUT`
overrides): `report.html` (side by side, delta heatmap, SSIM, the largest
changed regions), `img/` (a scene one app skips keeps the other's capture
there, unscored: HARNESS-T2), `scores.json`, `runs.json` (what ran, what was
skipped and why, each capture's theme check and click targets) and the leak
monitor's `clients-before.json` / `clients-after.json`. A hand-written
`findings.json` (`{scene: text}`) in that folder is folded into the report.
`--only` writes a fresh folder holding just those scenes; point `PARITY_OUT`
at an earlier run's folder to rerun scenes into it (its other results and
images are kept, and the scores cover every scene). `--summary-to` refuses a
partial run without that. Commit only the summary (`--summary-to`): the repository's screenshot hook
wants every committed PNG read, so full image sets stay out of git unless a
copy is asked for (`--copy-to`). `PARITY_CLEAN=1` removes
`target-parity/gpui` and `target-parity/tauri` and keeps `reports/`.

Needs: `cage` (wlroots 0.18+ with output management, virtual pointer,
virtual keyboard and screencopy), `grim`, `wtype`, `dbus-run-session`,
`bwrap` (bubblewrap, with unprivileged user namespaces), `gcc`, `wayland-scanner`,
`pkg-config` with `wayland-client`, `uv` (supplies Pillow and numpy), and the
Vulkan lavapipe ICD at `/usr/share/vulkan/icd.d/lvp_icd.json`. `oxipng` is
used to shrink the report images when present. Linux only.

## Files

| File | Role |
| --- | --- |
| `run.sh` | one-command entry: builds both release binaries into `target-parity/`, runs the capture, then `compare.py` |
| `run_parity.py` | orchestrator: per scene and app, a fresh profile, a fresh cage, launch, input, capture, kill |
| `sandbox.py` | the private display, environment allow-list, process tokens and kills, the leak monitor |
| `scenes.py` | the compared surfaces and the input that reaches each one |
| `fixtures.py` | the deterministic fixture tree (images, Markdown, code, CSV, PDF, a video folder with the browser specs' clip, an undecodable video and audio with cover art, long names, a git repo with staged, modified and untracked files; and a hidden git lab beside the root, `.parity-git-lab/`, of four repositories for the `git-lab-*` scenes: lanes, a stash, a 30-file commit and 38 references; a conflicted merge; a fetch against a local remote that never answers; a fetch that completes) |
| `compare.py` | SSIM, delta heatmaps, changed regions, the HTML report, `--compare-to` deltas |
| `geometry.py` | layout geometry (`compare.py --geometry`, #2022): finds each island by its outline (not its fill) and checks it against the scene's declared `expect` (`scenes.py`: `regions`, `stacks`, `rules`) in both captures: sub-pixel bounds and gaps within ±1 device pixel, all four corners (outside block ±3 levels, radius within ±1 device pixel, unmeasurable fails), fill, stroke and shadow ±3 levels; a missing, extra or miscounted island, or a run with no checks, fails; writes `geometry.json`. `--zoom` gives the scenes' default zoom for runs recorded without one |
| `locate.py` | reads captures: click targets (the selected row's bar, the preview image), the theme check; `python3 locate.py` runs its self-test |
| `parityctl.c` + `protocols/` | tiny Wayland client built at run time: sets the headless output's size (`zwlr_output_manager_v1`), drives a virtual pointer (`zwlr_virtual_pointer_v1`), and `hold` keeps one virtual keyboard (`zwp_virtual_keyboard_v1`) and one virtual pointer for a scene, running pointer steps read from its stdin |

## How a scene runs

1. The user's `~/.config/tauri-explorer/settings.json` (read only), with
   `scenes.BASE_OVERRIDES` and the scene's `settings` on top, is written to a
   fresh private config dir, with copies of the user's `themes/` and `layouts/`.
   Both shells read that same file, less the shell's own panel widths
   (`millerWidth`, `sidebarWidth`: the WebView keeps them in its
   localStorage, which starts empty, PIX-2(v)). The same three bookmarks are seeded into
   both shells' stores.
2. A new headless cage starts and `parityctl mode W H` sizes its output, so
   the maximized window is exactly the scene size (1600x1000, or 900x700 for
   the narrow scenes).
3. The app starts under `dbus-run-session` (private bus, no activatable
   services) with the fixture folder as its argument, inside a `bwrap`
   mount namespace (HARNESS-T1, `Sandbox.jail`): the system's read-only
   trees (`/usr`, `/etc`, the top-level links, `/nix` and the NixOS
   `/run` links when present, the fontconfig cache), kernel filesystems,
   a private tmpfs `/tmp`, `/var/tmp` and `/run`, the sandbox root at its
   own path, and the app's binary. The user's home, the real `/tmp` and
   every user mount are absent, so trash discovery (which walks every
   mount for `.Trash-$UID`) finds only the sandbox's home trash; the Recycle
   Bin scenes show only what a scene's `trash` seeds there. After the app
   maps, `assert_jailed` reads each app process's mounts and aborts the
   run (exit 3) unless it is in its own namespace with a tmpfs `/tmp` and
   only the jail's mounts. GPUI renders through lavapipe; WebKitGTK runs
   with the DMA-BUF renderer off.
4. Input: from before the app launches, `parityctl hold` keeps one virtual
   keyboard and one virtual pointer on the seat until the app is killed
   (TILES-R1; it carries the app's launch token and is killed by PID with
   it). The window thus has keyboard focus as it maps, as in a real
   session: with the keyboard arriving only after the WebView's load-time
   row focus, that row matched `:focus` late and its new tab restored no
   ring (PIX-1213b). The cage has no devices of its own, so before this each one-shot
   `wtype` or `parityctl pointer` was the seat's only keyboard or pointer:
   when it exited, wlroots sent `wl_keyboard.leave` / `wl_pointer.leave`,
   GPUI's window went inactive (no caret, TXT-R5) and dropped motion until
   a new enter (menu hover lost, NV2-P2). The held pointer is parked on the
   output's bottom-right pixel when it appears (it enters where cage's
   cursor sits, mid-window, and would hover a row), and every pointer step
   runs on it. Keys with `wtype` (each run pauses 200 ms first, or clients
   drop the first key while switching to wtype's keymap; the held keyboard
   only keeps the capability), clicks with `parityctl`.
   Palette commands are typed by label, which both shells share. Clicks are
   never measured by hand: a pointer step takes a probe capture of the app
   at hand and finds its target there (`locate.py`): the row the type-ahead
   selected, by its selection bar in the theme's `--accent` (or
   `--focus-stroke-outer` under the keyboard ring), or the preview image, as
   the largest saturated region of the preview pane. `context-menu` then
   checks the selection bar did not move, so both apps right-clicked the file
   the type-ahead chose; a miss fails the scene. A bar counts only with the
   selected row's tint beside it, so an icon or a field's focus edge is not
   taken for it. `runs.json` records each target.
5. The theme check: the first stable capture after launch (before any
   overlay dims the window) must show the theme `settings.json` names, by
   its `color-scheme` and its `--background*` colours (hex or `rgb[a]()`,
   within 12 a channel of the capture's dominant colour, so Nord does not
   pass for Gruvbox; `locate.check_theme`),
   or the scene fails with "theme mismatch". It reads the theme's CSS from
   the private copy of the user's `themes/`, then `src/lib/themes/`.
6. A capture is taken once two consecutive grabs are identical, or differ
   only by a blinking caret (changes above 8/255 confined to one box at
   most 6x60 px: the WebView's Settings search field has focus, and
   WebKitGTK redraws text under the dialog's backdrop with a few levels of
   noise). Then the capture is watched for one more blink cycle (1.3 s):
   if a frame differs from it only by a caret, the one with the caret drawn
   is kept (`caret_on`), since two identical frames can both fall in the
   hidden phase and a blinking caret would otherwise show by chance. Then
   every process of that launch is killed by PID.
7. Both apps start in Details (`BASE_OVERRIDES`) and reach List or Tiles
   through the palette: the WebView ignores `viewMode` in a fresh profile,
   and a switch in one app but not the other changes the focus ring.

The WebView's release binary forks and `setsid`s at start, so its window
lives outside the launcher's tree. Every child carries a run token and a
per-launch token in its environment; kills and the leak monitor find
processes by those tokens as well as by ancestry, and the orchestrator is a
child subreaper.

## Safety rules (non-negotiable)

These are the rules the harness was specified under, verbatim. The code
enforces each one; `sandbox.py` names where.

1. **Never use the user's Hyprland session.**
   - Every process you start gets an environment with `WAYLAND_DISPLAY`, `DISPLAY`, `HYPRLAND_INSTANCE_SIGNATURE`, `HYPRLAND_CMD`, `XDG_SESSION_TYPE`, `DBUS_SESSION_BUS_ADDRESS` and `XDG_CURRENT_DESKTOP` all unset. Use `env -i` with a minimal allow-list (`PATH`, `HOME`, `LANG`, `USER`, plus what you set explicitly), or explicit `env -u …`.
   - Never run `hyprctl` except in the read-only monitor in rule 4.
2. **Private compositor.**
   - Run `cage` with `WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1`, and `WLR_RENDERER=pixman` if needed.
   - Give it its own `XDG_RUNTIME_DIR` (a fresh `mktemp -d` with mode 0700).
   - The headless backend has no outputs on the real display. Because `WAYLAND_DISPLAY` is unset, wlroots cannot autodetect a nested Wayland backend. Set `WLR_HEADLESS_OUTPUTS=1` and size the output to 1920x1080 (`wlr-randr` is not installed, so use cage's or wlroots' environment options, or `-s`).
   - Apps inside it get `WAYLAND_DISPLAY=<cage socket>` and `XDG_RUNTIME_DIR=<private dir>`. Disable Xwayland in cage, or make sure no `DISPLAY` leaks.
3. **Private D-Bus and config.**
   - Launch every app under `dbus-run-session`. The Tauri app's single-instance plugin uses the session bus; without a private bus it could forward to the user's running instance and open a window in their session.
   - Private `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `XDG_CACHE_HOME` and `XDG_STATE_HOME` under a temp dir.
   - Copy the user's `~/.config/tauri-explorer/settings.json` (Everforest dark, `premiumTheme: true`) and their `themes/`/`layouts/` dirs, if present, into that private config. Never write to the real `~/.config`, `~/.local/share`, or the user's recovery storage.
   - Put stub `xdg-open`, `gio`, `gtk-launch`, `$EDITOR` and `$VISUAL` (scripts that log and exit 0) first on `PATH`.
4. **Leak monitor.**
   - Before anything starts, record the user's Hyprland client list with `hyprctl clients -j` (the one allowed read-only call, run with the user's real environment).
   - Run a background loop that rechecks it every second during the whole run. If any client appears whose PID belongs to your process tree, or whose class is `tauri-explorer-gpui`, `tauri-explorer`, `tauri-pr*` or `cage`, or whose title contains your fixture names, kill your process tree by PID immediately and abort.
   - The user's own `tauri-explorer` window, already present, is the baseline. Never touch it.
5. **Process hygiene.** Kill only PIDs you started, including the WebView's `--te-wayland-clipboard-owner-v1` helper child. Never `pkill -f` or `killall`. When done, remove the temp dirs.
6. **Before the real run, do a dry run with a trivial client** (for example a `foot` terminal if installed, or the GPUI binary itself) for 5 seconds, with the leak monitor on. Confirm with `grim` against the private socket that a capture works, and that the user's Hyprland client list is unchanged.

How the code meets them:

- Rule 1: `Sandbox.child_env` builds every child environment from
  `PATH`/`LANG`/`USER` plus explicit values (a private `HOME` too, holding the
  fixtures), and `assert_private_env` refuses forbidden variables, a
  non-private `XDG_RUNTIME_DIR`, or any XDG/HOME path in the real home's
  `.config`/`.local`. `hyprctl` appears only in `LeakMonitor._clients`.
- Rule 2: `Compositor` runs `cage -d` with those variables and the private
  runtime dir (0700). cage's own child is an inert `sleep`; apps are started
  separately, so they never inherit cage's `DISPLAY` for its lazy Xwayland,
  and no X client ever connects to it. The output is sized per scene
  (1600x1000 or 900x700, the scene sizes) by `parityctl mode`, since
  wlroots' headless outputs start at 1280x720 and have no size variable.
- Rule 3: the bus config lists one empty service dir; XDG dirs live under
  the temp root; the user's config is only read; stubs (logged to
  `logs/stubs.log`) come first on `PATH`; `GTK_USE_PORTAL=0`,
  `GDK_DEBUG=no-portals`, `NO_AT_BRIDGE=1`.
- Rule 4: `LeakMonitor` runs in a thread from before the first child to
  after the last kill, plus a synchronous check after each launch and
  capture. A failed `hyprctl` read also aborts (safety cannot be verified).
  The abort SIGKILLs every PID in the tree or carrying the run token and
  exits with status 3.
- Rule 5: `kill_launch`/`kill_pids` signal PIDs gathered from `/proc`
  ancestry and environment tokens; the clipboard owner helper inherits the
  token. The temp root is removed unless `--keep-tmp`.
- Rule 6: `--dry-run` (GPUI for 5 s in its jail, the jail check, the held
  input with one pointer step, a grim capture, the monitor on). Do it
  before the first real run on a machine and after any harness change.

Beyond the rules: the apps run in the `bwrap` jail above, so a click in a
Recycle Bin scene can only reach the sandbox's trash, and a jail that does
not hold (no new mount namespace, a host `/tmp`, an unexpected mount) aborts
the run. `parityctl` refuses to start with `HYPRLAND_INSTANCE_SIGNATURE` set
or without `WAYLAND_DISPLAY`, the hold included.

Hardening beyond the rules: if Hyprland is running for this user but the
launching shell lacks `HYPRLAND_INSTANCE_SIGNATURE` (tmux, ssh, an agent
shell), the run refuses to start (exit 3) unless `--no-leak-monitor` is
passed; any exception inside a monitor check aborts the run, and the main
loop aborts if the monitor thread has died. Every spawned child gets
`PR_SET_PDEATHSIG` (SIGKILL), so an OOM-killed orchestrator takes its cage
and apps with it; a second signal during cleanup is ignored. A scene whose
app crashed, never settled, or captured blank is recorded as an error
(exit 1, report still built) and its old images are removed, never reused.
On a machine without Hyprland the monitor has nothing to read and says so;
the environment rules still keep every child off the user's display.

## GitHub scenes (`gh-pr-*`)

Read-only, online. A scene's `env` of `HOST_GH_TOKEN` is replaced at launch by the host's `gh auth token` (child environment only, never written anywhere) and `ONLINE_ENV` empties the proxy variables that otherwise keep captures offline (the jail shares the host network). `fixtures.open_pr_head` picks an open PR's head branch on xnmp/tauri-explorer with `gh pr list` on the host. Never add a scene that creates, merges, approves or comments.
