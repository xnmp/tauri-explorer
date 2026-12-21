"""The private, invisible display the parity harness runs both apps in.

Everything that keeps the harness off the user's screen lives here:

* children never inherit the caller's environment: `child_env` builds each one
  from an allow-list and `assert_private_env` refuses any forbidden variable;
* a headless `cage` with its own XDG_RUNTIME_DIR is the only display;
* every app runs under `dbus-run-session` on a private bus with no
  activatable services, and with private XDG config/data/cache/state dirs;
* every app runs in a `bwrap` mount namespace (`Sandbox.jail`) that shows
  only the system's read-only trees, a private /tmp and /run, the sandbox
  root and the app's binary, so trash discovery, which walks every mount,
  sees no topdir trash of the user's (HARNESS-T1); `assert_jailed` checks
  each app process's mounts and aborts the run otherwise;
* `LeakMonitor` re-reads the user's Hyprland client list every second and
  kills this process tree on the first sign of a leaked window;
* this process is a child subreaper, and every child carries a run token
  and a per-launch token in its environment, so helpers that fork, setsid
  or daemonize are still found (`tagged`) and killed. Kills are by PID only,
  never by name or pattern.
"""

from __future__ import annotations

import ctypes
import hashlib
import json
import os
import re
import shutil
import signal
import subprocess
import threading
import time
import uuid
from dataclasses import dataclass, field
from pathlib import Path

# Variables that would connect a child to the user's session.
FORBIDDEN_ENV = (
    "WAYLAND_DISPLAY",
    "DISPLAY",
    "HYPRLAND_INSTANCE_SIGNATURE",
    "HYPRLAND_CMD",
    "XDG_SESSION_TYPE",
    "DBUS_SESSION_BUS_ADDRESS",
    "XDG_CURRENT_DESKTOP",
)
ALLOWED_FROM_PARENT = ("PATH", "LANG", "USER")
LEAK_CLASSES = re.compile(r"^(tauri-explorer-gpui|tauri-explorer|tauri-pr.*|cage)$", re.I)
PR_SET_CHILD_SUBREAPER = 36
PR_SET_PDEATHSIG = 1


class SafetyAbort(RuntimeError):
    pass


def become_subreaper() -> None:
    libc = ctypes.CDLL(None, use_errno=True)
    if libc.prctl(PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0) != 0:
        raise SafetyAbort("prctl(PR_SET_CHILD_SUBREAPER) failed")


def _ppid_map() -> dict[int, int]:
    out: dict[int, int] = {}
    for entry in os.listdir("/proc"):
        if not entry.isdigit():
            continue
        try:
            stat = Path(f"/proc/{entry}/stat").read_text()
        except OSError:
            continue
        # The comm field may contain spaces; ppid follows the closing paren.
        rest = stat[stat.rfind(")") + 2 :].split()
        if len(rest) > 1:
            out[int(entry)] = int(rest[1])
    return out


def _hyprland_running() -> bool:
    """Whether a Hyprland instance of this user is up, whatever this shell's env says."""
    runtime = Path(f"/run/user/{os.getuid()}/hypr")
    return runtime.is_dir() and any(runtime.iterdir())


def descendants(root: int) -> list[int]:
    """Every live descendant of `root`, deepest first."""
    children: dict[int, list[int]] = {}
    for pid, ppid in _ppid_map().items():
        children.setdefault(ppid, []).append(pid)
    found: list[int] = []
    stack = list(children.get(root, []))
    while stack:
        pid = stack.pop()
        found.append(pid)
        stack.extend(children.get(pid, []))
    return list(reversed(found))


def tagged(key: str, value: str) -> list[int]:
    """PIDs whose environment carries KEY=VALUE.

    Every process the harness starts carries a run token and a per-launch
    token, and inherits them into whatever it spawns. That finds processes
    that left the tree: the release Tauri binary forks and setsids at start,
    so its window lives in a process no longer under dbus-run-session.
    """
    needle = f"{key}={value}".encode()
    me = os.getuid()
    found = []
    for entry in os.listdir("/proc"):
        if not entry.isdigit():
            continue
        try:
            if os.stat(f"/proc/{entry}").st_uid != me:
                continue
            env = Path(f"/proc/{entry}/environ").read_bytes().split(b"\0")
        except OSError:
            continue
        if needle in env:
            found.append(int(entry))
    return found


