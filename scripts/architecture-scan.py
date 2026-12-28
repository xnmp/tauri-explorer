#!/usr/bin/env python3
"""Measures where the Rust crates are under strain, for `docs/architecture-pressure.md`.

Usage: scripts/architecture-scan.py [--since COMMIT] [--top N]

Prints evidence, not verdicts: a big file or a duplicate is a place to read,
and only the reader can say whether it hurts. `--since` defaults to the
ledger's `Covered through` commit and bounds the history sections only.

The scan is textual. Function and struct ends are found by rustfmt's
indentation; "unused" means the name appears nowhere else, so an item that shares its name
with another is missed.
"""
import argparse
import collections
import itertools
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
LEDGER = ROOT / "docs/architecture-pressure.md"
CRATES = ("explorer-gpui", "explorer-platform", "explorer-core")
SRC = tuple(f"src-tauri/crates/{c}/src" for c in CRATES)
# Everything that may call them. Tests count: an item only a test reaches is
# usually a deliberate seam.
CALLERS = ("src-tauri/src", "src-tauri/tests", "src-tauri/crates")
CLONE_LINES = 10
# A commit touching more files than this is a sweep and says nothing about
# which files belong together.
SWEEP_FILES = 40

TEST_MOD = re.compile(
    r"^#\[cfg\((?:all\()?test[^\n]*\]\n(?:#\[[^\n]*\]\n)*(?:pub(?:\([a-z]+\))? )?mod \w+ \{",
    re.M,
)
ITEM = re.compile(
    r"\bpub(?:\([a-z ]+\))?\s+(?:async\s+|const\s+|unsafe\s+)*"
    r"(?:fn|struct|enum|const|static|type|trait)\s+(\w+)"
)
FN = re.compile(r"^( *)(?:pub(?:\([a-z ]+\))? )?(?:async |const |unsafe )*fn (\w+)", re.M)
STRUCT = re.compile(r"^( *)(?:pub(?:\([a-z ]+\))? )?struct (\w+)[^;{]*\{\n(.*?)^\1\}", re.M | re.S)
WORD = re.compile(r"[A-Za-z_]\w*")


def is_test(path):
    name = path.name
    return "tests" in path.parts or name == "tests.rs" or "test_" in name or name.endswith("_tests.rs")


def production(text):
    """The text before the file's trailing test module."""
    found = TEST_MOD.search(text)
    return text[: found.start()] if found else text


def without_comments(text):
    return re.sub(r"/\*.*?\*/", "", re.sub(r"//[^\n]*", "", text), flags=re.S)


def short(path):
    return str(path).replace("src-tauri/crates/", "").replace("/src/", "/")


def sources(dirs):
    return {
        str(p.relative_to(ROOT)): production(p.read_text(encoding="utf-8"))
        for d in dirs
        for p in sorted((ROOT / d).rglob("*.rs"))
        if not is_test(p.relative_to(ROOT))
    }


def functions(text):
    """(name, lines) for each function, ended by the first `}` at its indent."""
    lines = text.split("\n")
    for m in FN.finditer(text):
        start = text.count("\n", 0, m.start())
        close = m.group(1) + "}"
        end = next((i for i in range(start, len(lines)) if lines[i] == close), None)
        semicolon = next((i for i in range(start, len(lines)) if lines[i].endswith((";", "{"))), start)
        if end is not None and lines[semicolon].endswith("{"):
            yield m.group(2), end - start + 1


def fields(text):
    for m in STRUCT.finditer(text):
        field = re.compile(rf"^{m.group(1)}    (?:pub(?:\([a-z ]+\))? )?\w+: ", re.M)
        yield m.group(2), len(field.findall(m.group(3)))


def clones(files):
    """Runs of at least CLONE_LINES equal lines, longest first."""
    data, index = {}, collections.defaultdict(list)
    for path, text in files.items():
        rows = [
            (n, re.sub(r"\s+", " ", re.sub(r"//.*", "", line)).strip())
            for n, line in enumerate(text.split("\n"), 1)
        ]
        rows = [r for r in rows if len(r[1]) > 3 and not r[1].startswith(("use ", "#["))]
        data[path] = rows
        for k in range(len(rows) - CLONE_LINES + 1):
            index[tuple(r[1] for r in rows[k : k + CLONE_LINES])].append((path, k))
    seen, out = set(), []
    for places in index.values():
        for (p, i), (q, j) in itertools.combinations(places, 2):
            if (p == q and abs(i - j) < CLONE_LINES) or (p, i, q, j) in seen:
                continue
            n = 0
            while i + n < len(data[p]) and j + n < len(data[q]) and data[p][i + n][1] == data[q][j + n][1]:
                seen.add((p, i + n, q, j + n))
                n += 1
            out.append((n, p, data[p][i][0], q, data[q][j][0]))
    return sorted(out, reverse=True)


