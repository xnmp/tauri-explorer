"""Region-by-region geometry of a layout capture, and its diff (#2022).

`compare.py --geometry` measures the same features in the WebView capture
and the GPUI one of every scene that names a layout (`scenes.py`'s
`geometry` key) and checks them against tolerances:

* **bounds** of each panel (sidebar, panes, preview, terminal): the outer
  edge of its stroke on every side, in device pixels;
* **gaps** between neighbouring panels;
* **corner**: the top-left corner patch of each panel, matched against the
  reference's within a pixel's shift (`corner_match`), with the radius
  each capture's insets fit reported (CSS pixels);
* **fill** inside the panel near its top-left, and the **stroke** colour on
  its top edge;
* **shadow**: the body's brightness row by row down the gap under the panel
  (above the status bar), within ±3 levels;
* **tab**: the active tab's hole in the strip (left, right) and the strip
  shade beside it.

Panels are found in the WebView capture, the reference: a band through the
window's lower half is reduced to its per-column median (text rows drop out),
and runs of near-constant colour at least 24 CSS pixels wide are the panels'
interiors. Every edge is then located the same way in both captures: the
first strong colour step scanning from the body inwards, inside a window
around the reference's position. Measurements are in the capture's device
pixels; `scale` (zoom times device scale) converts CSS pixels.

Passing: bounds and gaps within ±1 device pixel, corners matching within a
pixel's shift, colours and the shadow's rows within ±3 levels.
"""

from __future__ import annotations

import numpy as np

BOUNDS_TOL = 1
COLOUR_TOL = 3


def _median_rows(img: np.ndarray, y0: int, y1: int) -> np.ndarray:
    """Per-column median over rows y0..y1: a horizontal profile."""
    y0, y1 = max(0, y0), min(img.shape[0], y1)
    return np.median(img[y0:y1], axis=0)


def _median_cols(img: np.ndarray, x0: int, x1: int) -> np.ndarray:
    """Per-row median over columns x0..x1: a vertical profile."""
    x0, x1 = max(0, x0), min(img.shape[1], x1)
    return np.median(img[:, x0:x1], axis=1)


def _steps(p: np.ndarray) -> np.ndarray:
    """Step size between neighbours (sum of channel deltas); step[i] is
    between p[i-1] and p[i] (step[0] = 0)."""
    d = np.abs(np.diff(p, axis=0)).sum(-1)
    return np.concatenate([[0.0], d])


def runs(p: np.ndarray, min_len: int, tol: float = 3.0) -> list[tuple[int, int, np.ndarray]]:
    """Maximal runs where each neighbour step stays within `tol`, at least
    `min_len` long: (start, end exclusive, median colour)."""
    st = _steps(p)
    out, start = [], 0
    for i in range(1, len(p) + 1):
        if i == len(p) or st[i] > tol:
            if i - start >= min_len:
                out.append((start, i, np.median(p[start:i], axis=0)))
            start = i
    return out


def edge(p: np.ndarray, start: int, stop: int, thresh: float = 6.0) -> int | None:
    """Scanning `p` from `start` towards `stop` (either direction), the
    first pixel past a step of at least `thresh` (sum of channel deltas)."""
    step = 1 if stop >= start else -1
    st = _steps(p)
    i = start
    while 0 < i < len(p) and (i - stop) * step <= 0:
        if step > 0 and st[i] >= thresh:
            return i
        if step < 0 and st[i] >= thresh:
            return i - 1
        i += step
    return None


def outline(p: np.ndarray, start: int, stop: int, share: float = 0.4) -> int | None:
    """Like `edge`, but the step must be at least `share` of the strongest
    step in the scanned window: a panel's outline against the body, not
    the gentle steps of a shadow's gradient or a one-row seam beside it."""
    lo, hi = sorted((max(1, start), min(len(p) - 1, stop)))
    if hi <= lo:
        return None
    peak = float(_steps(p)[lo:hi + 1].max())
    if peak < 8.0:
        return None
    return edge(p, start, stop, thresh=peak * share)