def kill_pids(collect, grace: float = 2.0) -> None:
    """SIGTERM, then SIGKILL, the PIDs `collect()` returns. PIDs only."""
    for sig in (signal.SIGTERM, signal.SIGKILL):
        pids = [p for p in collect() if p != os.getpid()]
        for pid in pids:
            try:
                os.kill(pid, sig)
            except OSError:
                pass
        deadline = time.time() + grace
        while time.time() < deadline:
            _reap(pids)
            pids = [p for p in collect() if p != os.getpid() and _alive(p)]
            if not pids:
                return
            time.sleep(0.05)
    _reap(collect())


def kill_tree(root: int, include_root: bool = True, grace: float = 2.0) -> None:
    kill_pids(lambda: descendants(root) + ([root] if include_root and _alive(root) else []), grace)


def kill_launch(token: str, root: int | None = None) -> None:
    """Kill every process of one launch: its tree and everything tagged."""
    def collect() -> list[int]:
        pids = set(tagged("PARITY_LAUNCH", token))
        if root is not None:
            pids |= set(descendants(root))
            if _alive(root):
                pids.add(root)
        return sorted(pids)

    kill_pids(collect)


def _alive(pid: int) -> bool:
    try:
        state = Path(f"/proc/{pid}/stat").read_text()
    except OSError:
        return False
    return state[state.rfind(")") + 2] != "Z"


# Direct children the orchestrator waits on itself (subprocess.run).
_WAITED_COMMS = {"hyprctl", "grim", "wtype", "parityctl", "dbus-run-sessio", "cage", "uv", "git", "gcc", "wayland-scanner",
                 "pkg-config", "oxipng"}


def reap_orphans() -> None:
    """Reap zombies of processes adopted as the subreaper (forked app
    halves, WebKit helpers), leaving children subprocess waits on alone."""
    me = str(os.getpid())
    for entry in os.listdir("/proc"):
        if not entry.isdigit():
            continue
        try:
            stat = Path(f"/proc/{entry}/stat").read_text()
        except OSError:
            continue
        comm = stat[stat.find("(") + 1 : stat.rfind(")")]
        rest = stat[stat.rfind(")") + 2 :].split()
        if rest[0] == "Z" and rest[1] == me and comm not in _WAITED_COMMS:
            try:
                os.waitpid(int(entry), os.WNOHANG)
            except ChildProcessError:
                pass


def _reap(pids) -> None:
    """Reap the given PIDs if they are zombie children of this process."""
    for pid in pids:
        try:
            os.waitpid(pid, os.WNOHANG)
        except ChildProcessError:
            pass


def _die_with_parent() -> None:
    """preexec_fn: SIGKILL this child if the orchestrator dies (an OOM kill
    or SIGKILL skips every cleanup path). Grandchildren that fork away
    still carry the env tokens for the next run's sweep."""
    libc = ctypes.CDLL(None, use_errno=True)
    libc.prctl(PR_SET_PDEATHSIG, signal.SIGKILL, 0, 0, 0)


