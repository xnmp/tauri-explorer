"""Read the WebView's DOM during a parity run (PARITY-DOM).

The release Tauri binary has no eval channel, so the harness starts it with
WebKitGTK's own remote inspector (`WEBKIT_INSPECTOR_HTTP_SERVER`, loopback
only), lists the page targets over HTTP and speaks the inspector protocol
over a WebSocket: `Runtime.evaluate` of a named probe expression, returned
by value. Probes only read (`getComputedStyle`, `getBoundingClientRect`,
`document.activeElement`); they never change the page.

A scene asks for probes with `dom_probes=[(name, when), ...]`, `when` being
"boot" (right after the launch settles) or "capture" (after the final
settle, the moment of the capture). Results land in the scene's `runs.json`
entry as `dom[when][name]`. A failed read is recorded as `{"error": ...}`
and never fails the scene: the inspector is a diagnostic, not a gate.

`python3 domprobe.py` runs the self-test against a fake inspector.
"""

from __future__ import annotations

import base64
import json
import os
import re
import socket
import struct
import time

# Every probe is a JS expression evaluating to a JSON-able value.
_HELPERS = """
const R = (e) => { if (!e) return null; const r = e.getBoundingClientRect();
  return {x: +r.x.toFixed(2), y: +r.y.toFixed(2), w: +r.width.toFixed(2), h: +r.height.toFixed(2)}; };
const CS = (e, props) => { if (!e) return null; const s = getComputedStyle(e);
  return Object.fromEntries(props.map((p) => [p, s.getPropertyValue(p)])); };
const D = (e) => !e ? null : e.tagName.toLowerCase() + (e.id ? '#' + e.id : '') +
  (e.className && typeof e.className === 'string' ? '.' + e.className.trim().split(/\\s+/).join('.') : '');
"""

