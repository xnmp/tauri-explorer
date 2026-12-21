#!/usr/bin/env python3
"""Visual-parity harness: the WebView app and the GPUI shell, pixel for pixel.

Run through `run.sh`, which supplies Pillow and numpy via uv. Each scene
launches each app fresh in a private headless cage at the scene's size,
drives it to the scene's state with keys (wtype) and pointer input
(parityctl), captures the output with grim, then kills the app by PID.
`compare.py` turns the captures into the HTML report.

Safety (see README.md): no child ever sees the user's session; the leak
monitor aborts the run on any new client in the user's Hyprland session that
belongs to this tree or looks like ours.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import uuid
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

import domprobe  # noqa: E402
import fixtures  # noqa: E402
import locate  # noqa: E402
import scenes as scene_defs  # noqa: E402
from sandbox import (  # noqa: E402
    Compositor, LeakMonitor, Sandbox, SafetyAbort, assert_jailed, become_subreaper, capture_digest, kill_launch,
    kill_pids, kill_tree, reap_orphans, resolve_env, tagged,
)

CRATE = HERE.parents[1]
REPO = CRATE.parents[2]
LAVAPIPE = "/usr/share/vulkan/icd.d/lvp_icd.json"
USER_CONFIG = Path.home() / ".config" / "tauri-explorer"


def build_parityctl(sb: Sandbox) -> Path:
    out = sb.root / "tools"
    out.mkdir(exist_ok=True)
    env = {"PATH": "/usr/local/bin:/usr/bin:/bin", "HOME": str(sb.home), "LANG": "C"}
    sources = []
    for proto in sorted((HERE / "protocols").glob("*.xml")):
        stem = proto.stem
        subprocess.run(["wayland-scanner", "client-header", str(proto), str(out / f"{stem}-client-protocol.h")], check=True, env=env)
        subprocess.run(["wayland-scanner", "private-code", str(proto), str(out / f"{stem}-protocol.c")], check=True, env=env)
        sources.append(str(out / f"{stem}-protocol.c"))
    flags = subprocess.run(["pkg-config", "--cflags", "--libs", "wayland-client"], capture_output=True, text=True, check=True, env=env).stdout.split()
    binary = out / "parityctl"
    subprocess.run(["gcc", "-O2", f"-I{out}", "-o", str(binary), str(HERE / "parityctl.c"), *sources, *flags], check=True, env=env)
    return binary


def base_settings() -> dict:
    """The user's settings (theme, zoom, premium) plus harness-wide pins."""
    path = USER_CONFIG / "settings.json"
    settings = json.loads(path.read_text()) if path.exists() else {}
    # The shell keeps these panel widths in settings.json; the WebView keeps
    # them in its localStorage (`explorer-miller-width`,
    # `explorer-sidebar-width`), which the cage starts empty. Dropped, both
    # apps start at the same defaults (PIX-2(v): `millerWidth: 177.2`).
    for shell_only in ("millerWidth", "sidebarWidth"):
        settings.pop(shell_only, None)
    settings.update(scene_defs.BASE_OVERRIDES)
    return settings


def write_profile(sb: Sandbox, settings: dict, fixture_root: Path) -> None:
    cfg = sb.config_dir
    cfg.mkdir(parents=True, exist_ok=True)
    (cfg / "settings.json").write_text(json.dumps(settings, indent=2))
    for sub in ("themes", "layouts"):
        src = USER_CONFIG / sub
        if src.is_dir():
            shutil.copytree(src, cfg / sub, dirs_exist_ok=True)
    marks = [fixture_root, fixture_root / fixtures.REPO_NAME, fixture_root / fixtures.IMAGES_NAME]
    (cfg / "bookmarks.json").write_text(json.dumps([{"name": p.name, "path": str(p), "icon": "folder"} for p in marks]))
    (cfg / "gpui-state.json").write_text(json.dumps({"bookmarks": [str(p) for p in marks]}))


