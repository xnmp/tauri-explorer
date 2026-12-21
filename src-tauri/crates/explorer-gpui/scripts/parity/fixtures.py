"""Deterministic fixture tree both apps browse (needs Pillow).

Every byte, name and modification time is fixed, so the two apps list the
same entries with the same dates, sizes and git states.
"""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import zlib
from datetime import datetime, timedelta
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
# The git scenes' repositories (`_make_git_lab`): a hidden folder in the home,
# beside the fixture root, so no existing scene lists it and `explorer-demo-repo`
# (and every capture of it) is unchanged. Scenes reach it by a path relative to
# the fixture root.
LAB_DIR = ".parity-git-lab"
LAB_REPO = "explorer-git-lab"  # lanes, merges, 38 references on one commit, a 30-file commit, a stash, SCM changes
CONFLICT_REPO = "explorer-git-conflict"  # a merge stopped on a conflict
NET_REPO = "explorer-git-net"  # origin is a local bare remote whose upload-pack never answers
PR_REPO = "explorer-git-pr"  # origin is github.com/xnmp/tauri-explorer; a local branch carries an open PR's head name
SYNC_REPO = "explorer-git-sync"  # origin answers; `behind` is behind its upstream
TITLE_MARKERS = [ROOT_NAME, REPO_NAME, IMAGES_NAME, VIDEO_NAME, *LONG_NAMES,
                 LAB_REPO, CONFLICT_REPO, NET_REPO, SYNC_REPO]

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
    # After every mtime slot is assigned, so the lab (hidden, outside the
    # fixture root) shifts no other path's date; the home's own is restored.
    _make_git_lab(home / LAB_DIR, home)
    os.utime(home, (BASE_MTIME, BASE_MTIME))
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


# ---------------------------------------------------------------------------
# The git lab: repositories for the graph / SCM / network scenes. No network:
# every remote is a bare repository on disk, reached over file://.
# ---------------------------------------------------------------------------

LAB_MANY_FILES = 30  # files in the "Import generated modules" commit
LAB_MANY_REFS = 14  # local branches on the release commit (plus its tags)
LAB_MANY_TAGS = 24
LAB_STASH = "wip: parity stash"
LAB_CONFLICT_FILE = "settings.conf"


class _Git:
    """One repository with a fixed identity and a clock that moves an hour per
    git command, so every object id is the same on every machine."""

    def __init__(self, repo: Path, home: Path, start: str = "2026-11-01T09:00:00+00:00") -> None:
        self.repo = repo
        self.tick = 0
        self.start = datetime.fromisoformat(start)
        self.env = {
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

    def run(self, *args: str, check: bool = True, cwd: Path | None = None) -> str:
        self.tick += 1
        when = (self.start + timedelta(hours=self.tick)).isoformat()
        env = {**self.env, "GIT_AUTHOR_DATE": when, "GIT_COMMITTER_DATE": when}
        done = subprocess.run(["git", *args], cwd=cwd or self.repo, env=env, check=check,
                              capture_output=True, text=True, stdin=subprocess.DEVNULL)
        return done.stdout

    def write(self, rel: str, text: str) -> None:
        path = self.repo / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)

    def commit(self, msg: str, files: dict[str, str]) -> None:
        for rel, text in files.items():
            self.write(rel, text)
        self.run("add", "-A")
        self.run("commit", "-q", "-m", msg)

    def init(self) -> None:
        self.repo.mkdir(parents=True)
        self.run("init", "-q", "-b", "main")


def _make_git_lab(lab: Path, home: Path) -> None:
    lab.mkdir()
    _lab_repo(_Git(lab / LAB_REPO, home))
    _conflict_repo(_Git(lab / CONFLICT_REPO, home))
    _remote_repo(lab, home, NET_REPO, hangs=True)
    _remote_repo(lab, home, SYNC_REPO, hangs=False)
    _pr_repo(_Git(lab / PR_REPO, home))
    os.utime(lab, (BASE_MTIME, BASE_MTIME))