def callers():
    for d in CALLERS:
        for p in (ROOT / d).rglob("*.rs"):
            if not {"vendor", "target"} & set(p.relative_to(ROOT).parts):
                yield p.read_text(encoding="utf-8")


def unused(files):
    used = collections.Counter(w for text in callers() for w in WORD.findall(without_comments(text)))
    where = collections.defaultdict(list)
    for path, text in files.items():
        for name in ITEM.findall(without_comments(text)):
            where[name].append(path)
    return sorted((path, name) for name, paths in where.items() if used[name] == len(paths) for path in paths)


def git(*args):
    return subprocess.run(["git", *args], cwd=ROOT, capture_output=True, text=True, check=True).stdout


def commits(since):
    """(subject, files) for each non-merge commit after `since` in the crates."""
    out = []
    for line in git("log", f"{since}..HEAD", "--no-merges", "--format=@%s", "--name-only", "--", *SRC).split("\n"):
        if line.startswith("@"):
            out.append((line[1:], []))
        elif line:
            out[-1][1].append(line)
    return out


def covered():
    found = re.search(r"^Covered through: ([0-9a-f]{40})$", LEDGER.read_text(encoding="utf-8"), re.M)
    return found and found.group(1)


def section(title, rows, top):
    rows = list(rows)
    print(f"\n## {title} ({len(rows)})")
    for row in rows[:top]:
        print("  " + "  ".join(str(c) for c in row))


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--since", default=covered(), help="commit the history sections start after")
    parser.add_argument("--top", type=int, default=20, help="rows per section")
    args = parser.parse_args()
    if not args.since:
        parser.error("the ledger has no `Covered through` line: pass --since")
    if git("rev-parse", "--is-shallow-repository").strip() == "true":
        sys.exit("this clone is shallow, so history would be miscounted: run `git fetch --unshallow`")

    files = sources(SRC)
    history = commits(args.since)
    print(f"HEAD {git('rev-parse', 'HEAD').strip()}, {len(history)} commits in the crates since {args.since[:9]}")

    sizes = sorted(((t.count("\n"), short(p)) for p, t in files.items()), reverse=True)
    section("Files over 800 lines, tests excluded", [s for s in sizes if s[0] > 800], args.top)
    structs = sorted(((n, s, short(p)) for p, t in files.items() for s, n in fields(t)), reverse=True)
    section("Structs over 30 fields", [s for s in structs if s[0] > 30], args.top)
    fns = sorted(((n, f, short(p)) for p, t in files.items() for f, n in functions(t)), reverse=True)
    section("Functions over 200 lines", [f for f in fns if f[0] > 200], args.top)

    changed = collections.Counter(f for _, fs in history for f in fs)
    fixed = collections.Counter(f for s, fs in history if s.startswith("fix") for f in fs)
    section("Fixes and changes per file", [(fixed[f], n, short(f)) for f, n in sorted(changed.items(), key=lambda c: (-fixed[c[0]], -c[1]))], args.top)
    pairs = collections.Counter(p for _, fs in history if len(fs) <= SWEEP_FILES for p in itertools.combinations(sorted(fs), 2))
    together = [(n, f"{n / min(changed[a], changed[b]):.0%}", short(a), short(b)) for (a, b), n in pairs.most_common() if n >= 5 and n / min(changed[a], changed[b]) >= 0.6]
    section("Files that change together (times, share of the rarer one's changes)", together, args.top)

    section(f"Repeated runs of {CLONE_LINES} lines or more", [(n, f"{short(p)}:{a}", f"{short(q)}:{b}") for n, p, a, q, b in clones(files)], args.top)
    section("Public items named nowhere else", [(short(p), n) for p, n in unused(files)], args.top)


if __name__ == "__main__":
    main()
