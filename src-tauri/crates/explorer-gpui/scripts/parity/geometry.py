"""Island geometry of a layout capture, and its diff (#2022).

`compare.py --geometry` measures the same features in the WebView capture
(the reference) and the GPUI one of every scene that names a layout, and
checks them against the scene's declared expectation (`scenes.py`'s `expect`):

    {"regions": ["sidebar", "pane"],          # islands, in reading order
     "stacks":  [["pane", "terminal"]],       # vertical neighbours to gap-check
     "rules":   ["sidebar|pane"]}             # flush layouts: lines, not islands

**Finding islands.** An island is found by its OUTLINE, never by its fill, so
a fill equal to the body (the user's sidebar: 24 against 25) is found like
any other. A *stroke pixel* is one that steps away from its neighbour on one
side and back again within two pixels (a thin line), by at least
`STROKE_MIN` summed channel levels on the outer step and `STROKE_STRONG` on
one of them (a shadow's gradient steps less); the same is done along the other
axis for horizontal lines. Glyph stems and icons make short runs; an island
edge makes a run of `MIN_EDGE_CSS` CSS pixels or more. A left and a right edge
over the same vertical span, plus a top and a bottom line that cover both
ends and a third of the span between them, make a candidate rectangle. A
candidate with another long edge inside it spanning most of its height (two
islands read as one) is dropped, and so is one that overlaps a larger
candidate (a context menu over the pane). Edges broken by a row painted over
the stroke (a selected row) are bridged only for islands the unbroken edges
did not already explain. The rest are named left to right by the expectation.
A capture whose island count differs from the expectation FAILS; a reference
island with no GPUI island overlapping it FAILS; a run in which nothing was
checked, or a scene with no expectation, FAILS.

**Checks per island** (device pixels; `scale` is zoom times device scale):

* **bounds**: each side's inner stroke edge, located sub-pixel (the centroid
  of the step between stroke and fill across the side's straight middle, so
  an antialiased stroke straddling two pixels does not move it), within
  `BOUNDS_TOL` plus `EDGE_NOISE` (1.25): 2 px off fails, 1 px passes;
* **gaps** between side-by-side islands and, per `stacks`, the upper island's
  bottom, the lower one's top and bottom, and the gap between them, with the
  same tolerance;
* **outside block** at each of the four corners: the pixels between the box
  corner and the arc of a 14 CSS px radius (a square from the corner, its far
  corner a pixel clear of the arc), whose mean must match the reference's
  within `COLOUR_TOL` per channel. A fill that reaches the box corner (a
  square-filled child) paints these pixels and fails wherever the fill
  differs from the body by more than the tolerance; against a body equal to
  the fill nothing is visible, so nothing can differ;
* **radius** at each of the four corners: each capture's diagonal from the
  corner's sub-pixel anchor (where the two sides' inner edges meet) is
  sampled bilinearly over the arc's neighbourhood, and the other capture's
  profile is shifted along it to best match the reference's. A radius r arc
  crosses the diagonal `r * (1 - 1/sqrt(2))` from the corner, so the shift
  divided by 0.29 is the radius difference in device pixels, which must be
  within `RADIUS_TOL` (1). Anchoring on the sub-pixel edges cancels the
  box's phase. After the alignment the profiles must still agree
  (`SHAPE_MAX`: RMS residual over the profile's contrast), so a corner whose
  shape differs (square, a missing stroke) fails even when a shift fits. A
  corner without contrast to align (no stroke edge, a flat profile) is
  UNMEASURED and fails closed;
* **fill** inside the island near its top and **stroke** (the row just
  outside the inner edge), within `COLOUR_TOL`, and the **shadow**: the body's
  brightness at fixed distances below the bottom edge, within `COLOUR_TOL`.
  The stroke's peak pixel depends on the box's phase (a sub-pixel shift
  changes it by a few levels), so this check expects captures of the same
  phase;
* the active tab's hole in the title strip (left, right, fill, shade).

Flush layouts (the Default theme) have no islands: `rules` names lines to
find in both captures, within `BOUNDS_TOL`: `sidebar|pane` is the long
vertical rule between them, `status bar top` the row where the bottom bar
starts.
"""

