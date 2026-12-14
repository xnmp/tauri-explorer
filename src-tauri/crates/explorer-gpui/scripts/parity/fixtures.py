"""Deterministic fixture tree both apps browse (needs Pillow).

Every byte, name and modification time is fixed, so the two apps list the
same entries with the same dates, sizes and git states.
"""

from __future__ import annotations

import os
import subprocess
import zlib
from pathlib import Path

from PIL import Image, ImageDraw

ROOT_NAME = "parity-fixtures"
REPO_NAME = "explorer-demo-repo"
IMAGES_NAME = "Photography Archive 2026"
# Batch PV-b: the video player's scenes browse this folder.
VIDEO_NAME = "Parity video clips"
# PIX-4(q), DLG-8: an empty folder in the home nothing may write into, so a
# paste there fails (`progress-failed-copy`). Beside the fixture root, not in
# it, so no other scene lists it.
READ_ONLY_NAME = "Read-only folder"
LONG_NAMES = (
    "Quarterly planning documents with an exceptionally long folder name",
    "An even longer folder name that should be truncated somewhere in every view",
)
# Names the leak monitor looks for in window titles (long, distinctive).
TITLE_MARKERS = [ROOT_NAME, REPO_NAME, IMAGES_NAME, VIDEO_NAME, *LONG_NAMES]

BASE_MTIME = 1795176000  # 2026-11-20 10:00:00 UTC
GIT_DATE = "2026-11-18T09:00:00+00:00"

# markdown-math.spec.ts's document (`mock-invoke.ts` math.md): two inline
# formulas, a display block, prices and code left as text.
# html-preview.spec.ts's isolated document: no script runs, nothing remote
# loads; the preview fits its 1280px desktop layout into the pane. Its
# stylesheet (the spec's colours, a white card) and #1361's card grid are
# laid out with CSS in both apps (LB:html-preview-r1: Blitz in the shell).
HTML_PAGE = (
    "<!doctype html><html><head><style>"
    "body { margin: 24px; background: #f1f5f9; color: #16324f; font: 16px sans-serif; }"
    "h1 { color: #156e63; } .card { background: white; border-radius: 12px; padding: 20px; }"
    ".grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(320px, 1fr)); gap: 16px; margin-top: 16px; }"
    ".grid section { height: 120px; background: #e8eefc; border-radius: 8px; padding: 12px; }"
    "</style></head><body><div class=\"card\"><h1>Project overview</h1><p>A rendered HTML document.</p>"
    "<ul><li>Design complete</li><li>Ready for review</li></ul>"
    "<p>" + "Revenue grew in every region this quarter. " * 30 + "</p></div>"
    "<div class=\"grid\">" + "".join(f"<section>Card {n}</section>" for n in range(1, 7)) + "</div>"
    "<script>document.body.style.background = 'red'</script>"
    "<img src=\"https://example.invalid/preview-tracker\"></body></html>"
)

MATH = (
    "# Math\n\nInline Euler: $e^{i\\pi} + 1 = 0$ and also \\(a^2 + b^2 = c^2\\).\n\n"
    "Prices stay text: it costs $5 and $10 in total.\n\n"
    "$$\n\\int_0^1 x^2 \\, dx = \\frac{1}{3}\n$$\n\n"
    "Code stays literal: `$x^2$`\n\n```\n$$ not math $$\n```\n"
)

MARKDOWN = """---
title: Parity notes
tags: [gpui, webview]
status: draft
---

# Parity notes

Both shells should render this **Markdown** file the _same_ way.

## A checklist

- [x] Details, List and Tiles
- [ ] Folder Peek in every view
- Inline `code` and a [link](https://example.com)

> A blockquote that wraps onto a second line when the preview pane is narrow enough.

```rust
fn main() {
    let greeting = "hello, parity";
    println!("{greeting}");
}
```

| Column | Value |
| ------ | ----- |
| alpha  | 1     |
| beta   | 2     |
"""