def _lab_repo(g: _Git) -> None:
    """History with lanes: two feature branches merged back (a merge base),
    a branch that stays unmerged, one commit touching 30 files, a release
    commit carrying 14 branches and 24 tags, a stash, then staged, unstaged
    and untracked changes. No remote is configured: the `origin/*` refs are
    written by hand, so nothing can fetch."""
    g.init()
    g.commit("Initial commit", {"README.md": "# explorer-git-lab\n", "src/app.rs": "fn main() {}\n"})
    g.commit("Add the config loader", {"src/config.rs": "pub fn load() {}\n"})
    g.run("branch", "feature/alpha")
    g.run("branch", "experiment")
    g.commit("Add the parser", {"src/parser.rs": "pub fn parse() {}\n"})
    g.run("branch", "feature/beta")
    g.run("branch", "hotfix")
    g.run("checkout", "-q", "feature/alpha")
    g.commit("Alpha: first step", {"src/alpha.rs": "pub fn a1() {}\n"})
    g.commit("Alpha: second step", {"src/alpha.rs": "pub fn a1() {}\npub fn a2() {}\n"})
    g.run("checkout", "-q", "experiment")
    g.commit("Experiment: try a cache", {"src/cache.rs": "pub struct Cache;\n"})
    g.run("checkout", "-q", "feature/beta")
    g.commit("Beta: new view", {"src/beta.rs": "pub fn view() {}\n"})
    g.run("checkout", "-q", "main")
    g.run("merge", "-q", "--no-ff", "-m", "Merge branch 'feature/alpha' into main", "feature/alpha")
    g.commit("Fix the parser edge case", {"src/parser.rs": "pub fn parse() {}\n// edge case\n"})
    g.run("merge", "-q", "--no-ff", "-m", "Merge branch 'feature/beta' into main", "feature/beta")
    g.commit(f"Import {LAB_MANY_FILES} generated modules",
             {f"modules/module-{n:02d}.rs": f"pub const ID: u32 = {n};\n" for n in range(1, LAB_MANY_FILES + 1)})
    # The release commit: a long reference list (14 branches, 24 tags) on one row.
    g.commit("Release candidate", {"CHANGELOG.md": "# Changelog\n\n- first candidate\n"})
    for n in range(1, LAB_MANY_REFS + 1):
        g.run("branch", f"release/rc-{n:02d}")
    for n in range(1, LAB_MANY_TAGS + 1):
        g.run("tag", f"v1.{n}")
    # Remote-tracking refs without a remote: `origin/legacy-import` forks from
    # the initial commit, a second operand for the merge-base picker.
    root = g.run("rev-list", "--max-parents=0", "HEAD").split()[0]
    g.run("update-ref", "refs/remotes/origin/main", "main")
    g.run("update-ref", "refs/remotes/origin/legacy-import", root)
    # A stash, then the working tree: staged, unstaged, deleted and untracked.
    g.write("src/config.rs", "pub fn load() {}\npub fn reload() {}\n")
    g.run("stash", "push", "-q", "-m", LAB_STASH)
    g.write("README.md", "# explorer-git-lab\n\nAn unstaged edit.\n")
    g.write("src/app.rs", 'fn main() {\n    println!("staged");\n}\n')
    g.run("add", "src/app.rs")
    g.write("src/parser.rs", "pub fn parse() {}\n// edge case\n// another unstaged edit\n")
    for n in range(1, 9):  # enough changed paths for the SCM filter field to show
        g.write(f"modules/module-{n:02d}.rs", f"pub const ID: u32 = {n + 100};\n")
        if n <= 3:
            g.run("add", f"modules/module-{n:02d}.rs")
    (g.repo / "src/alpha.rs").unlink()
    g.write("notes-untracked.txt", "not yet tracked\n")
    g.write("scratch/draft-untracked.md", "# Draft\n")


PR_SLUG = "xnmp/tauri-explorer"
PR_FALLBACK_BRANCH = "parity-no-open-pr"


