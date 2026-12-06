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
import json
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import uuid
from datetime import date
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

import fixtures  # noqa: E402
import scenes as scene_defs  # noqa: E402
from sandbox import (  # noqa: E402
    Compositor, LeakMonitor, Sandbox, SafetyAbort, become_subreaper, capture_digest, kill_launch, kill_pids, kill_tree,
    reap_orphans, tagged,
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
    return argv, extra


def is_blank(png: Path) -> bool:
    from PIL import Image

    img = Image.open(png).convert("RGB").resize((64, 40))
    lo, hi = zip(*img.getextrema())
    return max(h - l for l, h in zip(lo, hi)) < 8


def wait_stable(comp: Compositor, scratch: Path, min_wait: float, timeout: float,
                interval: float = 0.6) -> tuple[Path, bool]:
    """Capture until two captures in a row match and are not blank.

    Returns the last capture and whether it settled before the timeout."""
    start = time.time()
    time.sleep(min_wait)
    prev = None
    i = 0
    while True:
        shot = scratch / f"probe-{i % 2}.png"
        i += 1
        comp.capture(shot)
        digest = capture_digest(shot)
        if digest == prev and not is_blank(shot):
            return shot, True
        prev = digest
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


def run_step(comp: Compositor, step: tuple, scratch: Path) -> None:
    kind, *rest = step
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
    elif kind == "settle":
        wait_stable(comp, scratch, 0.3, float(rest[0]) if rest else 6)
    else:
        raise ValueError(f"unknown step {step}")


def run_scene(app: str, binary: Path, scene: dict, sb: Sandbox, parityctl: Path, fixture_root: Path,
              out_dir: Path, base: dict, monitor: LeakMonitor) -> dict:
    w, h = scene.get("size", (1600, 1000))
    settings = {**base, **scene.get("settings", {}), **scene.get(f"settings_{app}", {})}
    sb.reset_profile()
    write_profile(sb, settings, fixture_root)
    start = fixture_root / scene.get("path", ".")
    steps = scene.get(app, scene.get("steps", []))
    result = {"scene": scene["name"], "app": app, "size": [w, h]}
    if steps is None:
        result["skipped"] = scene.get(f"why_{app}", "not reachable")
        return result
    scratch = sb.root / "scratch"
    scratch.mkdir(exist_ok=True)
    with Compositor(sb, parityctl, w, h) as comp:
        argv, extra = app_command(app, binary, sb, start)
        launch = uuid.uuid4().hex
        proc = sb.spawn(argv, comp.env(extra, launch), f"{app}-{scene['name']}.log")
        try:
            _, booted = wait_stable(comp, scratch, scene.get("boot_wait", 3.0), 45)
            monitor.check()
            for step in steps:
                run_step(comp, step, scratch)
            shot, settled = wait_stable(comp, scratch, scene.get("final_wait", 1.0), 12)
            monitor.check()
            # dbus-run-session outlives a crashed app (its shell waits on a
            # sleep), so ask whether any process of this launch is the app.
            alive = any(_comm(pid) in APP_COMMS for pid in tagged("PARITY_LAUNCH", launch))
            problems = [m for m, ok in (("never settled after launch", booted), ("capture unstable", settled),
                                        ("blank capture", not is_blank(shot)), ("app not running", alive)) if not ok]
            if problems:
                raise RuntimeError("; ".join(problems))
            out = out_dir / f"{scene['name']}--{app}.png"
            shutil.copyfile(shot, out)
            result["capture"] = out.name
        finally:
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
            for _ in range(5):
                time.sleep(1)
                monitor.check()
            shot = out_dir / "dryrun.png"
            comp.capture(shot)
            print(f"dry run capture: {shot} blank={is_blank(shot)}")
        finally:
            kill_launch(launch, proc.pid)


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--webview", type=Path, required=True, help="release Tauri binary (custom-protocol)")
    ap.add_argument("--gpui", type=Path, required=True, help="release explorer-gpui binary")
    ap.add_argument("--out", type=Path, default=REPO / "screenshots/feat/gpui-migration/parity" / date.today().isoformat())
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
            meta = {"scenes": scene_defs.describe(), "results": results}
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