RUST = """//! A small Rust module for the code preview.
use std::collections::HashMap;

/// Counts the words in `text`.
pub fn word_counts(text: &str) -> HashMap<&str, usize> {
    let mut counts = HashMap::new();
    for word in text.split_whitespace() {
        *counts.entry(word).or_insert(0) += 1;
    }
    counts
}

fn main() {
    let counts = word_counts("the quick brown fox jumps over the lazy dog");
    let mut words: Vec<_> = counts.into_iter().collect();
    words.sort();
    for (word, n) in words {
        println!("{word:>8} {n}");
    }
}
"""

TS = """export interface Entry {
  name: string;
  size: number;
  modified: Date;
}

export function largest(entries: Entry[], n = 5): Entry[] {
  return [...entries].sort((a, b) => b.size - a.size).slice(0, n);
}
"""

PY = """import csv
from pathlib import Path


def totals(path: Path) -> dict[str, float]:
    out: dict[str, float] = {}
    with path.open() as f:
        for row in csv.DictReader(f):
            out[row["region"]] = out.get(row["region"], 0.0) + float(row["amount"])
    return out
"""

CSV = "region,quarter,amount,owner\n" + "\n".join(
    f"{r},Q{q},{(i * 37) % 1000 + 0.5},{o}"
    for i, (r, q, o) in enumerate(
        (r, q, o) for r in ("North", "South", "East", "West") for q in (1, 2, 3, 4) for o in ("ana", "bo")
    )
) + "\n"


def _pdf_bytes() -> bytes:
    text = b"BT /F1 24 Tf 72 720 Td (Parity report) Tj ET"
    objs = [
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R "
        b"/Resources << /Font << /F1 5 0 R >> >> >>",
        b"<< /Length %d >>\nstream\n" % len(text) + text + b"\nendstream",
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
    ]
    out = b"%PDF-1.4\n"
    offsets = []
    for i, body in enumerate(objs, 1):
        offsets.append(len(out))
        out += b"%d 0 obj\n" % i + body + b"\nendobj\n"
    xref = len(out)
    out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objs) + 1)
    for off in offsets:
        out += b"%010d 00000 n \n" % off
    out += b"trailer\n<< /Size %d /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n" % (len(objs) + 1, xref)
    return out


def _image(path: Path, w: int, h: int, seed: int) -> None:
    """A deterministic picture: gradient sky, sun, hills, a label."""
    hue = (seed * 47) % 360
    img = Image.new("RGB", (w, h))
    px = ImageDraw.Draw(img)
    top = _hsv(hue, 0.55, 0.95)
    bottom = _hsv((hue + 40) % 360, 0.65, 0.55)
    for y in range(h):
        t = y / max(1, h - 1)
        px.line([(0, y), (w, y)], fill=tuple(int(top[i] * (1 - t) + bottom[i] * t) for i in range(3)))
    r = min(w, h) // 6
    cx, cy = (seed * 97) % max(1, w - 2 * r) + r, h // 3
    px.ellipse([cx - r, cy - r, cx + r, cy + r], fill=_hsv((hue + 180) % 360, 0.4, 1.0))
    for k in range(3):
        base = int(h * (0.62 + 0.1 * k))
        pts = [(0, h)] + [(x, base - int((h / 8) * abs(((x * (k + 2) + seed * 31) % 400) / 200 - 1))) for x in range(0, w + 40, 40)] + [(w, h)]
        px.polygon(pts, fill=_hsv((hue + 90 + 30 * k) % 360, 0.5, 0.45 - 0.1 * k))
    px.rectangle([8, 8, 8 + 7 * 9, 26], fill=(20, 20, 20))
    px.text((12, 10), f"#{seed:03d}", fill=(240, 240, 240))
    if path.suffix == ".jpg":
        img.save(path, quality=85, optimize=False)
    else:
        img.save(path, optimize=False, compress_level=6)


def _hsv(h: float, s: float, v: float) -> tuple[int, int, int]:
    import colorsys

    r, g, b = colorsys.hsv_to_rgb(h / 360, s, v)
    return int(r * 255), int(g * 255), int(b * 255)


ASPECTS = [(1600, 1067), (1067, 1600), (1200, 1200), (1920, 800), (800, 1920), (1400, 1050), (1050, 1400), (2000, 1125)]