from __future__ import annotations

import numpy as np

BOUNDS_TOL = 1
COLOUR_TOL = 3
RADIUS_TOL = 1.0
EDGE_NOISE = 0.25  # alignment noise on top of BOUNDS_TOL
SHAPE_MAX = 0.35
STROKE_STRONG = 28.0
STROKE_MIN = 20.0
CONTRAST_MIN = 12.0
PIECE_MIN = 30
BRIDGE = 60
MIN_EDGE_CSS = 60
MIN_WIDTH_CSS = 40
ISLAND_RADIUS_CSS = 14
REACH = 8  # samples outside the stroke in an edge profile
DIAG = 1.0 - 1.0 / np.sqrt(2.0)  # diagonal crossing of a radius-r arc, in r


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


# ---------------------------------------------------------------- outlines

def stroke_mask(img: np.ndarray, axis: int) -> np.ndarray:
    """Pixels of thin lines running perpendicular to `axis` (1 = vertical
    lines found by steps along x, 0 = horizontal lines): a step into the
    pixel and another out of it, within two pixels (a stroke one or two
    pixels thick), the first at least `STROKE_MIN` (the outer edge; a shadow's gradient
    steps less), the second at least `STROKE_MIN` (half of it for a two
    pixel stroke), and one of them at least `STROKE_STRONG`."""
    d = np.abs(np.diff(img, axis=axis)).sum(-1).astype(np.float32)
    step = np.zeros(img.shape[:2], dtype=np.float32)
    if axis == 1:
        step[:, 1:] = d
        s0, s1, s2 = step[:, :-2], step[:, 1:-1], step[:, 2:]
    else:
        step[1:, :] = d
        s0, s1, s2 = step[:-2, :], step[1:-1, :], step[2:, :]
    out = np.zeros(img.shape[:2], dtype=bool)
    inner = (s0 >= STROKE_MIN) & (((s1 >= STROKE_MIN) & (np.maximum(s0, s1) >= STROKE_STRONG))
                                   | ((s2 >= STROKE_MIN / 2) & (np.maximum(s0, s2) >= STROKE_STRONG)))
    if axis == 1:
        out[:, :-2] = inner
    else:
        out[:-2, :] = inner
    return out


def vertical_runs(mask: np.ndarray, min_len: int, bridge: int = 0) -> list[tuple[int, int, int]]:
    """(x, y0, y1) of every column's long runs of stroke pixels: solid pieces
    (small gaps bridged) of at least `PIECE_MIN` pixels, joined across gaps of
    up to `bridge` pixels (a selected row painted over the stroke), kept when
    the result spans `min_len` with 85% of it stroke. Adjacent columns with
    the same span are one line (the first column is kept)."""
    runs: list[tuple[int, int, int]] = []
    for x in np.where(mask.sum(0) >= min_len * 0.8)[0]:
        ys = np.flatnonzero(mask[:, x])
        pieces = [p for p in np.split(ys, np.where(np.diff(ys) > 4)[0] + 1) if len(p) >= PIECE_MIN]
        merged: list[list[np.ndarray]] = []
        for p in pieces:
            if merged and p[0] - merged[-1][-1][-1] <= bridge:
                merged[-1].append(p)
            else:
                merged.append([p])
        for group in merged:
            span = group[-1][-1] - group[0][0] + 1
            if span >= min_len and sum(len(p) for p in group) >= 0.85 * span:
                runs.append((int(x), int(group[0][0]), int(group[-1][-1])))
    out: list[tuple[int, int, int]] = []
    for r in runs:
        if out and r[0] - out[-1][0] <= 1 and abs(r[1] - out[-1][1]) <= 3 and abs(r[2] - out[-1][2]) <= 3:
            continue
        out.append(r)
    return out