def corner_insets(img: np.ndarray, left: int, top: int, rows: int, fill: np.ndarray,
                  tol: float = 4.0) -> list[int]:
    """Per row below `top`: how far right of `left` the panel's fill begins
    (the rounded corner's inset plus the stroke): the first pixel from
    which three in a row are within `tol` of the fill. Stable in light and
    dark themes, where the stroke may barely differ from the fill or the
    shadowed body."""
    out = []
    for k in range(rows):
        y = top + k
        if y >= img.shape[0]:
            break
        row = img[y, left:left + rows * 2 + 3]
        near = np.abs(row - fill).max(-1) <= tol
        run = near[:-2] & near[1:-1] & near[2:]
        hit = np.where(run)[0]
        out.append(int(hit[0]) if len(hit) else rows * 2)
    return out


def corner_curve(insets: list[int]) -> list[int]:
    """The corner's own rows: from the second row (the first is the
    outline's antialiased top, which varies with sub-pixel phase) while
    the inset keeps falling; content below the corner (a sidebar row, a
    button) breaks the run and is dropped."""
    out: list[int] = []
    for v in insets[1:]:
        if out and v > out[-1] + 2:
            break
        out.append(v)
    return out


CORNER_LEVELS = 16
CORNER_SHARE = 0.97


def corner_match(ref: np.ndarray, other: np.ndarray, left: int, top: int, size: int) -> float:
    """How well `other`'s top-left corner patch matches `ref`'s, allowing
    the ±1 pixel shift the bounds allow: the best share of pixels within
    `CORNER_LEVELS` per channel. A radius one device pixel off moves the
    whole curve band, about one pixel per row, so it falls below
    `CORNER_SHARE`; antialiasing and a shadow's few levels do not."""
    y0, x0 = max(0, top - 2), max(0, left - 3)
    a = ref[y0:y0 + size, x0:x0 + size]
    best = 0.0
    for dy in (-1, 0, 1):
        for dx in (-1, 0, 1):
            ys, xs = y0 + dy, x0 + dx
            if ys < 0 or xs < 0:
                continue
            b = other[ys:ys + size, xs:xs + size]
            if b.shape != a.shape:
                continue
            ok = float((np.abs(a - b).max(-1) <= CORNER_LEVELS).mean())
            best = max(best, ok)
    return best


def fit_radius(insets: list[int], scale: float) -> float | None:
    """The radius (CSS px) whose circle best fits the corner's insets: the
    inset at row k of a radius-r corner is r - sqrt(r^2 - (r - k)^2), plus a
    constant stroke width, fitted together."""
    if not insets:
        return None
    ks = np.arange(len(insets), dtype=np.float64) + 0.5
    ins = np.asarray(insets, dtype=np.float64)
    best, best_err = None, float("inf")
    for r in np.arange(0.0, 30.0 * scale, 0.25):
        model = np.where(ks < r, r - np.sqrt(np.maximum(0.0, r * r - (r - ks) ** 2)), 0.0)
        for w in np.arange(0.0, 3.0 * scale, 0.5):
            err = float(np.abs(model + w - ins).mean())
            if err < best_err:
                best, best_err = r, err
    return None if best is None else round(float(best) / scale, 1)


def panels(img: np.ndarray, scale: float, top: int) -> list[tuple[int, int]]:
    """Interior spans of the panels a horizontal band through the lower half
    crosses: long runs that differ from the body at the window's edges."""
    h = img.shape[0]
    band = _median_rows(img, int(h * 0.55), int(h * 0.75))
    long = runs(band, int(24 * scale))
    body = np.median(np.concatenate([band[:2], band[-2:]]), axis=0)
    spans = [(a, b) for a, b, c in long if np.abs(c - body).max() > 2]
    # Merge spans split by a column-aligned feature (a scrollbar, a rule).
    merged: list[list[int]] = []
    for a, b in spans:
        if merged and a - merged[-1][1] <= int(4 * scale):
            merged[-1][1] = b
        else:
            merged.append([a, b])
    return [(a, b) for a, b in merged]