def _git(repo: Path, env: dict[str, str], *args: str) -> None:
    subprocess.run(["git", *args], cwd=repo, env=env, check=True, capture_output=True, stdin=subprocess.DEVNULL)


def _make_repo(repo: Path, home: Path) -> None:
    env = {
        "PATH": "/usr/bin:/bin",
        "HOME": str(home),
        "GIT_CONFIG_NOSYSTEM": "1",
        "GIT_CONFIG_GLOBAL": "/dev/null",
        "GIT_AUTHOR_NAME": "Parity Bot",
        "GIT_AUTHOR_EMAIL": "parity@example.invalid",
        "GIT_COMMITTER_NAME": "Parity Bot",
        "GIT_COMMITTER_EMAIL": "parity@example.invalid",
        "LANG": "C",
    }
    repo.mkdir(parents=True)
    _git(repo, env, "init", "-q", "-b", "main")
    files = {
        "README.md": "# explorer-demo-repo\n\nA fixture repository for the parity harness.\n",
        "Cargo.toml": '[package]\nname = "demo"\nversion = "0.1.0"\nedition = "2021"\n',
        "src/main.rs": RUST,
        "src/lib.rs": "pub mod util;\n",
        "src/util.rs": "pub fn add(a: i32, b: i32) -> i32 {\n    a + b\n}\n",
        "docs/guide.md": "# Guide\n\nHow to use the demo.\n",
        "assets/logo.png": None,
    }
    commits = [
        ("Initial commit", ["README.md", "Cargo.toml"]),
        ("Add the main binary", ["src/main.rs"]),
        ("Add library and util module", ["src/lib.rs", "src/util.rs"]),
        ("Write the guide", ["docs/guide.md"]),
        ("Add the logo", ["assets/logo.png"]),
    ]
    for n, (msg, paths) in enumerate(commits):
        for p in paths:
            target = repo / p
            target.parent.mkdir(parents=True, exist_ok=True)
            if files[p] is None:
                _image(target, 256, 256, 200)
            else:
                target.write_text(files[p])
        _git(repo, env, "add", *paths)
        date = f"2026-11-{10 + n:02d}T09:00:00+00:00"
        _git(repo, {**env, "GIT_AUTHOR_DATE": date, "GIT_COMMITTER_DATE": date}, "commit", "-q", "-m", msg)
        if n == 2:
            _git(repo, env, "branch", "feature/thumbnails")
    _git(repo, env, "tag", "v0.1.0")
    # A side branch with its own commit, merged back: the graph draws lanes.
    _git(repo, env, "checkout", "-q", "feature/thumbnails")
    (repo / "src/thumbs.rs").write_text("pub fn thumb() {}\n")
    _git(repo, env, "add", "src/thumbs.rs")
    d = "2026-11-16T09:00:00+00:00"
    _git(repo, {**env, "GIT_AUTHOR_DATE": d, "GIT_COMMITTER_DATE": d}, "commit", "-q", "-m", "Thumbnail module")
    _git(repo, env, "checkout", "-q", "main")
    d = "2026-11-17T09:00:00+00:00"
    _git(repo, {**env, "GIT_AUTHOR_DATE": d, "GIT_COMMITTER_DATE": d}, "merge", "-q", "--no-ff",
         "-m", "Merge branch 'feature/thumbnails'", "feature/thumbnails")
    # Working-tree states: modified, staged, untracked.
    (repo / "README.md").write_text(files["README.md"] + "\nAn unstaged edit.\n")
    (repo / "src/util.rs").write_text(files["src/util.rs"] + "\npub fn sub(a: i32, b: i32) -> i32 {\n    a - b\n}\n")
    _git(repo, env, "add", "src/util.rs")
    (repo / "notes-untracked.txt").write_text("not yet tracked\n")
    (repo / "docs/draft-untracked.md").write_text("# Draft\n")