def _line_row(hmask: np.ndarray, x0: int, x1: int, rows: range) -> int | None:
    """The row among `rows` holding a line across x0..x1: stroke pixels
    cover both end stretches (just past the corners, where an inner
    feature such as the address pill has not started) almost fully and the
    span between at least a third. The first such row."""
    x0, x1 = max(0, x0), min(hmask.shape[1], x1)
    if x1 - x0 < 24:
        return None
    hits = [y for y in rows if 0 <= y < hmask.shape[0]
            and hmask[y, x0:x0 + 10].mean() >= 0.8 and hmask[y, x1 - 10:x1].mean() >= 0.8
            and hmask[y, x0:x1].mean() >= 0.33]
    if not hits:
        return None
    return hits[0]


def _candidate(vm_runs, hmask: np.ndarray, a, b, scale: float) -> dict | None:
    """The rectangle two vertical edges and the lines between them make."""
    r = int(ISLAND_RADIUS_CSS * scale)
    if b[0] - a[0] < MIN_WIDTH_CSS * scale:
        return None
    slack = r // 2 + 3
    if abs(a[1] - b[1]) > slack or abs(a[2] - b[2]) > slack:
        return None
    x0, x1 = a[0] + int(1.5 * r), b[0] - int(1.5 * r)
    y0, y1 = min(a[1], b[1]), max(a[2], b[2])
    top = _line_row(hmask, x0, x1, range(y0 - r - 3, y0 + 3))
    bottom = _line_row(hmask, x0, x1, range(y1 - 2, y1 + r + 4))
    if top is None or bottom is None or bottom - top < MIN_WIDTH_CSS * scale:
        return None
    # Two islands side by side read as one wide rectangle: its interior then
    # holds another long edge over most of its height.
    height = bottom - top
    for c in vm_runs:
        if a[0] + 2 < c[0] < b[0] - 2:
            overlap = min(c[2], bottom) - max(c[1], top)
            if overlap >= 0.8 * height:
                return None
    return {"left": a[0], "right": b[0], "top": top, "bottom": bottom}


def _overlap(p: dict, q: dict) -> bool:
    return not (p["right"] < q["left"] or q["right"] < p["left"] or p["bottom"] < q["top"] or q["bottom"] < p["top"])


def _area(p: dict) -> int:
    return (p["right"] - p["left"]) * (p["bottom"] - p["top"])


def _rects(runs, hmask: np.ndarray, scale: float) -> list[dict]:
    """The rectangles pairs of vertical edges make, overlays removed (a menu
    across the pane's edge overlaps a larger rectangle)."""
    cands = []
    for i, a in enumerate(runs):
        for b in runs[i + 1:]:
            c = _candidate(runs, hmask, a, b, scale)
            if c:
                cands.append(c)
    return [c for c in cands
            if not any(o is not c and _overlap(c, o) and _area(o) > _area(c) for o in cands)]


def find_islands(img: np.ndarray, scale: float) -> list[dict]:
    """Every island's outline rectangle, in reading order (rows of islands
    top to bottom, each left to right). Edges are taken as they are first;
    only then are edges broken by a row painted over the stroke bridged, for
    islands the exact edges did not already explain (bridging alone would
    join the sidebar's edge to the terminal's under it)."""
    vmask, hmask = stroke_mask(img, 1), stroke_mask(img, 0)
    min_len = int(MIN_EDGE_CSS * scale)
    keep = _rects(vertical_runs(vmask, min_len), hmask, scale)
    keep += [c for c in _rects(vertical_runs(vmask, min_len, BRIDGE), hmask, scale)
             if not any(_overlap(c, k) for k in keep)]
    keep.sort(key=lambda c: (c["top"], c["left"]))
    rows: list[list[dict]] = []
    for c in keep:
        if rows and c["top"] - rows[-1][0]["top"] <= 12 * scale:
            rows[-1].append(c)
        else:
            rows.append([c])
    return [c for row in rows for c in sorted(row, key=lambda c: c["left"])]