def measure(img: np.ndarray, spans: list[tuple[int, int]], scale: float, bar: int) -> list[dict]:
    """Each panel's bounds, corner, colours and shadow. Left, right and
    bottom are the first strong step leaving the reference interior
    (`spans`; the bottom scanned down from an empty band above the status
    bar), so the stroke's first pixel; the top is the first strong step
    scanning down from the body under the title bar (`bar`)."""
    h, w = img.shape[:2]
    band = _median_rows(img, int(h * 0.55), int(h * 0.75))
    out = []
    for a, b in spans:
        left = outline(band, a + 2, max(0, a - int(16 * scale)))
        right = outline(band, b - 3, min(w - 1, b + int(16 * scale)))
        if left is None or right is None:
            out.append({"found": False})
            continue
        # A column band clear of the corners, right of the middle (titles
        # and icons sit at the left).
        cx0 = left + int((right - left) * 0.62)
        cx1 = left + int((right - left) * 0.82)
        col = _median_cols(img, cx0, cx1)
        # Above the panel its shadow darkens the body a little each row;
        # the stroke is a much larger step.
        t = outline(col, bar + 2, bar + int(40 * scale))
        bt = edge(col, h - int(50 * scale), h - 1)
        if t is None or bt is None:
            out.append({"found": False, "left": left, "right": right})
            continue
        # Fill and stroke as medians along the same column band (a single
        # pixel can land on a glyph or the outline's antialiasing).
        fill = np.median(img[min(t + max(2, int(2 * scale)), h - 1), cx0:cx1], axis=0)
        # The stroke's row: of the first rows from the top edge, the one
        # furthest from the fill (an outline at a fractional zoom covers
        # its first row only partly).
        stroke = max((np.median(img[min(t + k, h - 1), cx0:cx1], axis=0) for k in range(3)),
                     key=lambda c: float(np.abs(c - fill).sum()))
        insets = corner_curve(corner_insets(img, left, t, int(16 * scale), fill))
        # The shadow below: the body's colour down the gap under the panel
        # (above the status bar, so its text never enters), row by row.
        below = col[bt + 1:bt + 1 + max(3, int(4 * scale))]
        shadow = [int(round(float(v))) for v in below.mean(-1)]
        out.append({
            "found": True,
            "left": left, "right": right, "top": t, "bottom": bt,
            "insets": insets,
            "radius_css": fit_radius(insets, scale),
            "fill": [int(round(v)) for v in fill],
            "stroke": [int(round(v)) for v in stroke],
            "shadow": shadow,
        })
    return out


def has_bar(img: np.ndarray, scale: float) -> bool:
    """Whether the capture shows a title row: down the window's left edge,
    the strip (or its pocket) gives way to the body within a few rows of
    the bar's base. Without one the edge is body from the top."""
    col = _median_cols(img, 1, 4)
    return edge(col, int(30 * scale), int(60 * scale)) is not None


def tab_hole(img: np.ndarray, scale: float) -> dict | None:
    """The active tab's hole in the strip: the run of the strip band whose
    colour is furthest from the shade at the bar's left end."""
    band = _median_rows(img, int(8 * scale), int(30 * scale))
    long = runs(band, int(30 * scale), tol=4.0)
    if not long:
        return None
    shade = band[2]
    # The tab's label and icon split its fill into runs; join neighbours of
    # one colour across such a gap.
    joined: list[tuple[int, int, np.ndarray]] = []
    for a, b, c in long:
        if joined and a - joined[-1][1] <= int(140 * scale) and float(np.abs(c - joined[-1][2]).max()) <= 3:
            joined[-1] = (joined[-1][0], b, joined[-1][2])
        else:
            joined.append((a, b, c))
    hole = max(joined, key=lambda r: float(np.abs(r[2] - shade).max()))
    if float(np.abs(hole[2] - shade).max()) <= 3:
        return None
    # Its extent is where the strip's shade stops and resumes on either
    # side (the tab's fillets included): its label and icon break its own
    # fill into runs, but never the shade.
    is_shade = [r for r in long if float(np.abs(r[2] - shade).max()) <= 4]
    before = [r[1] for r in is_shade if r[1] <= hole[0]]
    after = [r[0] for r in is_shade if r[0] >= hole[1]]
    left = max(before) if before else None
    right = min(after) if after else None
    return {"left": left, "right": right, "fill": [int(round(v)) for v in hole[2]],
            "shade": [int(round(v)) for v in shade]}


