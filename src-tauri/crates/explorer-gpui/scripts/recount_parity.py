#!/usr/bin/env python3
"""Recompute the parity docs' global summary counts from their rows.

Usage: python3 src-tauri/crates/explorer-gpui/scripts/recount_parity.py [--write]

Run from anywhere inside the repo. Without --write: prints computed vs stated
values and exits 1 if they differ. With --write: rewrites the stated values.
Batch branches must not edit these summaries; the coordinator runs --write
after each merge. Touches only:
  docs/gpui-parity-ledger.md       Summary table (Browser / Native rows)
  docs/gpui-parity-backlog.md      newest "the parity ledger's summary has ..." sentence
  docs/gpui-scar-tissue-ledger.md  Counts table (from docs/gpui-lessons-index.tsv)
The backlog's batch-order table and Totals baseline are frozen and never edited.
"""
import collections
import glob
import os
import re
import subprocess
import sys

ROOT = subprocess.run(["git", "rev-parse", "--show-toplevel"], capture_output=True, text=True,
                      cwd=os.path.dirname(os.path.abspath(__file__))).stdout.strip()
LEDGER = "docs/gpui-parity-ledger.md"
BACKLOG = "docs/gpui-parity-backlog.md"
SCAR = "docs/gpui-scar-tissue-ledger.md"
TSV = "docs/gpui-lessons-index.tsv"
OPEN_PREFIXES = ("Gap", "Open", "Partial", "FEATURE-NOT-PORTED", "UNCLEAR", "VIOLATED", "HONOURED-UNTESTED")


def read(p):
    with open(os.path.join(ROOT, p), encoding="utf-8") as f:
        return f.read()


def cells(line):
    return [c.strip() for c in line.strip().strip("|").split("|")]


def table_rows(lines):
    for l in lines:
        if l.startswith("|") and not re.match(r"^\|\s*-", l):
            yield cells(l)


def classify(status):
    s = re.sub(r"[*_`]", "", status).strip()
    if s.startswith("N/A"):
        return "N/A"
    for k in ("Ported", "Partial", "Gap"):
        if s.startswith(k):
            return k
    return None


def ledger_counts(text):
    """Per-suite {status: n}, plus spec names listed per suite and unclassified rows."""
    sec, out, names, bad = None, {}, {}, []
    for l in text.split("\n"):
        if l.startswith("## "):
            sec = "Browser" if l.startswith("## Browser specs") else "Native" if l.startswith("## Native specs") else None
            continue
        if not sec or not l.startswith("|") or re.match(r"^\|\s*-", l) or l.startswith("| Spec"):
            continue
        c = cells(l)
        files = re.findall(r"`([^`]+)`", c[0])
        st = classify(c[1]) if len(c) > 1 else None
        if not files or st is None:
            bad.append((sec, c[0][:60], c[1][:30] if len(c) > 1 else ""))
            continue
        out.setdefault(sec, collections.Counter())[st] += 1
        names.setdefault(sec, []).extend(files)
    return out, names, bad


def ledger_files():
    b = sorted(os.path.basename(p) for p in glob.glob(os.path.join(ROOT, "e2e/*.spec.ts")))
    # The ledger rows cover every file in e2e-tauri/specs/, including helpers.ts and gated-describe.ts.
    n = sorted(os.path.basename(p) for p in glob.glob(os.path.join(ROOT, "e2e-tauri/specs/*")))
    return {"Browser": b, "Native": n}


def summary_line(label, c):
    total = sum(c.values())
    return f"| {label} | {total} | {c['Ported']} | {c['Partial']} | {c['Gap']} | {c['N/A']} |"


LEDGER_LABELS = {"Browser": "Browser (`e2e/`)", "Native": "Native (`e2e-tauri/specs/`)"}


def backlog_batches(text):
    """{batch heading: Counter(status prefix)} over sections 3 and 4."""
    out, cur, in_batches, col = collections.OrderedDict(), None, False, None
    for l in text.split("\n"):
        if l.startswith("## "):
            in_batches = l.startswith("## 3.") or l.startswith("## 4.")
            cur = None
            continue
        if not in_batches:
            continue
        if l.startswith("### Batch"):
            cur = re.match(r"### (Batch \S+)", l).group(1)
            out.setdefault(cur, collections.Counter())
            continue
        if cur and l.startswith("|"):
            if re.match(r"^\|\s*-", l):
                continue
            c = cells(l)
            if "Status" in c:
                col = c.index("Status")
                continue
            if col is None or col >= len(c):
                continue
            s = re.sub(r"[*`]", "", c[col]).strip()
            key = next((p for p in OPEN_PREFIXES if s.startswith(p)), "closed/other")
            out[cur][key] += 1
    return out


SCAR_SOURCES = [("lesson", "Lessons (`docs/lessons/`)"), ("archive", "Archive (`lessons_learnt.md`)"),
                ("commit", "Fix commits on `dev`"), ("rule", "Path-scoped CLAUDE.md rules")]
SCAR_COLS = ["items", "N/A-WEBVIEW", "N/A-INFRA", "DUP", "SHARED-BACKEND", "tested", "untested", "VIOLATED",
             "not ported", "unclear"]


def scar_counts(tsv):
    """Per source: non-RULE classes count under their class; RULE rows count under their status
    (HONOURED-TESTED, -UNTESTED, VIOLATED, FEATURE-NOT-PORTED, UNCLEAR; a RULE row whose status
    is SHARED-BACKEND counts in the SHARED-BACKEND column)."""
    status_col = {"HONOURED-TESTED": "tested", "HONOURED-UNTESTED": "untested", "VIOLATED": "VIOLATED",
                  "FEATURE-NOT-PORTED": "not ported", "UNCLEAR": "unclear", "SHARED-BACKEND": "SHARED-BACKEND"}
    out = {k: collections.Counter() for k, _ in SCAR_SOURCES}
    rows = tsv.strip("\n").split("\n")[1:]
    for r in rows:
        f = r.split("\t")
        src, cls, st = f[1], f[5], f[6]
        c = out.setdefault(src, collections.Counter())
        c["items"] += 1
        if cls == "RULE":
            c[status_col.get(st, "unclear")] += 1
        else:
            c[cls] += 1
    return out