# ---------------------------------------------------------------- corners

def _bilinear(img: np.ndarray, x: float, y: float) -> np.ndarray:
    """The colour at continuous (x, y), pixel i's centre at i + 0.5."""
    fx, fy = x - 0.5, y - 0.5
    x0, y0 = int(np.floor(fx)), int(np.floor(fy))
    tx, ty = fx - x0, fy - y0
    h, w = img.shape[:2]

    def px(i, j):
        return img[min(max(j, 0), h - 1), min(max(i, 0), w - 1)]
    return (px(x0, y0) * (1 - tx) * (1 - ty) + px(x0 + 1, y0) * tx * (1 - ty)
            + px(x0, y0 + 1) * (1 - tx) * ty + px(x0 + 1, y0 + 1) * tx * ty)


def _side_profile(img: np.ndarray, side: str, box: dict) -> tuple[np.ndarray, np.ndarray]:
    """(coordinates ascending, colours) across one side's straight middle:
    the median over the middle third of the side, `REACH` pixels outside the
    stroke to a few inside, pixel centres at i + 0.5."""
    l, r, t, b = box["left"], box["right"], box["top"], box["bottom"]
    h, w = img.shape[:2]
    if side in ("left", "right"):
        y0, y1 = t + (b - t) // 3, t + 2 * (b - t) // 3
        xs = range(l - REACH, l + 6) if side == "left" else range(r - 5, r + REACH + 1)
        vals = [np.median(img[y0:y1, min(max(x, 0), w - 1)], axis=0) for x in xs]
    else:
        x0, x1 = l + (r - l) // 3, l + 2 * (r - l) // 3
        xs = range(t - REACH, t + 6) if side == "top" else range(b - 5, b + REACH + 1)
        vals = [np.median(img[min(max(y, 0), h - 1), x0:x1], axis=0) for y in xs]
    return np.array([x + 0.5 for x in xs]), np.stack(vals)


def side_shift(ref: np.ndarray, box_a: dict, other: np.ndarray, box_b: dict, side: str) -> float | None:
    """How far the other capture's `side` lies from the reference's, in
    device pixels along the side's normal (positive: right or down): the
    sub-pixel shift (within 3 px of the outlines' own offset) that best lays
    the other's edge profile (stroke and the body and fill around it) over
    the reference's. A least-squares match of
    the whole profile is linear in the box's phase for any antialiasing,
    where the position of one pixel or one step is not. None when the
    reference's profile has no stroke to align."""
    xa, pa = _side_profile(ref, side, box_a)
    xb, pb = _side_profile(other, side, box_b)
    if float(np.abs(np.diff(pa, axis=0)).sum(-1).max()) < CONTRAST_MIN:
        return None
    keep = np.abs(xa - xa[np.argmax(np.abs(np.diff(pa, axis=0)).sum(-1))]) <= 4.5
    # Searched around where the two outlines were found: a larger offset
    # (a pane that starts lower) reports as that offset, not as a clamp.
    centre = float(box_b[side] - box_a[side])
    best, best_err = centre, float("inf")
    for d in centre + np.arange(-3.0, 3.0001, 0.05):
        err = 0.0
        for c in range(3):
            err += float(np.mean((np.interp(xa[keep] + d, xb, pb[:, c]) - pa[keep, c]) ** 2))
        if err < best_err:
            best, best_err = float(d), err
    return best


def side_shifts(ref: np.ndarray, box_a: dict, other: np.ndarray, box_b: dict) -> dict | None:
    """`side_shift` of all four sides; None when any side is unmeasurable."""
    out = {s: side_shift(ref, box_a, other, box_b, s) for s in ("left", "right", "top", "bottom")}
    return None if any(v is None for v in out.values()) else out