# The browser specs' clip (320x180, 10 fps, six seconds, red for three then
# blue, silent) and the GPUI tests' FLAC with a red 96x64 cover.
_CRATE = Path(__file__).resolve().parents[2]
CLIP = _CRATE.parents[2] / "src/lib/api/fixtures/video-preview.webm"
COVER = _CRATE / "tests/fixtures/cover.flac"


def _videos(folder: Path) -> None:
    """clip.webm plays; broken.webm is no container ffmpeg or a browser
    reads (the unsupported message); cover.flac is audio with cover art."""
    folder.mkdir()
    (folder / "clip.webm").write_bytes(CLIP.read_bytes())
    (folder / "broken.webm").write_bytes(b"not a video container\n")
    (folder / "cover.flac").write_bytes(COVER.read_bytes())


def build(home: Path) -> Path:
    """Create the fixture tree under `home`; return the fixture root."""
    for d in ("Documents", "Downloads", "Pictures", "Music", "Videos", "Desktop"):
        (home / d).mkdir(parents=True, exist_ok=True)
    (home / "Documents" / "todo.txt").write_text("buy milk\n")
    root = home / ROOT_NAME
    root.mkdir(parents=True)
    images = root / IMAGES_NAME
    images.mkdir()
    for i in range(36):
        w, h = ASPECTS[i % len(ASPECTS)]
        scale = 0.5 if i % 3 else 1.0
        ext = ".jpg" if i % 2 else ".png"
        _image(images / f"photo-{i + 1:02d}{ext}", int(w * scale), int(h * scale), i + 1)
    for name in LONG_NAMES:
        (root / name).mkdir()
        (root / name / "summary.md").write_text("# Summary\n")
    (root / "Empty folder").mkdir()
    deep = root / "Nested" / "level one" / "level two" / "level three"
    deep.mkdir(parents=True)
    (deep / "deep.txt").write_text("found me\n")
    (root / "Nested" / "level one" / "sibling.md").write_text("# Sibling\n")
    (root / "notes.md").write_text(MARKDOWN)
    (root / "math.md").write_text(MATH)
    (root / "page.html").write_text(HTML_PAGE)
    (root / "word_counts.rs").write_text(RUST)
    (root / "largest.ts").write_text(TS)
    (root / "totals.py").write_text(PY)
    (root / "sales.csv").write_text(CSV)
    (root / "report.pdf").write_bytes(_pdf_bytes())
    (root / "a file with a very long name that keeps going well past any column width.txt").write_text("long\n")
    _image(root / "landscape.jpg", 1800, 1100, 7)
    _image(root / "portrait.png", 900, 1350, 11)
    (root / "archive.bin").write_bytes(zlib.compress(bytes(range(256)) * 64))
    _videos(root / VIDEO_NAME)
    _make_repo(root / REPO_NAME, home)
    (home / READ_ONLY_NAME).mkdir()
    _fix_mtimes(home)
    # Last: its mtime set, nothing more is written into it.
    (home / READ_ONLY_NAME).chmod(0o555)
    return root


# The video folder's fixed slots, older than every other fixture: added
# after the rest, it must not shift their timestamps (each path's slot comes
# from its place in the sorted tree).
VIDEO_MTIME = BASE_MTIME - 86400 * 10


def _fix_mtimes(home: Path) -> None:
    paths = sorted(p for p in home.rglob("*") if ".git" not in p.parts)
    videos = [p for p in paths if VIDEO_NAME in p.parts]
    # Added later, like the videos: kept out of the slots so no other
    # path's date moves.
    late = {VIDEO_NAME, READ_ONLY_NAME}
    others = [p for p in paths if late.isdisjoint(p.parts)]
    os.utime(home / READ_ONLY_NAME, (VIDEO_MTIME, VIDEO_MTIME))
    for i, p in enumerate(others):
        t = BASE_MTIME - (i * 7919) % (86400 * 9)
        os.utime(p, (t, t), follow_symlinks=False)
    # Distinct, an hour apart, so a date sort has no ties.
    for i, p in enumerate(videos):
        t = VIDEO_MTIME - i * 3600
        os.utime(p, (t, t), follow_symlinks=False)
    os.utime(home, (BASE_MTIME, BASE_MTIME))