def seed_trash(sb: Sandbox, names: list[str], fixture_root: Path) -> None:
    """Entries in the sandbox's home trash (freedesktop layout), as if each
    had been trashed from the fixture root. The fixture itself is untouched."""
    trash = sb.xdg["data"] / "Trash"
    (trash / "files").mkdir(parents=True, exist_ok=True)
    (trash / "info").mkdir(parents=True, exist_ok=True)
    for name in names:
        (trash / "files" / name).write_text(f"{name}: a trashed parity fixture\n")
        (trash / "info" / f"{name}.trashinfo").write_text(
            f"[Trash Info]\nPath={fixture_root / name}\nDeletionDate=2026-12-01T10:00:00\n")


def app_command(app: str, binary: Path, sb: Sandbox, start: Path) -> tuple[list[str], dict[str, str]]:
    if app == "webview":
        extra = {
            "GDK_BACKEND": "wayland",
            "WEBKIT_DISABLE_DMABUF_RENDERER": "1",
            "LIBGL_ALWAYS_SOFTWARE": "1",
        }
    else:
        extra = {"VK_DRIVER_FILES": LAVAPIPE, "VK_ICD_FILENAMES": LAVAPIPE}
    # The release Tauri binary forks and exits its parent at start; the
    # trailing sleep keeps dbus-run-session, and so the private bus, alive.
    argv = ["dbus-run-session", "--config-file", str(sb.dbus_config), "--",
            "/bin/sh", "-c", '"$0" "$@"; exec /usr/bin/sleep 100000', str(binary), str(start)]
    # In the bwrap jail (HARNESS-T1): trash discovery walks every mount, and
    # outside it both apps listed the user's real topdir trashes.
    return sb.jail(argv, binary), extra


def check_jail(sb: Sandbox, launch: str, binary: Path) -> None:
    """Every process of this launch but bwrap itself and the input hold
    (the harness's own `parityctl`, started before the app) runs in the jail."""
    pids = [pid for pid in tagged("PARITY_LAUNCH", launch) if _comm(pid) not in ("bwrap", "parityctl")]
    assert_jailed(pids, sb.root.resolve(), [binary.resolve()])


def is_blank(png: Path) -> bool:
    from PIL import Image

    img = Image.open(png).convert("RGB").resize((64, 40))
    lo, hi = zip(*img.getextrema())
    return max(h - l for l, h in zip(lo, hi)) < 8


def caret_only(a: Path, b: Path) -> bool:
    """Two captures that differ only in a text caret's blink: every pixel
    that changed by more than 8/255 inside one box at most 6 px wide and
    60 px tall. A focused text field (the WebView's Settings search) never
    gives two identical captures otherwise, and WebKitGTK re-rasterises text
    under the dialog's backdrop with a few levels of noise between frames."""
    import numpy as np
    from PIL import Image

    x = np.asarray(Image.open(a).convert("RGB"), dtype=np.int16)
    y = np.asarray(Image.open(b).convert("RGB"), dtype=np.int16)
    if x.shape != y.shape:
        return False
    ys, xs = np.nonzero(np.abs(x - y).max(-1) > 8)
    if len(xs) == 0:
        return True
    return int(xs.max() - xs.min()) < 6 and int(ys.max() - ys.min()) < 60


def _changed_box(a: Path, b: Path):
    import numpy as np
    from PIL import Image

    x = np.asarray(Image.open(a).convert("RGB"), dtype=np.int16)
    y = np.asarray(Image.open(b).convert("RGB"), dtype=np.int16)
    ys, xs = np.nonzero(np.abs(x - y).max(-1) > 8)
    if len(xs) == 0:
        return None
    return int(xs.min()), int(xs.max()), int(ys.min()), int(ys.max())