def _diagonal(img: np.ndarray, anchor: tuple[float, float], corner: str, s: np.ndarray) -> np.ndarray:
    """Colours along the diagonal from the corner anchor inwards at offsets `s`."""
    sx, sy = (1, -1)[corner[1] == "r"], (1, -1)[corner[0] == "b"]
    return np.stack([_bilinear(img, anchor[0] + sx * t, anchor[1] + sy * t) for t in s])


def corner_shift(ref: np.ndarray, box: dict, other: np.ndarray, shifts: dict, corner: str,
                 scale: float) -> tuple[float, float] | None:
    """How far the other capture's corner arc sits from the reference's, as
    a radius difference in device pixels (positive: other is rounder), and
    the mismatch left after the best alignment (RMS residual over the
    profile's own contrast; near 0 for a matching corner shape).

    The diagonal from the reference's corner (the centre of its outline
    pixel) is compared with the other's from the same point moved by the two
    sides' measured shifts (`side_shifts`), which cancels the boxes' phase;
    the other's profile is then shifted along the diagonal to best match the
    reference's over the arc's neighbourhood. An arc of radius r crosses the
    diagonal at r*(1 - 1/sqrt(2)) from the corner, so the shift divided by
    that factor is the radius difference. None when the profile has no
    structure to align (unmeasured)."""
    sx, sy = shifts["left" if corner[1] == "l" else "right"], shifts["top" if corner[0] == "t" else "bottom"]
    pa = (box["left" if corner[1] == "l" else "right"] + 0.5, box["top" if corner[0] == "t" else "bottom"] + 0.5)
    pb = (pa[0] + sx, pa[1] + sy)
    arc = ISLAND_RADIUS_CSS * scale * DIAG
    s = np.arange(max(0.0, arc - 4.0), arc + 4.0, 0.1)
    p_ref = _diagonal(ref, pa, corner, s)
    contrast = float(np.ptp(p_ref, axis=0).sum())
    if contrast < CONTRAST_MIN:
        return None
    best, best_err = 0.0, float("inf")
    for d in np.arange(-3.0, 3.0001, 0.05):
        err = float(np.mean((_diagonal(other, pb, corner, s + d) - p_ref) ** 2))
        if err < best_err:
            best, best_err = float(d), err
    return best / DIAG, float(np.sqrt(best_err)) / contrast


def corner_block(img: np.ndarray, box: dict, corner: str, scale: float) -> np.ndarray:
    """The pixels between the box corner and the arc of a 14 CSS px radius:
    the square from the corner pixel whose far corner stays a pixel clear of
    the arc. Rounded corners leave body colour here, a square-filled child
    does not."""
    r = ISLAND_RADIUS_CSS * scale
    n = max(2, int(np.floor(r * DIAG)) - 1)
    x = box["left"] if corner[1] == "l" else box["right"] - n + 1
    y = box["top"] if corner[0] == "t" else box["bottom"] - n + 1
    return img[y:y + n, x:x + n]


# ---------------------------------------------------------------- measures

def _inner_row(img: np.ndarray, box: dict) -> int:
    """The image row of the top stroke's inner pixel: of the steps around
    the stroke, the one nearest the fill that is at least a quarter of the
    strongest (the stroke against the fill, whatever lies outside it)."""
    _, p = _side_profile(img, "top", box)
    step = np.abs(np.diff(p, axis=0)).sum(-1)
    lo = REACH - 3
    hi = min(len(step) - 1, REACH + 3)
    peak = float(step[lo:hi + 1].max())
    j = max((i for i in range(lo, hi + 1) if step[i] >= 0.25 * peak), default=REACH)
    return box["top"] - REACH + j


