#!/usr/bin/env python3
"""Compares the launch times of builds of the native app (#2313).

Usage: startup-timing.py [--runs N] NAME=BINARY [NAME=BINARY ...]

Launches the builds in turn, so a slow spell of the machine hits all of them,
and prints the medians of the app's own `Startup:` log line. Each build gets
its own empty profile (on Windows all share the user's: known folders ignore the
environment); its first launch (cold driver caches) is reported alone.
The windows open on the current desktop.
"""
import os
import re
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

LINE = re.compile(r"Startup: ready=([\d.]+)ms window=([\d.]+)ms first-frame=([\d.]+)ms")
TIMEOUT = 30
# A machine's first launch may wait for a virus scan of the executable.
COLD_TIMEOUT = 120


def profile_env(home):
    env = dict(os.environ, HOME=home, USERPROFILE=home, TAURI_EXPLORER_LOG_STDOUT="1")
    env.update({"APPDATA": f"{home}/roaming", "LOCALAPPDATA": f"{home}/local"})
    for name in ("CONFIG", "DATA", "CACHE", "STATE"):
        env[f"XDG_{name}_HOME"] = f"{home}/{name.lower()}"
    return env


def launch(binary, home, folder, timeout):
    """One launch's (ready, window, first-frame), in ms; `None` if it logged none."""
    out = Path(home, "out.log")
    with open(out, "wb") as sink:
        app = subprocess.Popen([binary, folder], stdin=subprocess.DEVNULL, stdout=sink,
                               stderr=subprocess.STDOUT, env=profile_env(home))
    try:
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            found = LINE.search(out.read_text(errors="replace"))
            if found:
                return tuple(float(ms) for ms in found.groups())
            if app.poll() is not None:
                break
            time.sleep(0.05)
        print(f"{binary} logged no launch time:\n{out.read_text(errors='replace')[-3000:]}", file=sys.stderr)
        return None
    finally:
        app.kill()
        app.wait()
        time.sleep(0.5)


def main(args):
    runs = 20
    if args[:1] == ["--runs"]:
        runs, args = int(args[1]), args[2:]
    builds = [arg.split("=", 1) for arg in args]
    if not builds or any(len(build) != 2 for build in builds):
        raise SystemExit(__doc__)
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as root:
        folder = Path(root, "folder")
        folder.mkdir()
        for index in range(40):
            Path(folder, f"file {index}.txt").write_text(str(index))
        times = {name: [] for name, _ in builds}
        for run in range(runs + 1):
            for name, binary in builds:
                home = Path(root, name)
                # Windows expects these to exist: a launch without them never shows a frame.
                for part in ("roaming", "local"):
                    Path(home, part).mkdir(parents=True, exist_ok=True)
                times[name].append(launch(str(Path(binary).resolve()), str(home), str(folder),
                                          TIMEOUT if run else COLD_TIMEOUT))
    print(f"{'build':<12}{'cold frame':>12}{'ready':>10}{'window':>10}{'frame':>10}{'min':>10}{'max':>10}")
    for name, (cold, *launches) in times.items():
        warm = [launch for launch in launches if launch]
        if not warm:
            print(f"{name:<12}  every launch after the first failed")
            continue
        ready, window, frame = (sorted(column) for column in zip(*warm))
        print(f"{name:<12}{f'{cold[2]:.1f}' if cold else 'failed':>12}" + "".join(
            f"{ms:>10.1f}" for ms in (*map(statistics.median, (ready, window, frame)), frame[0], frame[-1]))
            + (f"  ({len(launches) - len(warm)} failed)" if len(warm) < len(launches) else ""))


if __name__ == "__main__":
    main(sys.argv[1:])