def caret_ink(png: Path, box) -> float:
    """How far the pixels inside `box` stand out from the columns just
    beside it: high with a caret drawn there, low over plain background."""
    import numpy as np
    from PIL import Image

    img = np.asarray(Image.open(png).convert("RGB"), dtype=np.int16)
    x0, x1, y0, y1 = box
    h, w = img.shape[:2]
    side = [c for c in (x0 - 3, x1 + 3) if 0 <= c < w]
    if not side:
        return 0.0
    ring = img[y0:y1 + 1, side].reshape(-1, 3).mean(0)
    return float(np.abs(img[y0:y1 + 1, x0:x1 + 1] - ring).max(-1).mean())


def caret_on(comp: Compositor, scratch: Path, shot: Path, span: float = 1.3, step: float = 0.2) -> Path:
    """The settled capture with any blinking caret in its drawn phase.

    Two identical captures can both fall in a caret's hidden phase, and a
    window whose caret blinks (GPUI's, now that the held keyboard keeps it
    active: TILES-R1) would then be captured with or without its caret by
    chance. Watch for longer than one blink cycle; if a capture differs from
    the settled one only by a caret, keep whichever shows the caret."""
    chosen = scratch / "caret-on.png"
    shutil.copyfile(shot, chosen)
    for i in range(int(span / step)):
        time.sleep(step)
        probe = scratch / "caret-probe.png"
        comp.capture(probe)
        box = _changed_box(chosen, probe)
        if box is None:
            continue
        if not caret_only(chosen, probe):
            break  # not a caret: the settled capture stands
        if caret_ink(probe, box) > caret_ink(chosen, box):
            shutil.copyfile(probe, chosen)
        break
    return chosen


def masked_digest(path: Path, mask: list[tuple]) -> str:
    """The capture's digest with the (x, y, w, h) regions blanked: a scene's
    animated corner (a job card's spinner) must not stop it settling."""
    if not mask:
        return capture_digest(path)
    img = load(path).copy()
    for x, y, w, h in mask:
        img[y:y + h, x:x + w] = 0
    return hashlib.sha1(img.tobytes()).hexdigest()


def wait_stable(comp: Compositor, scratch: Path, min_wait: float, timeout: float,
                interval: float = 0.6, mask: list[tuple] = ()) -> tuple[Path, bool]:
    """Capture until two captures in a row match (or differ only by a
    blinking caret) and are not blank.

    Returns the last capture and whether it settled before the timeout."""
    start = time.time()
    time.sleep(min_wait)
    prev: Path | None = None
    prev_digest = None
    i = 0
    while True:
        shot = scratch / f"probe-{i % 2}.png"
        i += 1
        comp.capture(shot)
        digest = masked_digest(shot, mask)
        if prev is not None and not is_blank(shot) and (digest == prev_digest or (not mask and caret_only(prev, shot))):
            return shot, True
        prev, prev_digest = shot, digest
        if time.time() - start > timeout:
            return shot, False
        time.sleep(interval)


APP_COMMS = {"tauri-explorer", "explorer-gpui"}


def _comm(pid: int) -> str:
    try:
        return Path(f"/proc/{pid}/comm").read_text().strip()
    except OSError:
        return ""


def key_args(chord: str) -> list[str]:
    parts = chord.split("+")
    mods, key = parts[:-1], parts[-1]
    args: list[str] = []
    for m in mods:
        args += ["-M", m]
    args += ["-k", key]
    for m in reversed(mods):
        args += ["-m", m]
    return args


def load(png: Path):
    import numpy as np
    from PIL import Image

    return np.asarray(Image.open(png).convert("RGB"))