def measure(img: np.ndarray, box: dict, scale: float) -> dict:
    """An island's colours and four corner blocks, from its outline rectangle."""
    h = img.shape[0]
    l, r = box["left"], box["right"]
    cx0, cx1 = l + int((r - l) * 0.62), l + int((r - l) * 0.82)
    # Fill and stroke as medians along a column band clear of the corners
    # (a single pixel can land on a glyph or the outline's antialiasing):
    # the stroke is the top edge's inner pixel row, the fill a few rows below.
    row = _inner_row(img, box)
    fill = np.median(img[min(row + max(3, int(2.5 * scale)), h - 1), cx0:cx1], axis=0)
    stroke = np.median(img[min(max(row, 0), h - 1), cx0:cx1], axis=0)
    corners = {k: corner_block(img, box, k, scale) for k in ("tl", "tr", "bl", "br")}
    return {"box": box, "fill": [int(round(v)) for v in fill], "stroke": [int(round(v)) for v in stroke],
            "corners": corners, "band": (cx0, cx1)}


def shadow(img: np.ndarray, band: tuple[int, int], bottom: float, scale: float) -> list[int]:
    """The body's brightness at fixed distances below an island's bottom edge
    (continuous coordinate `bottom`), sampled across the column band."""
    col = _median_cols(img, *band)[:, None, :]
    return [int(round(float(_bilinear(col, 0.5, bottom + 1.5 + k).mean()))) for k in range(max(3, int(4 * scale)))]


def has_bar(img: np.ndarray, scale: float) -> bool:
    """Whether the capture shows a title row: down the window's left edge,
    the strip (or its pocket) gives way to the body within a few rows of
    the bar's base. Without one the edge is body from the top."""
    col = _median_cols(img, 1, 4)
    st = _steps(col)
    lo, hi = max(1, int(30 * scale)), min(len(col) - 1, int(60 * scale))
    return bool(hi > lo and st[lo:hi + 1].max() >= 6.0)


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


# ---------------------------------------------------------------- flush rules

def rule_sidebar_pane(img: np.ndarray, scale: float) -> int | None:
    """x of the longest vertical line, at least half the window's height."""
    runs_ = vertical_runs(stroke_mask(img, 1), int(img.shape[0] * 0.5))
    return max(runs_, key=lambda r: r[2] - r[1])[0] if runs_ else None


def rule_status_top(img: np.ndarray, scale: float) -> int | None:
    """y of the first row in the window's bottom tenth where most columns
    step: the status bar's top."""
    h = img.shape[0]
    d = np.abs(np.diff(img, axis=0)).sum(-1) >= 20
    for y in range(int(h * 0.9), h - 1):
        if d[y].mean() >= 0.6:
            return y + 1
    return None


RULES = {"sidebar|pane": rule_sidebar_pane, "status bar top": rule_status_top}


# ---------------------------------------------------------------- the diff

def _within(a, b, tol) -> bool:
    if a is None or b is None:
        return a is b
    if isinstance(a, list):
        return len(a) == len(b) and all(abs(x - y) <= tol for x, y in zip(a, b))
    return abs(a - b) <= tol


def _region(name: str, checks: dict) -> dict:
    return {"region": name, "checks": checks, "pass": bool(checks) and all(c[2] for c in checks.values())}


def _fail(name: str, why: str, a=None, b=None) -> dict:
    return _region(name, {why: (a, b, False)})


def _best_match(ref: dict, others: list[dict]) -> dict | None:
    """The GPUI island overlapping the reference island most."""
    def inter(o):
        w = min(ref["right"], o["right"]) - max(ref["left"], o["left"])
        h = min(ref["bottom"], o["bottom"]) - max(ref["top"], o["top"])
        return max(0, w) * max(0, h)
    best = max(others, key=inter, default=None)
    return best if best is not None and inter(best) > 0.3 * _area(ref) else None


def _unmeasured(name: str = "bounds") -> dict:
    return {name: ("measurable", "unmeasured", False)}


