"""Reading the layout and the theme from captures, for both apps alike.

Click targets are found in a probe capture of the app at hand, never measured
by hand: the selected row by its selection bar (`--accent`, or
`--focus-stroke-outer` under the keyboard ring), the preview image as the
largest saturated region in the preview pane. The theme check compares a
capture's dominant colour with the theme the settings name (its CSS
`--background*` colours and `color-scheme`).

Pure functions over numpy arrays (H x W x 3, uint8 or float); `selftest()`
covers them on synthetic images (`python3 locate.py`, through uv).
"""

from __future__ import annotations

import re
from pathlib import Path

import numpy as np

HEX = re.compile(r"#([0-9a-fA-F]{6})\b")
RGB = re.compile(r"rgba?\(\s*(\d+)\s*,\s*(\d+)\s*,\s*(\d+)")
COMMENT = re.compile(r"/\*.*?\*/", re.S)


def theme_css(name: str, dirs: list[Path]) -> str | None:
    """The CSS defining `[data-theme="<name>"]`: a user theme file first (the
    private config's copy), then the app's built-in theme files."""
    needle = f'[data-theme="{name}"]'
    for d in dirs:
        if not d.is_dir():
            continue
        for f in sorted(d.glob("*.css")):
            text = f.read_text(errors="replace")
            if needle in text:
                return text
    return None


def theme_vars(css: str, name: str) -> dict[str, str]:
    """Custom properties and `color-scheme` of the theme's own blocks
    (`[data-theme="x"] {…}`, not its `:not(...)`/descendant variants)."""
    out: dict[str, str] = {}
    pattern = re.compile(r'\[data-theme="' + re.escape(name) + r'"\]\s*\{([^}]*)\}')
    for block in pattern.findall(COMMENT.sub("", css)):
        for decl in block.split(";"):
            if ":" not in decl:
                continue
            key, value = decl.split(":", 1)
            key = key.strip()
            if key.startswith("--") or key == "color-scheme":
                out.setdefault(key, value.strip())
    return out


def hex_rgb(value: str) -> tuple[int, int, int] | None:
    """The first colour in a CSS value: `#rrggbb`, or `rgb()`/`rgba()` with
    its alpha ignored (a near-opaque surface is close to its colour)."""
    m = HEX.search(value or "")
    if m:
        h = m.group(1)
        return int(h[0:2], 16), int(h[2:4], 16), int(h[4:6], 16)
    m = RGB.search(value or "")
    if m:
        return int(m.group(1)), int(m.group(2)), int(m.group(3))
    return None


def dominant(img: np.ndarray) -> tuple[int, int, int]:
    """The most common colour (quantized to 4 bits a channel, then averaged
    within that bin), which for a file manager is its main background."""
    px = np.asarray(img, dtype=np.uint8).reshape(-1, 3)
    q = (px >> 4).astype(np.int32)
    keys = (q[:, 0] << 8) | (q[:, 1] << 4) | q[:, 2]
    counts = np.bincount(keys, minlength=4096)
    top = int(counts.argmax())
    sel = px[keys == top].astype(np.float64).mean(0)
    return tuple(int(round(v)) for v in sel)  # type: ignore[return-value]


def luminance(rgb: tuple[int, int, int]) -> float:
    r, g, b = rgb
    return 0.299 * r + 0.587 * g + 0.114 * b


ALPHA = re.compile(r"rgba\(\s*\d+\s*,\s*\d+\s*,\s*\d+\s*,\s*([0-9.]+)\s*\)")


def background_colours(vars_: dict[str, str]) -> list[tuple[int, int, int]]:
    """The theme's `--background*` colours as the eye sees them: each one as
    written, plus each translucent one composited over each opaque one (a
    `--background-card` of `rgba(48, 75, 102, 0.3)` over a `#081420` solid
    paints about `#142435`, which a capture shows, not `#304b66`)."""
    plain: list[tuple[int, int, int]] = []
    translucent: list[tuple[tuple[int, int, int], float]] = []
    opaque: list[tuple[int, int, int]] = []
    for k, v in vars_.items():
        if not k.startswith("--background") or (c := hex_rgb(v)) is None:
            continue
        plain.append(c)
        m = ALPHA.search(v)
        a = float(m.group(1)) if m else 1.0
        if a >= 0.95:
            opaque.append(c)
        else:
            translucent.append((c, a))
    mixed = [
        tuple(int(round(a * f + (1 - a) * b)) for f, b in zip(c, base))
        for c, a in translucent
        for base in opaque
    ]
    return plain + mixed  # type: ignore[return-value]


def check_theme(img: np.ndarray, name: str, vars_: dict[str, str]) -> tuple[bool, str]:
    """Whether the capture shows the theme `name`: its dominant colour is
    light or dark as the theme's `color-scheme` says, and within 12 (max
    channel) of one of the theme's `--background*` colours when it lists
    any. Returns (ok, detail)."""
    dom = dominant(img)
    scheme = vars_.get("color-scheme", "").strip()
    dark = luminance(dom) < 128
    detail = f"theme {name!r} ({scheme or 'no color-scheme'}), capture dominant #{bytes(dom).hex()}"
    if scheme in ("dark", "light") and dark != (scheme == "dark"):
        return False, detail + f": a {'dark' if dark else 'light'} capture"
    backgrounds = background_colours(vars_)
    if backgrounds:
        nearest = min(max(abs(a - b) for a, b in zip(dom, c)) for c in backgrounds)
        if nearest > 12:
            listed = ", ".join("#" + bytes(c).hex() for c in backgrounds)
            return False, detail + f": no --background* colour near it ({listed})"
    return True, detail


