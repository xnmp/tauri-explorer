#!/usr/bin/env python3
"""Turn a parity run's raw captures into scores, heatmaps and an HTML report.

For each scene with both captures (`raw/<scene>--webview.png`,
`raw/<scene>--gpui.png`, the same size since both fill the same output):

* SSIM over 8x8 windows on luminance (Wang et al. 2004 constants), reported
  as the mean; 1.0 is identical;
* the share of pixels whose max channel delta exceeds 24/255 ("changed");
* a heatmap: the WebView capture dimmed to grey with the per-pixel delta
  painted over it in a yellow-to-red ramp;
* the largest changed regions: 16px cells at least a fifth changed, split
  into connected components, the biggest boxed on the heatmap and listed
  with their pixel bounds.

Writes `<run>/report.html`, `<run>/scores.json` and optimized PNGs under
`<run>/img/`. Needs Pillow and numpy (run.sh supplies them).
"""

from __future__ import annotations

import argparse
import html
import json
import subprocess
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw

THRESH = 24
CELL = 16


def load(path: Path) -> np.ndarray:
    return np.asarray(Image.open(path).convert("RGB"), dtype=np.float32)


def ssim(a: np.ndarray, b: np.ndarray) -> tuple[float, np.ndarray]:
    """Mean SSIM on luminance, 8x8 non-overlapping windows, plus the map."""
    la = a @ np.array([0.299, 0.587, 0.114], dtype=np.float32)
    lb = b @ np.array([0.299, 0.587, 0.114], dtype=np.float32)
    h, w = la.shape
    h8, w8 = h - h % 8, w - w % 8
    def blocks(x: np.ndarray) -> np.ndarray:
        return x[:h8, :w8].reshape(h8 // 8, 8, w8 // 8, 8).swapaxes(1, 2).reshape(h8 // 8, w8 // 8, 64)
    xa, xb = blocks(la), blocks(lb)
    ma, mb = xa.mean(-1), xb.mean(-1)
    va, vb = xa.var(-1), xb.var(-1)
    cov = ((xa - ma[..., None]) * (xb - mb[..., None])).mean(-1)
    c1, c2 = (0.01 * 255) ** 2, (0.03 * 255) ** 2
    s = ((2 * ma * mb + c1) * (2 * cov + c2)) / ((ma**2 + mb**2 + c1) * (va + vb + c2))
    return float(s.mean()), s


def regions(mask: np.ndarray, limit: int = 8) -> list[dict]:
    """Connected changed areas on a CELL grid, largest first."""
    h, w = mask.shape
    gh, gw = (h + CELL - 1) // CELL, (w + CELL - 1) // CELL
    pad = np.zeros((gh * CELL, gw * CELL), dtype=bool)
    pad[:h, :w] = mask
    # A cell counts when a fifth of it changed: text shifted by a pixel or
    # two stays below that, solid fills and moved blocks do not.
    dil = pad.reshape(gh, CELL, gw, CELL).mean(axis=(1, 3)) > 0.2
    seen = np.zeros_like(dil)
    out = []
    for y in range(gh):
        for x in range(gw):
            if not dil[y, x] or seen[y, x]:
                continue
            stack = [(y, x)]
            seen[y, x] = True
            cells = []
            while stack:
                cy, cx = stack.pop()
                cells.append((cy, cx))
                for ny, nx in ((cy + 1, cx), (cy - 1, cx), (cy, cx + 1), (cy, cx - 1)):
                    if 0 <= ny < gh and 0 <= nx < gw and dil[ny, nx] and not seen[ny, nx]:
                        seen[ny, nx] = True
                        stack.append((ny, nx))
            ys, xs = zip(*cells)
            x0, y0 = min(xs) * CELL, min(ys) * CELL
            x1, y1 = min(w, (max(xs) + 1) * CELL), min(h, (max(ys) + 1) * CELL)
            changed = int(mask[y0:y1, x0:x1].sum())
            out.append({"x": x0, "y": y0, "w": x1 - x0, "h": y1 - y0, "changed_px": changed})
    out.sort(key=lambda r: -r["changed_px"])
    return out[:limit]


def heatmap(a: np.ndarray, delta: np.ndarray, boxes: list[dict]) -> Image.Image:
    grey = a.mean(-1, keepdims=True).repeat(3, -1) * 0.35
    t = np.clip(delta / 128.0, 0, 1)[..., None]
    ramp = np.concatenate([np.full_like(t, 255), 255 * (1 - t), np.zeros_like(t)], -1)
    alpha = np.clip(delta / 48.0, 0, 1)[..., None] * 0.9
    img = Image.fromarray((grey * (1 - alpha) + ramp * alpha).astype(np.uint8))
    d = ImageDraw.Draw(img)
    for i, r in enumerate(boxes):
        d.rectangle([r["x"], r["y"], r["x"] + r["w"] - 1, r["y"] + r["h"] - 1], outline=(80, 200, 255), width=2)
        d.text((r["x"] + 4, r["y"] + 3), str(i + 1), fill=(80, 200, 255))
    return img


def optimize(path: Path) -> None:
    try:
        subprocess.run(["oxipng", "-q", "-o", "2", "--strip", "safe", str(path)], check=False, timeout=120)
    except FileNotFoundError:
        pass


MAX_SHIFT = (24, 96)  # (dx, dy) search range in output pixels


def _lum(x: np.ndarray) -> np.ndarray:
    return x @ np.array([0.299, 0.587, 0.114], dtype=np.float32)


def _mad(a: np.ndarray, b: np.ndarray, dx: int, dy: int) -> float:
    """Mean absolute difference of a[y, x] and b[y + dy, x + dx] on the overlap."""
    h, w = a.shape
    ay0, ay1 = max(0, -dy), h - max(0, dy)
    ax0, ax1 = max(0, -dx), w - max(0, dx)
    return float(np.abs(a[ay0:ay1, ax0:ax1] - b[ay0 + dy : ay1 + dy, ax0 + dx : ax1 + dx]).mean())


def best_shift(a: np.ndarray, b: np.ndarray) -> tuple[int, int]:
    """The (dx, dy) that best lines GPUI's content up with the WebView's.

    The shells differ in chrome height (GPUI always draws its 38px title
    row), which offsets everything below it; a raw diff then paints the
    whole window. Searched coarse at 1/4 scale, refined at full scale.
    """
    la, lb = _lum(a), _lum(b)
    sa, sb = la[::4, ::4], lb[::4, ::4]
    mx, my = MAX_SHIFT[0] // 4, MAX_SHIFT[1] // 4
    coarse = min(((dx, dy) for dx in range(-mx, mx + 1) for dy in range(-my, my + 1)),
                 key=lambda d: _mad(sa, sb, *d))
    cands = [(coarse[0] * 4 + ex, coarse[1] * 4 + ey) for ex in range(-4, 5) for ey in range(-4, 5)]
    best = min(cands, key=lambda d: _mad(la, lb, *d))
    # Always the best shift: a bar for "clearly better" made a scene's score
    # jump when a theme change moved its MAD across it (PIX-H1).
    return best


def crop_aligned(a: np.ndarray, b: np.ndarray, dx: int, dy: int) -> tuple[np.ndarray, np.ndarray]:
    h, w = a.shape[:2]
    ay0, ay1 = max(0, -dy), h - max(0, dy)
    ax0, ax1 = max(0, -dx), w - max(0, dx)
    return a[ay0:ay1, ax0:ax1], b[ay0 + dy : ay1 + dy, ax0 + dx : ax1 + dx]


def compare_scene(raw: Path, img_dir: Path, name: str) -> dict | None:
    # Fresh captures live in raw/; a partial rerun (--only) leaves the other
    # scenes' captures as the lossless copies already in img/.
    def source(app: str) -> Path:
        fresh = raw / f"{name}--{app}.png"
        return fresh if fresh.exists() else img_dir / f"{name}--{app}.png"
    pa, pb = source("webview"), source("gpui")
    if not (pa.exists() and pb.exists()):
        return None
    a, b = load(pa), load(pb)
    if a.shape != b.shape:
        h, w = min(a.shape[0], b.shape[0]), min(a.shape[1], b.shape[1])
        a, b = a[:h, :w], b[:h, :w]
    raw_score, _ = ssim(a, b)
    raw_changed = float((np.abs(a - b).max(-1) > THRESH).mean())
    dx, dy = best_shift(a, b)
    a, b = crop_aligned(a, b, dx, dy)
    delta = np.abs(a - b).max(-1)
    mask = delta > THRESH
    score, _ = ssim(a, b)
    boxes = regions(mask)
    # Region coordinates in the WebView capture's frame.
    for r in boxes:
        r["x"] += max(0, -dx)
        r["y"] += max(0, -dy)
    for app, src in (("webview", pa), ("gpui", pb)):
        out = img_dir / f"{name}--{app}.png"
        if src != out:
            Image.open(src).convert("RGB").save(out, optimize=True)
            optimize(out)
    hm = img_dir / f"{name}--diff.png"
    local = [{**r, "x": r["x"] - max(0, -dx), "y": r["y"] - max(0, -dy)} for r in boxes]
    heatmap(a, delta, local).save(hm, optimize=True)
    optimize(hm)
    return {
        "scene": name,
        "ssim": round(score, 4),
        "changed_pct": round(100 * float(mask.mean()), 2),
        "shift": [dx, dy],
        "raw_ssim": round(raw_score, 4),
        "raw_changed_pct": round(100 * raw_changed, 2),
        "mean_delta": round(float(delta.mean()), 2),
        "regions": boxes,
    }


def keep_single(raw: Path, img_dir: Path, name: str) -> list[str]:
    """A scene with one capture (the other app skipped or failed): keep that
    capture in img/ (HARNESS-T2), since raw/ is deleted after the report.
    Returns the apps whose image img/ now holds."""
    kept = []
    for app in ("webview", "gpui"):
        fresh, out = raw / f"{name}--{app}.png", img_dir / f"{name}--{app}.png"
        if fresh.exists():
            Image.open(fresh).convert("RGB").save(out, optimize=True)
            optimize(out)
        if out.exists():
            kept.append(app)
    if len(kept) == 1:
        # No partner, so no heatmap: drop one an earlier pair left behind.
        (img_dir / f"{name}--diff.png").unlink(missing_ok=True)
    return kept


PAGE = """<!doctype html><html><head><meta charset="utf-8"><title>GPUI vs WebView visual parity — {date}</title>
<style>
body{{font:14px/1.45 Inter,system-ui,sans-serif;background:#1e2326;color:#d3c6aa;margin:0;padding:24px 32px}}
h1{{font-size:22px;margin:0 0 4px}} h2{{font-size:17px;margin:36px 0 6px;border-top:1px solid #374145;padding-top:18px}}
.meta{{color:#859289}} table{{border-collapse:collapse;margin:12px 0}} td,th{{padding:3px 10px;border-bottom:1px solid #374145;text-align:left}}
.row{{display:grid;grid-template-columns:1fr 1fr 1fr;gap:10px}} figure{{margin:0}} img{{width:100%;border:1px solid #374145;cursor:zoom-in}}
figcaption{{color:#859289;font-size:12px}} .score{{font-weight:600}} .bad{{color:#e67e80}} .mid{{color:#dbbc7f}} .good{{color:#a7c080}}
.notes{{background:#272e33;padding:8px 12px;border-radius:6px;white-space:pre-wrap}} code{{color:#83c092}}
.skip{{color:#e69875}}
</style></head><body>
<h1>GPUI vs WebView visual parity</h1>
<p class="meta">{date} · harness <code>src-tauri/crates/explorer-gpui/scripts/parity/</code> · headless cage, pixman, lavapipe · scores: SSIM (8px windows, luminance), % pixels with channel delta &gt; {thresh}/255. GPUI's capture is shifted by the (dx, dy) that best aligns it before diffing (its title row is always drawn), and the unaligned numbers are kept. Boxes on the heatmap are the largest changed regions, numbered by size; their coordinates are in the WebView capture.</p>
{summary}
{sections}
<script>document.querySelectorAll('img').forEach(i=>i.onclick=()=>window.open(i.src))</script>
</body></html>"""


def grade(s: float) -> str:
    return "good" if s >= 0.9 else "mid" if s >= 0.75 else "bad"


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("run", type=Path, help="run directory (holds raw/ and runs.json)")
    ap.add_argument("--findings", type=Path, help="optional JSON {scene: text} of hand-written findings")
    ap.add_argument("--compare-to", type=Path, help="an earlier run's scores.json: print the per-scene delta")
    ap.add_argument("--geometry", action="store_true",
                    help="measure layout geometry region by region in scenes that name a layout (geometry.py); "
                         "writes <run>/geometry.json and prints a pass/fail table")
    ap.add_argument("--zoom", type=float, default=None,
                    help="the captures' zoom (%%) for scenes without their own; default: the run's settings.json")
    args = ap.parse_args()
    raw = args.run / "raw"
    img = args.run / "img"
    img.mkdir(exist_ok=True)
    meta = json.loads((args.run / "runs.json").read_text())
    findings = json.loads(args.findings.read_text()) if args.findings and args.findings.exists() else {}
    by_scene: dict[str, dict] = {}
    for r in meta["results"]:
        by_scene.setdefault(r["scene"], {})[r["app"]] = r
    scores = []
    sections = []
    for s in meta["scenes"]:
        name = s["name"]
        res = compare_scene(raw, img, name)
        runs = by_scene.get(name, {})
        skipped = {app: r.get("skipped") or r.get("error") for app, r in runs.items() if r.get("skipped") or r.get("error")}
        if res:
            res["title"] = s["title"]
            res["theme"] = meta.get("theme")
            scores.append(res)
        single = [] if res else keep_single(raw, img, name)
        body = [f'<h2 id="{name}">{html.escape(s["title"])} <span class="meta">({name}, {s["size"][0]}x{s["size"][1]})</span></h2>']
        if s.get("notes"):
            body.append(f'<p class="meta">{html.escape(s["notes"])}</p>')
        for app, why in skipped.items():
            body.append(f'<p class="skip">{app}: not captured — {html.escape(str(why))}</p>')
        if res:
            body.append(f'<p class="score {grade(res["ssim"])}">aligned SSIM {res["ssim"]:.3f} · changed {res["changed_pct"]}% · mean delta {res["mean_delta"]}'
                        f' <span class="meta">(GPUI shifted by dx {res["shift"][0]}, dy {res["shift"][1]} to align; unaligned SSIM {res["raw_ssim"]:.3f}, changed {res["raw_changed_pct"]}%)</span></p>')
            body.append('<div class="row">' + "".join(
                f'<figure><img loading="lazy" src="img/{name}--{k}.png"><figcaption>{lbl}</figcaption></figure>'
                for k, lbl in (("webview", "WebView (reference)"), ("gpui", "GPUI"), ("diff", "Delta heatmap (aligned, over the WebView)")))
                + "</div>")
            rows = "".join(f'<tr><td>{i + 1}</td><td>x {r["x"]}, y {r["y"]}</td><td>{r["w"]}x{r["h"]}</td><td>{r["changed_px"]}</td></tr>'
                           for i, r in enumerate(res["regions"]))
            body.append(f"<table><tr><th>#</th><th>origin</th><th>size</th><th>changed px</th></tr>{rows}</table>")
        if len(single) == 1:
            app = single[0]
            label = "WebView (reference)" if app == "webview" else "GPUI"
            body.append('<p class="meta">one app only: no score</p><div class="row">'
                        f'<figure><img loading="lazy" src="img/{name}--{app}.png"><figcaption>{label}</figcaption></figure>'
                        "</div>")
        if name in findings:
            body.append(f'<div class="notes">{html.escape(findings[name])}</div>')
        sections.append("\n".join(body))
    ranked = sorted(scores, key=lambda r: r["ssim"])
    summary = "<table><tr><th>scene</th><th>aligned SSIM</th><th>changed %</th><th>shift</th><th>unaligned SSIM</th></tr>" + "".join(
        f'<tr><td><a style="color:inherit" href="#{r["scene"]}">{html.escape(r["title"])}</a></td>'
        f'<td class="{grade(r["ssim"])}">{r["ssim"]:.3f}</td><td>{r["changed_pct"]}</td>'
        f'<td>{r["shift"][0]}, {r["shift"][1]}</td><td>{r["raw_ssim"]:.3f}</td></tr>' for r in ranked) + "</table>"
    (args.run / "scores.json").write_text(json.dumps(ranked, indent=1))
    (args.run / "report.html").write_text(PAGE.format(date=args.run.name, thresh=THRESH, summary=summary, sections="\n".join(sections)))
    print(f"report: {args.run / 'report.html'}")
    for r in ranked:
        print(f'{r["ssim"]:.3f}  {r["changed_pct"]:6.2f}%  shift {r["shift"]}  raw {r["raw_ssim"]:.3f}  {r["scene"]}')
    if args.compare_to:
        print()
        print(delta_table(json.loads(args.compare_to.read_text()), ranked, args.compare_to))
    if args.geometry:
        print()
        run_geometry(args.run, meta, img, args.zoom)


def run_geometry(run: Path, meta: dict, img: Path, zoom: float | None) -> None:
    """geometry.py's checks for every scene naming a layout, into
    `<run>/geometry.json`, with a table on stdout."""
    import geometry
    import scenes

    # Runs recorded before a scene declared its expectation take the current one.
    declared = {d["name"]: d.get("expect") for d in scenes.describe()}
    default_zoom = zoom if zoom is not None else float(meta.get("zoom") or 100)
    out = {}
    for s in meta["scenes"]:
        if not s.get("geometry"):
            continue
        name = s["name"]
        pa, pb = img / f"{name}--webview.png", img / f"{name}--gpui.png"
        if not (pa.exists() and pb.exists()):
            continue
        a, b = load(pa), load(pb)
        h, w = min(a.shape[0], b.shape[0]), min(a.shape[1], b.shape[1])
        scale = float(s.get("zoom") or default_zoom) / 100.0
        g = geometry.diff(a[:h, :w], b[:h, :w], scale, s.get("expect") or declared.get(name))
        g["layout"] = s["geometry"]
        out[name] = g
        print(geometry.table(name, g))
    (run / "geometry.json").write_text(json.dumps(out, indent=1, default=str))
    passed = sum(g["pass"] for g in out.values())
    print(f"geometry: {passed}/{len(out)} scenes pass; {run / 'geometry.json'}")


def delta_table(before: list[dict], after: list[dict], label: Path | str = "before") -> str:
    """Per-scene SSIM and changed-% against an earlier run, worst change
    first; scenes in only one run are listed as such."""
    old = {r["scene"]: r for r in before}
    new = {r["scene"]: r for r in after}
    themes = {r.get("theme") for r in before} | {r.get("theme") for r in after}
    lines = ([f"WARNING: themes differ ({sorted(map(str, themes))}): deltas mix theme and code changes"]
             if len(themes) > 1 else []) + [f"vs {label}:", f'{"scene":<22} {"ssim":>17} {"delta":>7}   {"changed %":>15} {"delta":>7}']
    rows = []
    for name in sorted(set(old) | set(new)):
        a, b = old.get(name), new.get(name)
        if a is None or b is None:
            rows.append((0.0, f'{name:<22} {"(only in " + ("this run" if a is None else "the earlier run") + ")":>17}'))
            continue
        ds = b["ssim"] - a["ssim"]
        dc = b["changed_pct"] - a["changed_pct"]
        mark = "  WORSE" if ds < -0.005 else ""
        rows.append((ds, f'{name:<22} {a["ssim"]:.3f} -> {b["ssim"]:.3f} {ds:+7.3f}   '
                         f'{a["changed_pct"]:6.2f} -> {b["changed_pct"]:6.2f} {dc:+7.2f}{mark}'))
    rows.sort(key=lambda r: r[0])
    return "\n".join(lines + [r[1] for r in rows])


if __name__ == "__main__":
    main()