class Targets:
    """Click targets found in the app's own captures (`locate`), and the
    checks that the click landed where both apps were sent."""

    def __init__(self, colours: list[tuple[int, int, int]], failure_png: Path):
        self.colours = colours
        self.failure_png = failure_png  # the probe image a failed lookup leaves behind
        self.found: list[dict] = []
        self.problems: list[str] = []

    def selected_row(self, comp: Compositor, scratch: Path) -> tuple[int, int] | None:
        shot = scratch / "target.png"
        comp.capture(shot)
        img = load(shot)
        bar = locate.selection_bar(img, self.colours, 0, int(img.shape[1] * 0.6))
        if bar is not None:
            x, y, h = bar
            # Inside the row, on its name: past the bar, the icon and the gap.
            at = (x + 80, y)
            self.found.append({"target": "selected-row", "bar": [x, y, h], "click": list(at)})
            return at
        # Tiles: the selected tile's bottom bar; click its name, just above.
        tile = locate.tile_bar(img, self.colours, 0, int(img.shape[1] * 0.6))
        if tile is None:
            shutil.copyfile(shot, self.failure_png)
            self.problems.append(f"no selected row to click (no selection bar in the probe capture; saved as {self.failure_png.name})")
            return None
        x, y, w = tile
        at = (x, y - 16)
        self.found.append({"target": "selected-row", "tile": [x, y, w], "click": list(at)})
        return at

    def preview_image(self, comp: Compositor, scratch: Path) -> tuple[int, int] | None:
        shot = scratch / "target.png"
        comp.capture(shot)
        img = load(shot)
        box = locate.largest_colourful(img, int(img.shape[1] * 0.55))
        if box is None:
            shutil.copyfile(shot, self.failure_png)
            self.problems.append(f"no preview image to click (no saturated region in the preview pane; saved as {self.failure_png.name})")
            return None
        x, y, w, h = box
        at = (x + w // 2, y + h // 2)
        self.found.append({"target": "preview-image", "box": [x, y, w, h], "click": list(at)})
        return at

    def verify_selected_row(self, shot: Path) -> None:
        """The pointer went to the row the type-ahead selected: after the
        right-click the selection bar has not moved (a click on any other
        row would have selected it)."""
        # The last probe: `select_clicked` clicks the first row before the type-ahead.
        before = next((t for t in reversed(self.found) if t["target"] == "selected-row"), None)
        if before is None:
            return
        img = load(shot)
        if "tile" in before:
            tile = locate.tile_bar(img, self.colours, 0, int(img.shape[1] * 0.6))
            moved = tile is None or abs(tile[0] - before["tile"][0]) > 3 or abs(tile[1] - before["tile"][1]) > 3
            if moved:
                self.problems.append(f"the click moved the selection: tile {before['tile']} -> {tile}")
            else:
                before["verified"] = True
            return
        bar = locate.selection_bar(img, self.colours, 0, int(img.shape[1] * 0.6))
        if bar is None or abs(bar[1] - before["bar"][1]) > 3:
            self.problems.append(f"the click moved the selection: bar {before['bar']} -> {bar}")
        else:
            before["verified"] = True


def run_step(comp: Compositor, step: tuple, scratch: Path, targets: Targets | None = None) -> None:
    kind, *rest = step
    if kind in ("click_selected", "click_preview"):
        assert targets is not None
        at = (targets.selected_row if kind == "click_selected" else targets.preview_image)(comp, scratch)
        if at is not None:
            comp.ctl("pointer", "move", str(at[0]), str(at[1]), "click", rest[0] if rest else "left")
        return
    if kind == "key":
        for chord in rest:
            comp.wtype(*key_args(chord))
            time.sleep(0.25)
    elif kind == "type":
        comp.wtype("-d", "15", rest[0])
    elif kind == "wait":
        time.sleep(float(rest[0]))
    elif kind == "pointer":
        comp.ctl("pointer", *[str(x) for x in rest])
    elif kind == "park":
        comp.ctl("pointer", "move", str(comp.width - 1), str(comp.height - 1))
    elif kind == "settle":
        wait_stable(comp, scratch, 0.3, float(rest[0]) if rest else 6)
    else:
        raise ValueError(f"unknown step {step}")


THEME_DIRS_BUILTIN = REPO / "src" / "lib" / "themes"


def theme_of(settings: dict, sb: Sandbox) -> tuple[str, dict[str, str] | None]:
    """The theme the settings name and its CSS variables, from the private
    config's copy of the user's themes or the app's built-in ones."""
    name = str(settings.get("theme") or "dark")
    css = locate.theme_css(name, [sb.config_dir / "themes", THEME_DIRS_BUILTIN])
    return name, (locate.theme_vars(css, name) if css else None)


def read_dom(result: dict, port: int, probes: list[tuple[str, str]], when: str) -> None:
    """Read the scene's DOM probes due at `when` into `result["dom"][when][name]`
    and log one line each. A failed read is recorded, never raised."""
    names = [name for name, at in probes if at == when]
    if not names:
        return
    got = domprobe.read(port, names)
    result.setdefault("dom", {})[when] = got
    for name in names:
        print(f"[{result['scene']}] {when} {domprobe.summary(name, got[name])}", flush=True)


def run_scene(app: str, binary: Path, scene: dict, sb: Sandbox, parityctl: Path, fixture_root: Path,
              out_dir: Path, base: dict, monitor: LeakMonitor) -> dict:
    w, h = scene.get("size", (1600, 1000))
    settings = {**base, **scene.get("settings", {}), **scene.get(f"settings_{app}", {})}
    # A string setting may name a fixture file: "{fixture}" is the fixture root.
    settings = {k: v.replace("{fixture}", str(fixture_root)) if isinstance(v, str) else v
                for k, v in settings.items()}
    sb.reset_profile()
    write_profile(sb, settings, fixture_root)
    seed_trash(sb, scene.get("trash", []), fixture_root)
    start = Path(os.path.normpath(fixture_root / scene.get("path", ".")))  # a path may climb to the git lab
    steps = scene.get(app, scene.get("steps", []))
    result = {"scene": scene["name"], "app": app, "size": [w, h]}
    if steps is None:
        result["skipped"] = scene.get(f"why_{app}", "not reachable")
        return result
    scratch = sb.root / "scratch"
    scratch.mkdir(exist_ok=True)
    theme, theme_vars = theme_of(settings, sb)
    # PARITY-DOM: the WebView's own DOM through its loopback inspector.
    probes = scene.get("dom_probes", []) if app == "webview" else []
    inspector = domprobe.free_port() if probes else 0
    colours = [c for c in (locate.hex_rgb((theme_vars or {}).get(k, "")) for k in ("--accent", "--focus-stroke-outer")) if c]
    targets = Targets(colours, out_dir.parent / f"{scene['name']}--{app}--probe-failed.png")
    with Compositor(sb, parityctl, w, h) as comp:
        argv, extra = app_command(app, binary, sb, start)
        extra = {**extra, **resolve_env(scene.get("env", {}).get(app, {}))}
        launch = uuid.uuid4().hex
        # One keyboard and one pointer on the seat from before the app maps
        # until it is killed (TILES-R1), as a real session has: the window
        # gets keyboard focus as it maps, so the WebView's load-time script
        # focus is `:focus` at once and records its ring (PIX-1213b).
        comp.hold_input(launch)
        if inspector:
            extra = {**extra, "WEBKIT_INSPECTOR_HTTP_SERVER": f"127.0.0.1:{inspector}"}
        proc = sb.spawn(argv, comp.env(extra, launch), f"{app}-{scene['name']}.log")
        try:
            boot, booted = wait_stable(comp, scratch, scene.get("boot_wait", 3.0), 45)
            monitor.check()
            check_jail(sb, launch, binary)
            # The theme check reads the window before any overlay dims it.
            if theme_vars is None:
                theme_ok, theme_detail = False, f"theme {theme!r} not found in the user's themes or the app's"
            else:
                theme_ok, theme_detail = locate.check_theme(load(boot), theme, theme_vars)
            result["theme"] = theme_detail
            result["theme_name"] = theme
            read_dom(result, inspector, probes, "boot")
            if scene.get("clipboard_image"):
                # A real image on the cage's clipboard (the paste scenes): a
                # foreground wl-copy carrying this launch's token, so
                # kill_launch stops it with the app.
                image = fixture_root / scene["clipboard_image"]
                sb.spawn(["sh", "-c", 'exec wl-copy --foreground --type image/png < "$0"', str(image)],
                         comp.env({}, launch), f"clipboard-{app}-{scene['name']}.log")
                time.sleep(0.5)
            for step in steps:
                run_step(comp, step, scratch, targets)
            shot, settled = wait_stable(comp, scratch, scene.get("final_wait", 1.0), 12, mask=scene.get("mask", ()))
            if settled:
                shot = caret_on(comp, scratch, shot)
            monitor.check()
            if scene.get("verify") == "selected-row":
                targets.verify_selected_row(shot)
            read_dom(result, inspector, probes, "capture")
            if targets.found:
                result["targets"] = targets.found
            # dbus-run-session outlives a crashed app (its shell waits on a
            # sleep), so ask whether any process of this launch is the app.
            alive = any(_comm(pid) in APP_COMMS for pid in tagged("PARITY_LAUNCH", launch))
            problems = [m for m, ok in (("never settled after launch", booted), ("capture unstable", settled),
                                        ("blank capture", not is_blank(shot)), ("app not running", alive),
                                        (f"theme mismatch: {theme_detail}", theme_ok)) if not ok]
            problems += targets.problems
            if problems:
                raise RuntimeError("; ".join(problems))
            out = out_dir / f"{scene['name']}--{app}.png"
            shutil.copyfile(shot, out)
            result["capture"] = out.name
        finally:
            comp.release_input()
            kill_launch(launch, proc.pid)
            reap_orphans()
    return result


def dry_run(sb: Sandbox, parityctl: Path, gpui: Path, fixture_root: Path, out_dir: Path, monitor: LeakMonitor) -> None:
    """Safety rule 6: a trivial client for 5 s, then a capture."""
    write_profile(sb, base_settings(), fixture_root)
    with Compositor(sb, parityctl, 1600, 1000) as comp:
        argv, extra = app_command("gpui", gpui, sb, fixture_root)
        launch = uuid.uuid4().hex
        proc = sb.spawn(argv, comp.env(extra, launch), "dryrun-gpui.log")
        try:
            # The real run's path: the app in its jail, then the held input.
            time.sleep(2)
            monitor.check()
            check_jail(sb, launch, gpui)
            print("dry run jail: the app's mounts are the jail's")
            comp.hold_input(launch)
            comp.ctl("pointer", "move", "800", "500")
            print("dry run hold: keyboard and pointer held, a pointer step answered")
            for _ in range(3):
                time.sleep(1)
                monitor.check()
            shot = out_dir / "dryrun.png"
            comp.capture(shot)
            print(f"dry run capture: {shot} blank={is_blank(shot)}")
        finally:
            comp.release_input()
            kill_launch(launch, proc.pid)


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--webview", type=Path, required=True, help="release Tauri binary (custom-protocol)")
    ap.add_argument("--gpui", type=Path, required=True, help="release explorer-gpui binary")
    ap.add_argument("--out", type=Path,
                    default=REPO / "target-parity" / "reports" / time.strftime("%Y-%m-%d-%H%M%S"))
    ap.add_argument("--only", default="", help="comma-separated scene names")
    ap.add_argument("--apps", default="webview,gpui")
    ap.add_argument("--dry-run", action="store_true", help="safety dry run only")
    ap.add_argument("--keep-tmp", action="store_true")
    ap.add_argument("--no-leak-monitor", action="store_true",
                    help="allow a run with Hyprland up but unreadable from this shell (not recommended)")
    args = ap.parse_args()

    become_subreaper()
    # Background launches inherit SIGINT as ignored; take TERM, INT and HUP
    # explicitly so an interrupted run still runs its cleanup.
    def stop(signum, _frame):
        raise SystemExit(128 + signum)
    for sig in (signal.SIGTERM, signal.SIGINT, signal.SIGHUP):
        signal.signal(sig, stop)
    root = Path(tempfile.mkdtemp(prefix="parity-"))
    sb = Sandbox(root)
    out_dir = args.out / "raw"
    out_dir.mkdir(parents=True, exist_ok=True)
    print(f"sandbox: {root}\noutput:  {args.out}")
    try:
        monitor = LeakMonitor(os.getpid(), sb.token, fixtures.TITLE_MARKERS, args.out / "leak-monitor.log",
                              allow_unmonitored=args.no_leak_monitor)
    except SafetyAbort as exc:
        print(f"SAFETY ABORT: {exc}")
        shutil.rmtree(root, ignore_errors=True)
        return 3
    if not monitor.enabled:
        print("note: no Hyprland session in this environment; the leak monitor is idle")
    baseline = LeakMonitor.summary(monitor.baseline)
    (args.out / "clients-before.json").write_text(json.dumps(baseline, indent=1))
    monitor.start()
    results: list[dict] = []
    rc = 0
    try:
        parityctl = build_parityctl(sb)
        fixture_root = fixtures.build(sb.home)
        if args.dry_run:
            dry_run(sb, parityctl, args.gpui, fixture_root, args.out, monitor)
        else:
            base = base_settings()
            wanted = {s for s in args.only.split(",") if s}
            for scene in scene_defs.SCENES:
                if wanted and scene["name"] not in wanted:
                    continue
                for app in args.apps.split(","):
                    if monitor.enabled and not monitor.is_alive():
                        raise SafetyAbort("leak monitor thread died")
                    binary = args.webview if app == "webview" else args.gpui
                    t0 = time.time()
                    try:
                        r = run_scene(app, binary, scene, sb, parityctl, fixture_root, out_dir, base, monitor)
                    except SafetyAbort:
                        raise
                    except Exception as exc:  # one broken scene does not end the run
                        r = {"scene": scene["name"], "app": app, "error": repr(exc)}
                    r["seconds"] = round(time.time() - t0, 1)
                    print(json.dumps(r), flush=True)
                    results.append(r)
            meta = {"scenes": scene_defs.describe(), "results": results,
                    "zoom": base.get("zoomLevel", 100), "theme": base.get("theme", "dark")}
            prev = args.out / "runs.json"
            if prev.exists():
                # Merge with the earlier run by (scene, app), so a partial
                # rerun (--only, --apps) keeps the other results.
                fresh = {(r["scene"], r["app"]) for r in results}
                old = json.loads(prev.read_text())
                keep = [r for r in old.get("results", []) if (r["scene"], r["app"]) not in fresh]
                meta["results"] = keep + results
            # A capture this run failed to make must not fall back to an old image.
            for r in results:
                if "capture" not in r:
                    for kind in (r["app"], "diff"):
                        (args.out / "img" / f"{r['scene']}--{kind}.png").unlink(missing_ok=True)
            if any("error" in r for r in results):
                rc = 1
            prev.write_text(json.dumps(meta, indent=1))
    except SafetyAbort as exc:
        print(f"SAFETY ABORT: {exc}")
        rc = 3
    finally:
        # A second signal must not interrupt the cleanup.
        for sig in (signal.SIGTERM, signal.SIGINT, signal.SIGHUP):
            signal.signal(sig, signal.SIG_IGN)
        # Stop polling first so the final sweep cannot kill a hyprctl call.
        monitor.stop()
        kill_tree(os.getpid(), include_root=False)
        leftovers = tagged("PARITY_HARNESS", sb.token)
        if leftovers:
            print(f"killing leftover tagged processes: {leftovers}")
            kill_pids(lambda: tagged("PARITY_HARNESS", sb.token))
        monitor.check()
        after = LeakMonitor.summary(monitor.last)
        (args.out / "clients-after.json").write_text(json.dumps(after, indent=1))
        before_addr = {c["address"] for c in baseline}
        new = [c for c in after if c["address"] not in before_addr]
        print(f"leak monitor: {monitor.checks} checks; clients now {len(after)} (before {len(baseline)}); "
              f"new since start: {new or 'none'}; leftover harness processes: {tagged('PARITY_HARNESS', sb.token) or 'none'}")
        if not args.keep_tmp:
            shutil.rmtree(root, ignore_errors=True)
    return rc


if __name__ == "__main__":
    sys.exit(main())