def open_pr_head() -> str:
    """The head branch of one open PR on the public repo, read on the host
    with the user's `gh` login: a READ (`gh pr list`), nothing is created or
    changed. The shortest name keeps the chip narrow. Without `gh`, a login
    or an open PR the scenes still run, with no badge."""
    try:
        done = subprocess.run(
            ["gh", "pr", "list", "--repo", PR_SLUG, "--state", "open", "--limit", "30",
             "--json", "headRefName,isCrossRepository"],
            capture_output=True, text=True, timeout=30, stdin=subprocess.DEVNULL)
        heads = [p["headRefName"] for p in json.loads(done.stdout) if not p["isCrossRepository"]]
    except (OSError, ValueError, KeyError, subprocess.SubprocessError):
        heads = []
    return min(heads, key=len) if heads else PR_FALLBACK_BRANCH


def _pr_repo(g: _Git) -> None:
    """GG2-R2: three commits, an untracked file (so row 0 is Uncommitted
    Changes), `main` on the tip and the open PR's head branch one commit
    behind, in row 2. origin is the real GitHub URL, set in config only:
    nothing is fetched or pushed, the apps read the open PRs themselves."""
    g.init()
    g.commit("Initial commit", {"README.md": "# explorer-git-pr\n"})
    g.commit("Add a feature", {"feature.txt": "feature\n"})
    g.run("branch", open_pr_head())
    g.commit("Follow-up on main", {"notes.txt": "notes\n"})
    g.run("remote", "add", "origin", f"https://github.com/{PR_SLUG}.git")
    g.write("local-note.txt", "an untracked file\n")


def _conflict_repo(g: _Git) -> None:
    """A merge of `topic` stopped on a conflict in settings.conf: the SCM
    panel's merge banner (Abort) above a conflicted row."""
    g.init()
    g.commit("Initial settings", {LAB_CONFLICT_FILE: "mode=basic\ncolour=blue\nsize=10\n", "README.md": "# conflict\n"})
    g.run("checkout", "-q", "-b", "topic")
    g.commit("Topic: advanced mode", {LAB_CONFLICT_FILE: "mode=advanced\ncolour=blue\nsize=10\n"})
    g.run("checkout", "-q", "main")
    g.commit("Main: expert mode", {LAB_CONFLICT_FILE: "mode=expert\ncolour=blue\nsize=12\n"})
    g.run("merge", "topic", check=False)  # exits 1: the conflict is the fixture


# `remote.origin.uploadpack` / `receivepack` for NET_REPO: the remote accepts
# the connection and never answers, so a fetch or pull stays at its running
# banner until the scene ends (every process of the launch is killed then).
HANG_SCRIPT = "#!/bin/sh\nexec sleep 3600\n"


def _remote_repo(lab: Path, home: Path, name: str, hangs: bool) -> None:
    """`name`: main plus a `behind` branch whose upstream is ahead of it, with
    origin a bare repository next door, over file://. With `hangs`, origin's
    upload-pack and receive-pack never answer."""
    bare = lab / f"{name}-origin.git"
    seed = _Git(lab / f"{name}-seed", home, "2026-11-05T09:00:00+00:00")
    seed.init()
    seed.commit("Initial commit", {"README.md": f"# {name}\n"})
    seed.run("branch", "behind")
    seed.commit("Add a feature", {"feature.txt": "feature\n"})
    seed.run("init", "-q", "--bare", "-b", "main", str(bare), cwd=lab)
    seed.run("remote", "add", "origin", f"file://{bare}")
    seed.run("push", "-q", "origin", "main", "behind")
    seed.run("checkout", "-q", "behind")
    seed.commit("Behind: upstream-only work", {"upstream.txt": "only on origin\n"})
    seed.run("push", "-q", "origin", "behind")
    # The scene's repository: a clone with `behind` one commit behind origin.
    repo = lab / name
    seed.run("clone", "-q", f"file://{bare}", str(repo), cwd=lab)
    g = _Git(repo, home, "2026-11-06T09:00:00+00:00")
    g.run("checkout", "-q", "-B", "behind", "--track", "origin/behind")
    g.run("reset", "-q", "--hard", "origin/behind~1")
    g.run("checkout", "-q", "main")
    g.write("local-note.txt", "an untracked file\n")
    shutil.rmtree(seed.repo)
    if hangs:
        hang = lab / "hang-upload-pack.sh"
        hang.write_text(HANG_SCRIPT)
        hang.chmod(0o755)
        for key in ("uploadpack", "receivepack"):
            g.run("config", f"remote.origin.{key}", f"sh {hang}")