def _shift_check(ref_pos: float, shift: float) -> tuple:
    """A position (reference's outline pixel) against the other's, which is
    the reference's plus the measured shift."""
    return (round(float(ref_pos), 1), round(float(ref_pos + shift), 1), abs(shift) <= BOUNDS_TOL + EDGE_NOISE)


def _compare_islands(ref: np.ndarray, gpui: np.ndarray, scale: float, ra: dict, rb: dict, sh: dict | None) -> dict:
    """Every check of one island between the two captures."""
    if sh is None:
        checks = _unmeasured()
    else:
        checks = {k: _shift_check(ra["box"][k], sh[k]) for k in ("left", "right", "top", "bottom")}
    for k in ("tl", "tr", "bl", "br"):
        ba, bb = ra["corners"][k], rb["corners"][k]
        mean = lambda b: [int(round(v)) for v in b.reshape(-1, 3).mean(0)]
        same = ba.shape == bb.shape and float(np.abs(ba.mean((0, 1)) - bb.mean((0, 1))).max()) <= COLOUR_TOL
        checks[f"outside {k}"] = (mean(ba), mean(bb), same)
        shift = corner_shift(ref, ra["box"], gpui, sh, k, scale) if sh else None
        if shift is None:
            checks[f"radius {k}"] = ("measurable", "unmeasured", False)
        else:
            delta, residual = shift
            ok = abs(delta) <= RADIUS_TOL and residual <= SHAPE_MAX
            checks[f"radius {k}"] = (0.0, round(delta, 1) if residual <= SHAPE_MAX
                                     else f"{delta:.1f} (shape residual {residual:.2f})", ok)
    for k in ("fill", "stroke"):
        checks[k] = (ra[k], rb[k], _within(ra[k], rb[k], COLOUR_TOL))
    if sh:
        bottom = ra["box"]["bottom"] + 1.0
        sa, sb = shadow(ref, ra["band"], bottom, scale), shadow(gpui, rb["band"], bottom + sh["bottom"], scale)
        checks["shadow"] = (sa, sb, _within(sa, sb, COLOUR_TOL))
    return checks


def _gaps(names: list[str], a: list[dict], sh: list[dict | None]) -> list[dict]:
    """Gaps between side-by-side neighbours (islands sharing rows): the right
    island's left edge minus the left one's right, the other capture's from
    the measured shifts."""
    out = []
    for i in range(len(a) - 1):
        for j in range(i + 1, len(a)):
            p, q = a[i]["box"], a[j]["box"]
            if q["top"] <= p["bottom"] and p["top"] <= q["bottom"] and q["left"] > p["right"]:
                if sh[i] and sh[j]:
                    out.append(_region(f"gap {names[i]}|{names[j]}", {
                        "gap": _shift_check(q["left"] - p["right"], sh[j]["left"] - sh[i]["right"])}))
                else:
                    out.append(_region(f"gap {names[i]}|{names[j]}", _unmeasured("gap")))
                break
    return out


def _stacks(names: list[str], a: list[dict], sh: list[dict | None], stacks: list[list[str]]) -> list[dict]:
    """Vertical gaps between stacked islands: the upper island's bottom, the
    lower one's top and bottom, and the gap between them."""
    out = []
    for upper, lower in stacks:
        if upper not in names or lower not in names:
            out.append(_fail(f"stack {upper}/{lower}", "named"))
            continue
        i, j = names.index(upper), names.index(lower)
        if not (sh[i] and sh[j]):
            out.append(_region(f"stack {upper}/{lower}", _unmeasured("bounds")))
            continue
        u, lo = a[i]["box"], a[j]["box"]
        out.append(_region(f"stack {upper}/{lower}", {
            f"{upper} bottom": _shift_check(u["bottom"], sh[i]["bottom"]),
            f"{lower} top": _shift_check(lo["top"], sh[j]["top"]),
            f"{lower} bottom": _shift_check(lo["bottom"], sh[j]["bottom"]),
            "gap": _shift_check(lo["top"] - u["bottom"], sh[j]["top"] - sh[i]["bottom"])}))
    return out