PROBES: dict[str, str] = {
    # The tiles scroller, its scrollbar gutter, the tile grid's tracks and the
    # list's right edge against the preview dock's left edge (TILES pitch).
    "tile-track": """(() => {
      const vp = document.querySelector('.virtual-viewport, .tiles-scroller');
      const row = document.querySelector('.tile-row, .tile-panel-row');
      const dock = document.querySelector('.preview-dock');
      const tile = row && row.querySelector('.tile-item, .tile-panel-slot');
      const cols = row ? getComputedStyle(row).gridTemplateColumns : null;
      const tracks = cols ? cols.split(' ').filter(Boolean) : [];
      const vr = R(vp), dr = R(dock);
      return {
        viewport: vp && {el: D(vp), clientWidth: vp.clientWidth, offsetWidth: vp.offsetWidth,
          scrollHeight: vp.scrollHeight, clientHeight: vp.clientHeight,
          overflowsY: vp.scrollHeight > vp.clientHeight, rect: vr,
          style: CS(vp, ['scrollbar-gutter', 'overflow-y', 'padding-left', 'padding-right'])},
        row: row && {el: D(row), rect: R(row), gridTemplateColumns: cols, trackCount: tracks.length,
          trackWidth: tracks.length ? parseFloat(tracks[0]) : null, gap: CS(row, ['column-gap'])},
        tile: R(tile),
        dock: dr, listRight: vr && +(vr.x + vr.w).toFixed(2), dockLeft: dr && dr.x,
        listRightMinusDockLeft: vr && dr ? +(vr.x + vr.w - dr.x).toFixed(2) : null,
        devicePixelRatio: window.devicePixelRatio, innerWidth: window.innerWidth,
      };
    })()""",
    # The image container and the element the checker background paints on.
    "checker-origin": """(() => {
      const has = (e) => getComputedStyle(e).backgroundImage.includes('conic-gradient');
      const box = document.querySelector('.preview-image-container');
      const img = document.querySelector('.preview-image');
      let painter = null;
      for (let e = box; e && !painter; e = e.parentElement) if (has(e)) painter = e;
      const dock = document.querySelector('.preview-dock');
      return {
        container: box && {el: D(box), rect: R(box), style: CS(box, ['background-position', 'background-size',
          'background-origin', 'background-clip', 'background-repeat', 'padding-top', 'padding-right',
          'padding-bottom', 'padding-left', 'box-sizing'])},
        painter: painter && {el: D(painter), isContainer: painter === box, rect: R(painter),
          style: CS(painter, ['background-position', 'background-size', 'background-origin'])},
        painterAfter: box && getComputedStyle(box, '::before').backgroundImage !== 'none' ||
          box && getComputedStyle(box, '::after').backgroundImage !== 'none',
        image: R(img), dock: R(dock), devicePixelRatio: window.devicePixelRatio,
      };
    })()""",
    # Who holds focus, and whether :focus-visible matches it (empty-folder ring).
    "focus": """(() => {
      const a = document.activeElement;
      const ring = (e) => { if (!e) return null; const s = getComputedStyle(e);
        return {outline: s.outline, boxShadow: s.boxShadow}; };
      const list = document.querySelector('.virtual-viewport, .file-list, [data-region="list"]');
      return {
        activeElement: a && {tag: a.tagName.toLowerCase(), id: a.id || null,
          class: typeof a.className === 'string' ? a.className : null, role: a.getAttribute('role'),
          focusVisible: a.matches(':focus-visible'), focus: a.matches(':focus'), ring: ring(a)},
        documentHasFocus: document.hasFocus(), visibility: document.visibilityState,
        focusWithinList: list ? list.matches(':focus-within') : null, list: list && D(list),
        hasFocusVisibleAnywhere: [...document.querySelectorAll(':focus-visible')].map(D),
      };
    })()""",
    # The address bar and its pill: rects and the box model that centres the pill.
    "nav-pill": """(() => {
      const bar = document.querySelector('.navigation-bar');
      const pill = document.querySelector('.breadcrumbs-container');
      const box = ['height', 'padding-top', 'padding-bottom', 'border-top-width', 'border-bottom-width',
        'box-sizing', 'align-items', 'display', 'margin-top', 'margin-bottom', 'line-height'];
      const kids = bar ? [...bar.children].map((e) => ({el: D(e), rect: R(e),
        style: CS(e, ['height', 'margin-top', 'align-self'])})) : [];
      return {bar: bar && {el: D(bar), rect: R(bar), style: CS(bar, box)},
        pill: pill && {el: D(pill), rect: R(pill), style: CS(pill, box), parent: D(pill.parentElement),
          parentRect: R(pill.parentElement), parentStyle: CS(pill.parentElement, box)},
        children: kids,
        ancestors: (() => { const out = []; for (let e = bar && bar.parentElement; e && out.length < 8; e = e.parentElement)
          out.push({el: D(e), rect: R(e), style: CS(e, ['border-top-width', 'padding-top', 'margin-top', 'top'])}); return out; })(),
        devicePixelRatio: window.devicePixelRatio};
    })()""",
}


def expression(name: str) -> str:
    return f"(() => {{ {_HELPERS} return {PROBES[name]}; }})()"


def free_port() -> int:
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


# --- the inspector client -------------------------------------------------

def _http_get(port: int, path: str, timeout: float) -> str:
    with socket.create_connection(("127.0.0.1", port), timeout=timeout) as s:
        s.sendall(f"GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n".encode())
        chunks = []
        while chunk := s.recv(65536):
            chunks.append(chunk)
    return b"".join(chunks).decode("utf-8", "replace")


def targets(port: int, timeout: float = 2.0) -> list[str]:
    """WebSocket paths (`/socket/<connection>/<target>/<type>`) of the inspectable pages."""
    return re.findall(r"/socket/\d+/\d+/\w+", _http_get(port, "/", timeout))