def _near(img: np.ndarray, colour: tuple[int, int, int], tol: int) -> np.ndarray:
    return (np.abs(np.asarray(img, dtype=np.int32) - np.array(colour)).max(-1) <= tol)


def selection_bar(img: np.ndarray, colours: list[tuple[int, int, int]], x_from: int, x_to: int,
                  min_height: int = 28, tol: int = 40) -> tuple[int, int, int] | None:
    """The selected row's left bar between columns x_from..x_to: the leftmost
    vertical run of one of `colours`, 2-8 px wide and at least `min_height`
    tall (taller than any icon). Returns (x of its right edge, y centre,
    height), or None."""
    h, w = img.shape[:2]
    x_to = min(x_to, w)
    mask = np.zeros((h, max(0, x_to - x_from)), dtype=bool)
    for c in colours:
        mask |= _near(img[:, x_from:x_to], c, tol)
    best = None
    for x in range(mask.shape[1]):
        col = mask[:, x]
        # A rounded bar (the WebView's List pill) is shorter at its edge column.
        if col.sum() < min_height * 0.6:
            continue
        # Longest run in this column.
        y, run_start, best_run = 0, 0, (0, 0)
        while y < h:
            if col[y]:
                run_start = y
                while y < h and col[y]:
                    y += 1
                if y - run_start > best_run[1] - best_run[0]:
                    best_run = (run_start, y)
            y += 1
        top, bottom = best_run
        if bottom - top < min_height * 0.6:
            continue
        # Its width: neighbouring columns with the same run (judged on the
        # middle half, clear of a rounded end).
        quarter = (bottom - top) // 4
        mid = slice(top + quarter, bottom - quarter)
        width = 1
        while x + width < mask.shape[1] and mask[mid, x + width].mean() > 0.8:
            width += 1
        tall = max(int(mask[:, x + i].sum()) for i in range(width))
        if 2 <= width <= 8 and tall >= min_height and _row_fill_beside(img, x_from + x + width, top, bottom):
            best = (x_from + x + width, (top + bottom) // 2, bottom - top)
            break
    return best


def tile_bar(img: np.ndarray, colours: list[tuple[int, int, int]], x_from: int, x_to: int,
             tol: int = 40) -> tuple[int, int, int] | None:
    """The selected tile's bottom bar between columns x_from..x_to: Tiles
    mark selection with a horizontal accent bar, 2-6 px tall and 60-400 px
    wide, under the tile's tinted fill (`selection_bar` finds the Details
    and List rows' vertical bar instead). Returns (x centre, y of its top,
    width), or None."""
    h, w = img.shape[:2]
    x_to = min(x_to, w)
    mask = np.zeros((h, max(0, x_to - x_from)), dtype=bool)
    for c in colours:
        mask |= _near(img[:, x_from:x_to], c, tol)
    dom = np.array(dominant(img))
    for y in range(h):
        row = mask[y]
        x = 0
        while x < row.size:
            if not row[x]:
                x += 1
                continue
            start = x
            while x < row.size and row[x]:
                x += 1
            width = x - start
            if not 60 <= width <= 400:
                continue
            height = 1
            while y + height < h and mask[y + height, start:x].mean() > 0.8:
                height += 1
            if not 2 <= height <= 6 or (y > 0 and mask[y - 1, start:x].mean() > 0.8):
                continue
            above = np.asarray(img[max(0, y - 30):y - 4, x_from + start + 4:x_from + x - 4], dtype=np.int32)
            if above.size and (np.abs(above - dom).max(-1) > 4).mean() > 0.5:
                return (x_from + (start + x) // 2, y, width)
    return None


def _row_fill_beside(img: np.ndarray, x: int, top: int, bottom: int) -> bool:
    """A selection bar edges a selected row: just right of it, most of the
    run's height is tinted away from the window's main background (the
    selection fill), unlike an icon or a field's focus edge on bare ground."""
    strip = np.asarray(img[top:bottom, x + 2:x + 40], dtype=np.int32)
    if strip.size == 0:
        return False

    def apart(ground: np.ndarray) -> bool:
        tinted = (np.abs(strip - ground).max(-1) > 4).mean(axis=1) > 0.5
        return bool(tinted.mean() > 0.6)

    if apart(np.array(dominant(img))):
        return True
    # A dock tinted like the selection can outweigh the list's ground (a
    # 600px bottom dock at 150% leaves one row, preview-bottom-zoom150):
    # then the fill must stand apart from the ground just above and below.
    h = img.shape[0]
    if top < 4 or bottom + 4 > h:
        return False
    beside = [np.asarray(img[y, x + 2:x + 40], dtype=np.int32) for y in (top - 3, bottom + 2)]
    return all(apart(g) for g in beside)


def largest_colourful(img: np.ndarray, x_from: int, min_area: int = 4000) -> tuple[int, int, int, int] | None:
    """The bounding box (x, y, w, h) of the biggest saturated region right of
    x_from: a preview image among low-saturation chrome. Small icons fall
    under `min_area`."""
    a = np.asarray(img, dtype=np.int32)[:, x_from:]
    sat = (a.max(-1) - a.min(-1)) > 60
    h, w = sat.shape
    cell = 8
    gh, gw = h // cell, w // cell
    grid = sat[: gh * cell, : gw * cell].reshape(gh, cell, gw, cell).mean(axis=(1, 3)) > 0.5
    seen = np.zeros_like(grid)
    best = None
    for y in range(gh):
        for x in range(gw):
            if not grid[y, x] or seen[y, x]:
                continue
            stack, cells = [(y, x)], []
            seen[y, x] = True
            while stack:
                cy, cx = stack.pop()
                cells.append((cy, cx))
                for ny, nx in ((cy + 1, cx), (cy - 1, cx), (cy, cx + 1), (cy, cx - 1)):
                    if 0 <= ny < gh and 0 <= nx < gw and grid[ny, nx] and not seen[ny, nx]:
                        seen[ny, nx] = True
                        stack.append((ny, nx))
            if best is None or len(cells) > len(best):
                best = cells
    if not best or len(best) * cell * cell < min_area:
        return None
    ys = [c[0] for c in best]
    xs = [c[1] for c in best]
    return (x_from + min(xs) * cell, min(ys) * cell, (max(xs) - min(xs) + 1) * cell, (max(ys) - min(ys) + 1) * cell)


def selftest() -> None:
    bg = (242, 239, 228)
    accent = (32, 94, 166)
    img = np.zeros((300, 400, 3), dtype=np.uint8) + np.array(bg, dtype=np.uint8)
    img[40:60, 20:36] = accent            # an icon: too short
    img[120:165, 100:104] = accent        # the bar: 4 px wide, 45 tall
    img[120:165, 104:240] = (228, 226, 218)  # the selected row's fill
    img[200:245, 60:63] = accent          # a bar on bare ground: not a row
    img[10:200, 300:304] = (90, 90, 90)   # a grey divider: not the colour
    found = selection_bar(img, [accent], 0, 250)
    assert found == (104, 142, 45), found
    tiles = np.zeros((300, 400, 3), dtype=np.uint8) + np.array(bg, dtype=np.uint8)
    tiles[100:180, 150:270] = (228, 226, 218)  # the selected tile's fill
    tiles[180:183, 150:270] = accent           # its 3 px bottom bar
    tiles[40:60, 20:36] = accent               # an icon: too narrow
    assert tile_bar(tiles, [accent], 0, 400) == (210, 180, 120), tile_bar(tiles, [accent], 0, 400)
    tiles[100:180, 150:270] = bg                # a bar on bare ground: not a tile
    assert tile_bar(tiles, [accent], 0, 400) is None
    assert selection_bar(img, [(200, 0, 0)], 0, 250) is None
    img[50:150, 250:390] = np.array([(x * 7 % 255, 40, 200) for x in range(140)], dtype=np.uint8)[None, :, :]
    box = largest_colourful(img, 200)
    assert box is not None and abs(box[0] - 248) <= 8 and abs(box[1] - 48) <= 8, box
    vars_ = theme_vars('[data-theme="t"] { color-scheme: light; --background-solid: #f2efe4; --accent:#205ea6 }'
                       '[data-theme="t"]:not([data-premium="true"]) { --background-solid: #000000 }', "t")
    assert vars_["--background-solid"] == "#f2efe4" and vars_["color-scheme"] == "light", vars_
    assert check_theme(img, "t", vars_)[0]
    commented = theme_vars('[data-theme="c"] {\n  /* Backgrounds */\n  --background-mica: rgba(46, 52, 64, 0.96);\n}', "c")
    assert hex_rgb(commented["--background-mica"]) == (46, 52, 64), commented
    nord_like = np.zeros((40, 40, 3), dtype=np.uint8) + np.array((40, 40, 40), dtype=np.uint8)
    ok, why = check_theme(nord_like, "c", {**commented, "color-scheme": "dark"})
    assert not ok and "no --background" in why, "a same-scheme wrong theme fails: " + why
    rapture = {"color-scheme": "dark", "--background-solid": "#081420",
               "--background-card": "rgba(48, 75, 102, 0.3)"}
    card = np.zeros((40, 40, 3), dtype=np.uint8) + np.array((20, 37, 53), dtype=np.uint8)
    ok, why = check_theme(card, "rapture", rapture)
    assert ok, "a translucent card over the solid matches: " + why
    dark = np.zeros((100, 100, 3), dtype=np.uint8) + 30
    ok, why = check_theme(dark, "t", vars_)
    assert not ok and "dark capture" in why, why
    print("locate selftest ok")


if __name__ == "__main__":
    selftest()