# Scenes that read GitHub (GG2-R2) put this in their `env`; the harness swaps
# in the host's `gh auth token` for the one launch, in memory only.
HOST_GH_TOKEN = "@host-gh-token"
ONLINE_ENV = {k: "" for k in ("HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "http_proxy", "https_proxy", "all_proxy")}


def resolve_env(extra: dict[str, str]) -> dict[str, str]:
    """`extra` with HOST_GH_TOKEN replaced by the host's `gh auth token`.
    The token goes into the child's environment only: never a file, a log,
    argv or the report. Fails the scene when `gh` has no login."""
    out = dict(extra)
    for key, value in extra.items():
        if value == HOST_GH_TOKEN:
            done = subprocess.run(["gh", "auth", "token"], capture_output=True, text=True, timeout=15,
                                  stdin=subprocess.DEVNULL)
            token = done.stdout.strip()
            if done.returncode != 0 or not token:
                raise SafetyAbort("scene needs `gh auth token` on the host and it printed nothing")
            out[key] = token
    return out


def assert_private_env(env: dict[str, str], runtime_dir: Path, socket: str | None) -> None:
    for key in FORBIDDEN_ENV:
        if key == "WAYLAND_DISPLAY" and socket is not None and env.get(key) == socket:
            continue
        if key in env:
            raise SafetyAbort(f"child env carries {key}")
    if env.get("XDG_RUNTIME_DIR") != str(runtime_dir):
        raise SafetyAbort("child env XDG_RUNTIME_DIR is not the private dir")
    real_home = os.path.expanduser("~")
    for key in ("HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME", "XDG_STATE_HOME"):
        value = env.get(key, "")
        if not value or value == real_home or value.startswith(real_home + "/.config") or value.startswith(
            real_home + "/.local"
        ):
            raise SafetyAbort(f"child env {key}={value!r} is not private")


# System trees an app may see, read-only, inside its jail: the OS, its
# configuration and caches (NixOS keeps the store and the driver links under
# /nix and /run). Nothing under the user's home or another user mount.
JAIL_RO = ("/usr", "/etc", "/nix", "/var/cache/fontconfig", "/var/lib/dbus", "/run/current-system",
           "/run/opengl-driver")
JAIL_TOP_LINKS = ("/bin", "/sbin", "/lib", "/lib64")
# Kernel filesystems, whose submounts are the kernel's, not the user's.
JAIL_KERNEL = ("/proc", "/dev", "/sys")
# Private, empty and writable inside the jail.
JAIL_TMPFS = ("/tmp", "/var/tmp", "/run")


def _mount_points(pid: int) -> list[tuple[str, str]]:
    """(mount point, fs type) of every mount process `pid` sees."""
    out = []
    for line in Path(f"/proc/{pid}/mountinfo").read_text().splitlines():
        left, _, right = line.partition(" - ")
        point = left.split()[4].encode().decode("unicode_escape")
        out.append((point, right.split()[0]))
    return out


def _under(path: str, root: str) -> bool:
    return path == root or path.startswith(root.rstrip("/") + "/")


def assert_jailed(pids: list[int], sandbox_root: Path, binaries: list[Path]) -> None:
    """Every app process runs in a mount namespace that shows only the
    jail's mounts (HARNESS-T1): not ours, /tmp a fresh tmpfs, and no mount
    the jail did not make, so no user mount and no topdir trash of the
    user's. Fails closed."""
    if not pids:
        raise SafetyAbort("jail check: no app process to check")
    ours = os.readlink("/proc/self/ns/mnt")
    allowed_exact = {"/", str(sandbox_root), *(str(b) for b in binaries), *JAIL_TMPFS, *JAIL_RO}
    checked = 0
    for pid in pids:
        try:
            ns = os.readlink(f"/proc/{pid}/ns/mnt")
            mounts = _mount_points(pid)
        except OSError:
            continue  # exited since it was listed
        checked += 1
        if ns == ours:
            raise SafetyAbort(f"jail check: pid {pid} shares the harness's mount namespace (bwrap missing?)")
        fstype = {point: fs for point, fs in mounts}
        if fstype.get("/tmp") != "tmpfs":
            raise SafetyAbort(f"jail check: pid {pid} sees /tmp as {fstype.get('/tmp')!r}, not a private tmpfs")
        for point, _fs in mounts:
            if point in allowed_exact or any(_under(point, k) for k in (*JAIL_KERNEL, *JAIL_RO)):
                continue
            raise SafetyAbort(f"jail check: pid {pid} sees an unexpected mount {point!r}")
    if not checked:
        raise SafetyAbort("jail check: every app process exited before it could be checked")


@dataclass
class Sandbox:
    root: Path
    stub_log: Path = field(init=False)

    def __post_init__(self) -> None:
        self.root.mkdir(parents=True, exist_ok=True)
        os.chmod(self.root, 0o700)
        self.run = self.root / "run"
        self.home = self.root / "home"
        self.xdg = {k: self.root / "xdg" / k for k in ("config", "data", "cache", "state")}
        self.stubs = self.root / "stubs"
        self.logs = self.root / "logs"
        self.dbus_services = self.root / "dbus-services"
        for d in (self.run, self.home, self.stubs, self.logs, self.dbus_services, *self.xdg.values()):
            d.mkdir(parents=True, exist_ok=True)
        os.chmod(self.run, 0o700)
        self.stub_log = self.logs / "stubs.log"
        self.token = uuid.uuid4().hex
        self._write_stubs()
        self._write_dbus_config()
        (self.home / ".bashrc").write_text("PS1='\\W $ '\nunset PROMPT_COMMAND\n")

    def _write_stubs(self) -> None:
        for name in ("xdg-open", "gio", "gtk-launch", "parity-editor", "kde-open", "gnome-open", "exo-open"):
            p = self.stubs / name
            p.write_text(f'#!/bin/sh\necho "{name} $*" >> "{self.stub_log}"\nexit 0\n')
            p.chmod(0o755)

    def _write_dbus_config(self) -> None:
        # A session bus with no service directories: nothing can be
        # activated on it (no portals, no gvfs, no notification daemon).
        self.dbus_config = self.root / "dbus-session.conf"
        self.dbus_config.write_text(
            f"""<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:tmpdir={self.run}</listen>
  <auth>EXTERNAL</auth>
  <servicedir>{self.dbus_services}</servicedir>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
"""
        )

    def reset_profile(self) -> None:
        """Fresh config/data/state for one app launch (the cache persists)."""
        for key in ("config", "data", "state"):
            shutil.rmtree(self.xdg[key], ignore_errors=True)
            self.xdg[key].mkdir(parents=True)

    @property
    def config_dir(self) -> Path:
        return self.xdg["config"] / "tauri-explorer"

    def child_env(self, socket: str | None, extra: dict[str, str] | None = None,
                  launch: str | None = None) -> dict[str, str]:
        env = {k: os.environ[k] for k in ALLOWED_FROM_PARENT if k in os.environ}
        env["PATH"] = f"{self.stubs}:/usr/local/bin:/usr/bin:/bin"
        env["LANG"] = env.get("LANG", "C.UTF-8")
        env.update(
            HOME=str(self.home),
            XDG_RUNTIME_DIR=str(self.run),
            XDG_CONFIG_HOME=str(self.xdg["config"]),
            XDG_DATA_HOME=str(self.xdg["data"]),
            XDG_CACHE_HOME=str(self.xdg["cache"]),
            XDG_STATE_HOME=str(self.xdg["state"]),
            EDITOR=str(self.stubs / "parity-editor"),
            VISUAL=str(self.stubs / "parity-editor"),
            SHELL="/bin/bash",
            TERM="xterm-256color",
            NO_AT_BRIDGE="1",
            GTK_USE_PORTAL="0",
            GDK_DEBUG="no-portals",
            TZ="UTC",
            # Keep parity captures offline so WebView's daily GitHub update
            # check never pops a release toast into diff screenshots, while
            # exempting localhost/.localhost for Tauri's local stream protocol.
            HTTP_PROXY="http://127.0.0.1:1",
            HTTPS_PROXY="http://127.0.0.1:1",
            ALL_PROXY="http://127.0.0.1:1",
            NO_PROXY="localhost,127.0.0.1,.localhost",
            no_proxy="localhost,127.0.0.1,.localhost",
        )
        env["PARITY_HARNESS"] = self.token
        if launch is not None:
            env["PARITY_LAUNCH"] = launch
        if socket is not None:
            env["WAYLAND_DISPLAY"] = socket
        env.update(extra or {})
        assert_private_env(env, self.run, socket)
        return env

    def jail(self, argv: list[str], binary: Path) -> list[str]:
        """`argv` under bwrap (HARNESS-T1): a mount namespace holding the
        system's read-only trees, a private /tmp, /var/tmp and /run, the
        sandbox root (so its private XDG dirs, runtime dir with the cage and
        D-Bus sockets, fixtures and stubs keep their paths) and `binary`.

        The user's home and every user mount (a cloud drive, /data, the real
        /tmp with its `.Trash-$UID`) are absent, so trash discovery finds only
        the sandbox's home trash. Only the mount namespace is new: PIDs,
        network and the environment (tokens included) are unchanged, so
        `tagged` and the kills still find every process."""
        root = str(self.root.resolve())
        args = ["bwrap", "--die-with-parent"]
        for top in JAIL_TOP_LINKS:
            if os.path.islink(top):
                args += ["--symlink", os.readlink(top), top]
            elif os.path.isdir(top):
                args += ["--ro-bind", top, top]
        args += ["--proc", "/proc", "--dev", "/dev", "--dev-bind-try", "/dev/dri", "/dev/dri",
                 "--ro-bind", "/sys", "/sys"]
        for path in JAIL_TMPFS:
            args += ["--tmpfs", path]
        for path in JAIL_RO:
            args += ["--ro-bind-try", path, path]
        binary = binary.resolve()
        args += ["--bind", root, root, "--ro-bind", str(binary), str(binary), "--chdir", str(self.home),
                 "--"]
        return args + argv

    def spawn(self, argv: list[str], env: dict[str, str], log_name: str) -> subprocess.Popen:
        assert_private_env(env, self.run, env.get("WAYLAND_DISPLAY"))
        log = open(self.logs / log_name, "ab")
        return subprocess.Popen(
            argv,
            env=env,
            stdin=subprocess.DEVNULL,
            stdout=log,
            stderr=subprocess.STDOUT,
            start_new_session=True,
            close_fds=True,
            preexec_fn=_die_with_parent,
        )


class Compositor:
    """One headless cage at a given output size."""

    def __init__(self, sandbox: Sandbox, parityctl: Path, width: int, height: int):
        self.sb = sandbox
        self.parityctl = parityctl
        self.width, self.height = width, height
        self.proc: subprocess.Popen | None = None
        self.socket: str | None = None
        self.held: InputHold | None = None

    def __enter__(self) -> "Compositor":
        try:
            return self._start()
        except BaseException:
            self.__exit__()
            raise

    def _start(self) -> "Compositor":
        # A cage killed hard leaves its socket and lock; clear them so the
        # new cage's socket is the only one.
        for stale in self.sb.run.glob("wayland-*"):
            stale.unlink(missing_ok=True)
        before: set[str] = set()
        self.launch = uuid.uuid4().hex
        env = self.sb.child_env(
            None,
            launch=self.launch,
            extra={
                "WLR_BACKENDS": "headless",
                "WLR_LIBINPUT_NO_DEVICES": "1",
                "WLR_HEADLESS_OUTPUTS": "1",
                "WLR_RENDERER": "pixman",
            },
        )
        # cage's own child is an inert sleep; apps are started separately,
        # so they never inherit cage's DISPLAY for its lazy Xwayland.
        self.proc = self.sb.spawn(["cage", "-d", "--", "/usr/bin/sleep", "100000"], env, "cage.log")
        deadline = time.time() + 10
        while time.time() < deadline:
            new = [
                p.name
                for p in self.sb.run.glob("wayland-*")
                if not p.name.endswith(".lock") and p.name not in before and p.is_socket()
            ]
            if new:
                self.socket = sorted(new)[0]
                break
            if self.proc.poll() is not None:
                raise RuntimeError("cage exited at start; see logs/cage.log")
            time.sleep(0.05)
        else:
            raise RuntimeError("cage socket never appeared")
        self.ctl("mode", str(self.width), str(self.height))
        return self

    def env(self, extra: dict[str, str] | None = None, launch: str | None = None) -> dict[str, str]:
        return self.sb.child_env(self.socket, extra, launch)

    def hold_input(self, launch: str) -> "InputHold":
        """Start the scene's held keyboard and pointer (TILES-R1), tagged
        with the app's launch token so `kill_launch` ends it with the app."""
        if self.held is None:
            self.held = InputHold(self, launch)
        return self.held

    def release_input(self) -> None:
        if self.held is not None:
            self.held.close()
            self.held = None

    def ctl(self, *args: str) -> None:
        if args[0] == "pointer" and self.held is not None:
            # The scene's one pointer: no device churn between steps.
            self.held.pointer(*args[1:])
            return
        if args[0] == "pointer":
            args = ("pointer", str(self.width), str(self.height), *args[1:])
        subprocess.run([str(self.parityctl), *args], env=self.env(), check=True, timeout=30,
                       stdin=subprocess.DEVNULL)

    def wtype(self, *args: str) -> None:
        # Each wtype run uploads a fresh keymap; without the leading pause
        # clients drop the first key while they switch to it.
        subprocess.run(["wtype", "-s", "200", *args], env=self.env(), check=True, timeout=30,
                       stdin=subprocess.DEVNULL)

    def capture(self, out: Path) -> bytes:
        subprocess.run(["grim", "-t", "png", "-l", "1", str(out)], env=self.env(), check=True, timeout=30,
                       stdin=subprocess.DEVNULL)
        return out.read_bytes()

    def __exit__(self, *exc) -> None:
        self.release_input()
        if getattr(self, "launch", None) and self.proc is not None:
            kill_launch(self.launch, self.proc.pid)
            self.proc = None


class InputHold:
    """`parityctl hold`: one virtual keyboard and one virtual pointer for a
    whole scene (TILES-R1).

    The cage has no input devices of its own, so each one-shot wtype or
    `parityctl pointer` call used to be the seat's only keyboard or pointer:
    when it exited the seat lost that capability and wlroots sent
    wl_keyboard.leave / wl_pointer.leave. GPUI's window then went inactive
    (no caret) and dropped motion until a new enter. The hold keeps both
    capabilities; wtype still types (its own keymap), and every pointer step
    runs on the held pointer through the hold's stdin.

    Started before the app launches, so its window gets keyboard focus as
    it maps (PIX-1213b), and killed by PID with the app: it carries the
    app's launch token, and `close` ends it by its own PID.
    """

    def __init__(self, comp: Compositor, launch: str):
        self.comp = comp
        env = comp.env(launch=launch)
        assert_private_env(env, comp.sb.run, comp.socket)
        self.log = open(comp.sb.logs / "parityctl-hold.log", "ab")
        self.proc = subprocess.Popen(
            [str(comp.parityctl), "hold", str(comp.width), str(comp.height)],
            env=env,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=self.log,
            text=True,
            bufsize=1,
            start_new_session=True,
            close_fds=True,
            preexec_fn=_die_with_parent,
        )
        self._expect("ready", timeout=10)
        # A new pointer enters the window wherever cage's cursor sits (the
        # middle of the 1280x720 output cage started with), which would
        # hover a row in scenes without pointer steps. Park it on the
        # bottom-right pixel, the status bar's end, where neither app has a
        # hover target.
        self.pointer("move", str(comp.width - 1), str(comp.height - 1))

    def _expect(self, word: str, timeout: float) -> None:
        import select

        assert self.proc.stdout is not None
        ready, _, _ = select.select([self.proc.stdout], [], [], timeout)
        line = self.proc.stdout.readline().strip() if ready else ""
        if line != word:
            code = self.proc.poll()
            raise RuntimeError(f"parityctl hold: expected {word!r}, got {line!r} (exit {code}); "
                               "see logs/parityctl-hold.log")

    def pointer(self, *ops: str) -> None:
        assert self.proc.stdin is not None
        self.proc.stdin.write(" ".join(ops) + "\n")
        self.proc.stdin.flush()
        self._expect("ok", timeout=30)

    def close(self) -> None:
        try:
            if self.proc.stdin is not None:
                self.proc.stdin.close()
        except OSError:
            pass
        try:
            self.proc.wait(timeout=2)
        except subprocess.TimeoutExpired:
            pass
        kill_pids(lambda: [self.proc.pid] if _alive(self.proc.pid) else [])
        _reap([self.proc.pid])
        if self.proc.stdout is not None:
            self.proc.stdout.close()
        self.log.close()


def capture_digest(path: Path) -> str:
    return hashlib.sha1(path.read_bytes()).hexdigest()


class LeakMonitor(threading.Thread):
    """Polls the user's Hyprland client list; aborts on any leaked window.

    This is the harness's only use of the user's session: a read-only
    `hyprctl clients -j`, run with the caller's real environment.
    """

    def __init__(self, root_pid: int, token: str, markers: list[str], log: Path, interval: float = 1.0,
                 allow_unmonitored: bool = False):
        super().__init__(daemon=True, name="leak-monitor")
        self.root_pid = root_pid
        self.token = token
        self.markers = [m for m in markers if len(m) >= 8]
        self.log = log
        self.interval = interval
        self.stop_event = threading.Event()
        self.enabled = bool(os.environ.get("HYPRLAND_INSTANCE_SIGNATURE"))
        if not self.enabled and not allow_unmonitored and _hyprland_running():
            raise SafetyAbort(
                "Hyprland is running but HYPRLAND_INSTANCE_SIGNATURE is not set in this shell, so the leak "
                "monitor cannot read the client list. Run from a Hyprland shell, or pass --no-leak-monitor."
            )
        self.checks = 0
        self.baseline = self._clients() if self.enabled else []
        self.baseline_addresses = {c.get("address") for c in self.baseline}
        self.last: list[dict] = list(self.baseline)

    def _clients(self) -> list[dict]:
        out = subprocess.run(["hyprctl", "clients", "-j"], capture_output=True, text=True, timeout=10,
                             stdin=subprocess.DEVNULL)
        if out.returncode != 0:
            raise SafetyAbort(f"hyprctl clients failed: {out.stderr.strip()}")
        return json.loads(out.stdout)

    @staticmethod
    def summary(clients: list[dict]) -> list[dict]:
        # No titles: these lists are committed with the report, and the
        # user's window titles are private.
        return [{k: c.get(k) for k in ("address", "pid", "class")} for c in clients]

    def check(self) -> None:
        if not self.enabled:
            return
        try:
            self._check()
        except Exception as exc:  # any failure leaves the run unverified: fail closed
            self._abort(f"leak monitor check failed: {exc!r}", None)

    def _check(self) -> None:
        try:
            clients = self._clients()
        except Exception as exc:  # cannot verify safety -> abort
            self._abort(f"leak monitor could not read the client list: {exc}", None)
            return
        self.last = clients
        self.checks += 1
        tree = set(descendants(self.root_pid)) | {self.root_pid} | set(tagged("PARITY_HARNESS", self.token))
        for c in clients:
            if c.get("address") in self.baseline_addresses:
                continue
            title = c.get("title") or ""
            reasons = []
            if c.get("pid") in tree:
                reasons.append("pid in harness tree")
            if LEAK_CLASSES.match(c.get("class") or "") or LEAK_CLASSES.match(c.get("initialClass") or ""):
                reasons.append(f"class {c.get('class')!r}")
            if any(m in title for m in self.markers):
                reasons.append("fixture name in title")
            if reasons:
                self._abort(f"LEAK: {', '.join(reasons)}: {json.dumps(self.summary([c]))}", c)

    def _abort(self, message: str, client: dict | None) -> None:
        with open(self.log, "a") as f:
            f.write(f"{time.strftime('%H:%M:%S')} ABORT {message}\n")
        print(f"\n!!! {message}\n!!! killing the harness process tree and aborting", flush=True)
        for _ in range(20):
            pids = (set(descendants(self.root_pid)) | set(tagged("PARITY_HARNESS", self.token))) - {os.getpid()}
            if not pids:
                break
            for pid in pids:
                try:
                    os.kill(pid, signal.SIGKILL)
                except OSError:
                    pass
            time.sleep(0.1)
        os._exit(3)

    def run(self) -> None:
        while not self.stop_event.wait(self.interval):
            self.check()

    def stop(self) -> None:
        self.stop_event.set()
        self.join(timeout=15)