class _Socket:
    def __init__(self, port: int, path: str, timeout: float):
        self.sock = socket.create_connection(("127.0.0.1", port), timeout=timeout)
        key = base64.b64encode(os.urandom(16)).decode()
        self.sock.sendall((f"GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\n"
                           f"Connection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n").encode())
        head = b""
        while b"\r\n\r\n" not in head:
            chunk = self.sock.recv(1)
            if not chunk:
                raise ConnectionError("inspector closed during the handshake")
            head += chunk
        if b" 101 " not in head.split(b"\r\n", 1)[0]:
            raise ConnectionError(f"websocket refused: {head.split(chr(13).encode(), 1)[0]!r}")

    def _read(self, n: int) -> bytes:
        buf = b""
        while len(buf) < n:
            chunk = self.sock.recv(n - len(buf))
            if not chunk:
                raise ConnectionError("inspector closed the socket")
            buf += chunk
        return buf

    def send(self, text: str) -> None:
        data = text.encode()
        head = bytes([0x81])
        if len(data) < 126:
            head += bytes([0x80 | len(data)])
        elif len(data) < 65536:
            head += bytes([0x80 | 126]) + struct.pack(">H", len(data))
        else:
            head += bytes([0x80 | 127]) + struct.pack(">Q", len(data))
        mask = os.urandom(4)
        self.sock.sendall(head + mask + bytes(b ^ mask[i % 4] for i, b in enumerate(data)))

    def recv(self) -> str:
        """The next complete text message (control frames are skipped)."""
        text = b""
        while True:
            b0, b1 = self._read(2)
            n = b1 & 0x7F
            if n == 126:
                n = struct.unpack(">H", self._read(2))[0]
            elif n == 127:
                n = struct.unpack(">Q", self._read(8))[0]
            payload = self._read(n)  # servers do not mask
            op = b0 & 0x0F
            if op == 0x8:
                raise ConnectionError("inspector closed the socket")
            if op in (0x9, 0xA):
                continue
            text += payload
            if b0 & 0x80:
                return text.decode("utf-8", "replace")

    def close(self) -> None:
        self.sock.close()


def evaluate(port: int, path: str, expr: str, timeout: float = 4.0):
    """`Runtime.evaluate(expr)` by value on one page target. Newer WebKit
    multiplexes the page behind the Target domain, older answers directly:
    the command is sent both ways and the first answer wins."""
    sock = _Socket(port, path, timeout)
    try:
        cmd = {"id": 1, "method": "Runtime.evaluate", "params": {"expression": expr, "returnByValue": True}}
        sock.send(json.dumps(cmd))
        sent_wrapped, target_id, direct_error = False, None, None
        deadline = time.time() + timeout
        while time.time() < deadline:
            try:
                msg = json.loads(sock.recv())
            except socket.timeout:
                msg = {}
            if msg.get("method") == "Target.targetCreated":
                info = msg["params"]["targetInfo"]
                if not info.get("isProvisional") and target_id is None:
                    target_id = info["targetId"]
            if target_id and not sent_wrapped:
                sent_wrapped = True
                sock.send(json.dumps({"id": 2, "method": "Target.sendMessageToTarget",
                                      "params": {"targetId": target_id, "message": json.dumps({**cmd, "id": 3})}}))
            if msg.get("method") == "Target.dispatchMessageFromTarget":
                msg = json.loads(msg["params"]["message"])
            if msg.get("id") == 1 and "error" in msg:
                # Newer WebKit has no Runtime domain on the connection itself:
                # wait for the page target's answer instead.
                direct_error = msg["error"].get("message", str(msg["error"]))
                continue
            if msg.get("id") in (1, 3):
                if "error" in msg:
                    raise RuntimeError(msg["error"].get("message", str(msg["error"])))
                res = msg["result"]
                if res.get("wasThrown"):
                    raise RuntimeError(str(res.get("result", {}).get("description", "probe threw")))
                return res["result"].get("value")
        if direct_error:
            raise RuntimeError(f"{direct_error} (and no page target answered)")
        raise TimeoutError("no answer from the inspector")
    finally:
        sock.close()


def read(port: int, names: list[str], timeout: float = 4.0) -> dict[str, object]:
    """Every named probe on the first page target; failures become `{"error": ...}`."""
    out: dict[str, object] = {}
    try:
        paths = targets(port)
        if not paths:
            raise LookupError("the inspector lists no page")
    except Exception as exc:
        return {n: {"error": f"no inspector: {exc!r}"} for n in names}
    for name in names:
        try:
            out[name] = evaluate(port, paths[0], expression(name), timeout)
        except Exception as exc:
            out[name] = {"error": repr(exc)}
    return out