def _within(a, b, tol) -> bool:
    if a is None or b is None:
        return a is b
    if isinstance(a, list):
        return len(a) == len(b) and all(abs(x - y) <= tol for x, y in zip(a, b))
    return abs(a - b) <= tol


def diff(ref: np.ndarray, gpui: np.ndarray, scale: float) -> dict:
    """Geometry of both captures and the per-feature verdicts."""
    # The title row shows only with tabs to show (or window controls); its
    # active tab's hole says it is there.
    bar = int(round(38 * scale)) if has_bar(ref, scale) else 0
    spans = panels(ref, scale, bar)
    names = _names(len(spans))
    a, b = measure(ref, spans, scale, bar), measure(gpui, spans, scale, bar)
    regions = []
    for name, ra, rb in zip(names, a, b):
        checks = {}
        if ra.get("found") and rb.get("found"):
            for k in ("left", "right", "top", "bottom"):
                checks[k] = (ra[k], rb[k], _within(ra[k], rb[k], BOUNDS_TOL))
            # The corner patches themselves, within a pixel's shift; the
            # fitted radii are reported for reading.
            size = int(round(16 * scale)) + 4
            share = corner_match(ref, gpui, ra["left"], ra["top"], size)
            checks["corner"] = ([ra["radius_css"], round(share, 3)], rb["radius_css"],
                                share >= CORNER_SHARE)
            checks["fill"] = (ra["fill"], rb["fill"], _within(ra["fill"], rb["fill"], COLOUR_TOL))
            checks["stroke"] = (ra["stroke"], rb["stroke"], _within(ra["stroke"], rb["stroke"], COLOUR_TOL))
            checks["shadow"] = (ra["shadow"], rb["shadow"], _within(ra["shadow"], rb["shadow"], COLOUR_TOL))
        else:
            checks["found"] = (ra.get("found"), rb.get("found"), False)
        regions.append({"region": name, "checks": checks, "pass": all(c[2] for c in checks.values())})
    for i in range(len(spans) - 1):
        ra, rb = a[i], b[i]
        na, nb = a[i + 1], b[i + 1]
        if all(r.get("found") for r in (ra, rb, na, nb)):
            ga, gb = na["left"] - ra["right"], nb["left"] - rb["right"]
            regions.append({"region": f"gap {names[i]}|{names[i + 1]}",
                            "checks": {"gap": (ga, gb, _within(ga, gb, BOUNDS_TOL))},
                            "pass": _within(ga, gb, BOUNDS_TOL)})
    ta = tab_hole(ref, scale) if bar else None
    tb = tab_hole(gpui, scale) if bar else None
    if ta or tb:
        checks = {}
        if ta and tb:
            for k in ("left", "right"):
                checks[k] = (ta[k], tb[k], _within(ta[k], tb[k], BOUNDS_TOL))
            for k in ("fill", "shade"):
                checks[k] = (ta[k], tb[k], _within(ta[k], tb[k], COLOUR_TOL))
        else:
            checks["found"] = (bool(ta), bool(tb), False)
        regions.append({"region": "active tab", "checks": checks, "pass": all(c[2] for c in checks.values())})
    return {"regions": regions, "pass": all(r["pass"] for r in regions)}


def _names(n: int) -> list[str]:
    """Panels left to right: the sidebar first, then the pane(s), then a
    preview when there are three or more."""
    if n == 0:
        return []
    if n == 1:
        return ["pane"]
    if n == 2:
        return ["sidebar", "pane"]
    return ["sidebar"] + [f"pane {i + 1}" for i in range(n - 2)] + ["right panel"]


def table(name: str, g: dict) -> str:
    """A plain-text table of one scene's checks."""
    lines = [f"{name}: {'PASS' if g['pass'] else 'FAIL'}"]
    for r in g["regions"]:
        bad = [k for k, c in r["checks"].items() if not c[2]]
        detail = "; ".join(f"{k} {c[0]} vs {c[1]}" for k, c in r["checks"].items() if not c[2])
        lines.append(f"  {r['region']:<22} {'pass' if r['pass'] else 'FAIL ' + ','.join(bad)}"
                     + (f"  ({detail})" if detail else ""))
    return "\n".join(lines)