def _islands_diff(ref: np.ndarray, gpui: np.ndarray, scale: float, names: list[str], stacks) -> list[dict]:
    fa, fb = find_islands(ref, scale), find_islands(gpui, scale)
    out: list[dict] = []
    if len(fa) != len(names) or len(fb) != len(names):
        out.append(_fail("islands", "count", f"{len(fa)} found in the reference",
                         f"{len(fb)} in GPUI, {len(names)} expected"))
        if len(fa) != len(names):
            return out
    ma, shifts = [], []
    for n, r in zip(names, fa):
        g = _best_match(r, fb)
        if g is None:
            out.append(_fail(n, "found", True, False))
            ma.append(None)
            shifts.append(None)
            continue
        m_ref, m_gpui = measure(ref, r, scale), measure(gpui, g, scale)
        sh = side_shifts(ref, r, gpui, g)
        ma.append(m_ref)
        shifts.append(sh)
        out.append(_region(n, _compare_islands(ref, gpui, scale, m_ref, m_gpui, sh)))
    if all(m is not None for m in ma):
        out += _gaps(names, ma, shifts) + _stacks(names, ma, shifts, stacks)
    return out


def _rules_diff(ref: np.ndarray, gpui: np.ndarray, scale: float, rules: list[str]) -> list[dict]:
    out = []
    for name in rules:
        fn = RULES.get(name)
        if fn is None:
            out.append(_fail(f"rule {name}", "known"))
            continue
        a, b = fn(ref, scale), fn(gpui, scale)
        out.append(_region(f"rule {name}", {"position": (a, b, a is not None and _within(a, b, BOUNDS_TOL))}))
    return out


def diff(ref: np.ndarray, gpui: np.ndarray, scale: float, expect: dict | None = None) -> dict:
    """Geometry of both captures and the per-feature verdicts, against the
    scene's `expect` ({"regions", "stacks", "rules"}). Without one, or with
    nothing to check, the scene FAILS."""
    regions: list[dict] = []
    if not expect or not (expect.get("regions") or expect.get("rules")):
        regions.append(_fail("expectation", "declared", None, None))
    else:
        if expect.get("regions"):
            regions += _islands_diff(ref, gpui, scale, list(expect["regions"]), expect.get("stacks", []))
        regions += _rules_diff(ref, gpui, scale, list(expect.get("rules", [])))
    ta = tab_hole(ref, scale) if has_bar(ref, scale) else None
    tb = tab_hole(gpui, scale) if has_bar(ref, scale) else None
    if ta or tb:
        checks = {}
        if ta and tb:
            for k in ("left", "right"):
                checks[k] = (ta[k], tb[k], _within(ta[k], tb[k], BOUNDS_TOL))
            for k in ("fill", "shade"):
                checks[k] = (ta[k], tb[k], _within(ta[k], tb[k], COLOUR_TOL))
        else:
            checks["found"] = (bool(ta), bool(tb), False)
        regions.append(_region("active tab", checks))
    return {"regions": regions, "pass": bool(regions) and all(r["pass"] for r in regions)}


def table(name: str, g: dict) -> str:
    """A plain-text table of one scene's checks."""
    lines = [f"{name}: {'PASS' if g['pass'] else 'FAIL'}"]
    for r in g["regions"]:
        bad = [k for k, c in r["checks"].items() if not c[2]]
        detail = "; ".join(f"{k} {c[0]} vs {c[1]}" for k, c in r["checks"].items() if not c[2])
        lines.append(f"  {r['region']:<22} {'pass' if r['pass'] else 'FAIL ' + ','.join(bad)}"
                     + (f"  ({detail})" if detail else ""))
    return "\n".join(lines)