def summary(name: str, value) -> str:
    """One log line per probe: the keys the parity questions turn on."""
    if not isinstance(value, dict) or "error" in value:
        return f"dom {name}: {value}"
    if name == "tile-track":
        v, r = value.get("viewport") or {}, value.get("row") or {}
        return (f"dom tile-track: clientWidth={v.get('clientWidth')} offsetWidth={v.get('offsetWidth')} "
                f"overflowsY={v.get('overflowsY')} gutter={(v.get('style') or {}).get('scrollbar-gutter')!r} "
                f"tracks={r.get('trackCount')}x{r.get('trackWidth')} listRight-dockLeft={value.get('listRightMinusDockLeft')}")
    if name == "checker-origin":
        c, p = value.get("container") or {}, value.get("painter") or {}
        s = c.get("style") or {}
        return (f"dom checker-origin: container={c.get('rect')} pos={s.get('background-position')!r} "
                f"size={s.get('background-size')!r} origin={s.get('background-origin')!r} "
                f"painter={p.get('el')} {p.get('rect')}")
    if name == "focus":
        a = value.get("activeElement") or {}
        return (f"dom focus: active={a.get('tag')}.{a.get('class')} id={a.get('id')} "
                f"focus-visible={a.get('focusVisible')} hasFocus={value.get('documentHasFocus')}")
    return f"dom {name}: {json.dumps(value)[:200]}"


# --- self-test ------------------------------------------------------------

def _selftest() -> None:
    import threading

    def serve(srv: socket.socket, wrapped: bool) -> None:
        conn, _ = srv.accept()
        req = conn.recv(4096)
        conn.sendall(b"HTTP/1.1 200 OK\r\n\r\n<a onclick=\"window.open('Main.html?ws=' + h + '/socket/1/2/Page')\">")
        conn.close()
        conn, _ = srv.accept()
        conn.recv(4096)
        conn.sendall(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\n\r\n")

        def frame(obj) -> bytes:
            d = json.dumps(obj).encode()
            return bytes([0x81, 126]) + struct.pack(">H", len(d)) + d if len(d) >= 126 else bytes([0x81, len(d)]) + d

        def client_msg() -> dict:
            b0, b1 = conn.recv(2)
            n = b1 & 0x7F
            n = struct.unpack(">H", conn.recv(2))[0] if n == 126 else n
            mask = conn.recv(4)
            data = b""
            while len(data) < n:
                data += conn.recv(n - len(data))
            return json.loads(bytes(b ^ mask[i % 4] for i, b in enumerate(data)))

        if wrapped:
            conn.sendall(frame({"method": "Target.targetCreated",
                                "params": {"targetInfo": {"targetId": "page-1", "isProvisional": False}}}))
            client_msg()  # the direct command, ignored
            wrap = client_msg()
            inner = json.loads(wrap["params"]["message"])
            reply = {"id": inner["id"], "result": {"result": {"value": {"ok": True, "pad": "x" * 300}}}}
            conn.sendall(frame({"method": "Target.dispatchMessageFromTarget", "params": {"message": json.dumps(reply)}}))
        else:
            cmd = client_msg()
            conn.sendall(frame({"id": cmd["id"], "result": {"result": {"value": {"ok": True, "pad": "x" * 300}}}}))
        conn.close()

    for wrapped in (False, True):
        srv = socket.socket()
        srv.bind(("127.0.0.1", 0))
        srv.listen(2)
        t = threading.Thread(target=serve, args=(srv, wrapped), daemon=True)
        t.start()
        got = read(srv.getsockname()[1], ["focus"], timeout=3)
        assert got["focus"]["ok"] is True and len(got["focus"]["pad"]) == 300, got
        srv.close()
    assert "error" in read(free_port(), ["focus"])["focus"]
    for name in PROBES:
        assert expression(name).count("(") == expression(name).count(")"), name
    print("domprobe self-test ok")


if __name__ == "__main__":
    _selftest()