def scar_row(label, c):
    return "| " + " | ".join([label] + [str(c[k]) for k in SCAR_COLS]) + " |"


def main():
    write = "--write" in sys.argv
    diffs = []

    def report(what, stated, computed):
        mark = "ok  " if stated == computed else "DIFF"
        if stated != computed:
            diffs.append(what)
        print(f"  [{mark}] {what}\n         stated:   {stated}\n         computed: {computed}")

    # 1. ledger
    print("== Parity ledger Suite table ==")
    ltext = read(LEDGER)
    counts, names, bad = ledger_counts(ltext)
    files = ledger_files()
    new_ltext = ltext
    for suite in ("Browser", "Native"):
        want = summary_line(LEDGER_LABELS[suite], counts[suite])
        m = re.search(r"^\| " + re.escape(LEDGER_LABELS[suite]) + r" \|.*$", ltext, re.M)
        report(f"{suite} summary row", m.group(0) if m else None, want)
        if m:
            new_ltext = new_ltext.replace(m.group(0), want)
        rn, fs = collections.Counter(names[suite]), set(files[suite])
        dup = sorted(n for n, k in rn.items() if k > 1)
        print(f"  {suite}: {sum(rn.values())} row names, {len(fs)} spec files on disk")
        for n in sorted(fs - set(rn)):
            print(f"  WARN file with no row: {n}")
        for n in sorted(set(rn) - fs):
            print(f"  WARN row with no file: {n}")
        for n in dup:
            print(f"  WARN duplicate row: {n}")
    for b in bad:
        print(f"  WARN unclassified row: {b}")

    # 2. backlog
    print("== Backlog ==")
    btext = read(BACKLOG)
    batches = backlog_batches(btext)
    print(f"  {'batch':<14}{'open':>5}   open by status (other rows closed/deferred)")
    for b, c in batches.items():
        o = sum(v for k, v in c.items() if k != "closed/other")
        det = ", ".join(f"{v} {k}" for k, v in c.items() if k != "closed/other")
        print(f"  {b:<14}{o:>5}   {det}")
    lc = counts
    bl = lc["Browser"]
    nt = lc["Native"]
    tsv = read(TSV)
    sc = scar_counts(tsv)
    not_done = collections.Counter()
    for c in sc.values():
        for k in ("not ported", "untested", "unclear", "VIOLATED"):
            not_done[k] += c[k]
    open_total = bl["Gap"] + bl["Partial"] + nt["Gap"] + nt["Partial"]
    scar_open = sum(not_done.values())
    sentence = (f"the parity ledger's summary has {open_total} open rows (Browser {bl['Gap']} Gap and {bl['Partial']} Partial, "
                f"Native {nt['Gap']} Gap and {nt['Partial']} Partial; Ported {bl['Ported']} and {nt['Ported']}), "
                f"and the TSV has {scar_open} scar rows not yet HONOURED-TESTED or SHARED-BACKEND "
                f"({not_done['not ported']} FEATURE-NOT-PORTED, {not_done['untested']} HONOURED-UNTESTED, "
                f"{not_done['unclear']} UNCLEAR, {not_done['VIOLATED']} VIOLATED)")
    pat = re.compile(r"the parity ledger's summary has \d+ open rows \(Browser \d+ Gap and \d+ Partial, "
                     r"Native \d+ Gap and \d+ Partial; Ported \d+ and \d+\), and the TSV has \d+ scar rows "
                     r"not yet HONOURED-TESTED or SHARED-BACKEND \(\d+ FEATURE-NOT-PORTED, \d+ HONOURED-UNTESTED, "
                     r"\d+ UNCLEAR, \d+ VIOLATED\)")
    found = pat.findall(btext)
    new_btext = btext
    if found:
        report("newest 'Recomputed' sentence", found[-1], sentence)
        i = btext.rfind(found[-1])
        new_btext = btext[:i] + sentence + btext[i + len(found[-1]):]
    else:
        print("  WARN no 'Recomputed' sentence found")

    # 3. scar ledger
    print("== Scar-tissue ledger Counts table ==")
    stext = read(SCAR)
    new_stext = stext
    total = collections.Counter()
    for src, label in SCAR_SOURCES:
        total.update(sc[src])
        want = scar_row(label, sc[src])
        m = re.search(r"^\| " + re.escape(label) + r" \|.*$", stext, re.M)
        report(label, m.group(0) if m else None, want)
        if m:
            new_stext = new_stext.replace(m.group(0), want)
    want = scar_row("**Total**", total)
    m = re.search(r"^\| \*\*Total\*\* \|.*$", stext, re.M)
    report("Total", m.group(0) if m else None, want)
    if m:
        new_stext = new_stext.replace(m.group(0), want)

    if write:
        for p, old, new in ((LEDGER, ltext, new_ltext), (BACKLOG, btext, new_btext), (SCAR, stext, new_stext)):
            if old != new:
                with open(os.path.join(ROOT, p), "w", encoding="utf-8") as f:
                    f.write(new)
                print(f"wrote {p}")
        return 0
    if diffs:
        print(f"\n{len(diffs)} stated value(s) differ; run with --write to update.")
        return 1
    print("\nall stated values match")
    return 0


if __name__ == "__main__":
    sys.exit(main())
