//! Unified-diff parsing for the SCM diff view (`domain/diff.ts`, #55): the
//! text `explorer_platform::git::git_diff` returns, as a line stream with
//! kinds and old/new line numbers, the view's badge, and each hunk as a
//! patch `git apply` takes on its own (hunk staging).

use crate::domain::syntax::LineTokens;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
    Header,
    Hunk,
    Context,
    Add,
    Remove,
    Binary,
    Meta,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: LineKind,
    /// The text without its `+`/`-`/` ` marker (headers keep theirs).
    pub text: String,
    pub old_line: Option<u32>,
    pub new_line: Option<u32>,
}

/// One hunk as a complete patch (`DiffHunk`): the file preamble and the
/// hunk's own lines, which `git apply` needs together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffHunk {
    /// Index in [`ParsedDiff::lines`] of the hunk's `@@` line.
    pub line_index: usize,
    pub patch: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedDiff {
    pub binary: bool,
    pub added: bool,
    pub deleted: bool,
    pub old_path: Option<String>,
    pub new_path: Option<String>,
    pub lines: Vec<DiffLine>,
    pub hunks: Vec<DiffHunk>,
}

impl ParsedDiff {
    /// The hunk whose `@@` line is `lines[line_index]`.
    pub fn hunk_at(&self, line_index: usize) -> Option<&DiffHunk> {
        self.hunks.iter().find(|h| h.line_index == line_index)
    }
}

fn strip_prefix(p: &str) -> String {
    p.strip_prefix("a/")
        .or_else(|| p.strip_prefix("b/"))
        .unwrap_or(p)
        .to_string()
}

/// `@@ -a[,n] +b[,n] @@`: the hunk's first old and new line numbers.
fn hunk_start(line: &str) -> Option<(u32, u32)> {
    let rest = line.strip_prefix("@@ -")?;
    let (old, rest) = rest.split_once(' ')?;
    let new = rest.strip_prefix('+')?.split(' ').next()?;
    let first = |s: &str| s.split(',').next()?.parse::<u32>().ok();
    rest.contains(" @@")
        .then_some(())
        .and_then(|_| Some((first(old)?, first(new)?)))
}

/// `parseUnifiedDiff`.
pub fn parse_unified_diff(text: &str) -> ParsedDiff {
    let mut out = ParsedDiff::default();
    let (mut old, mut new, mut in_hunk) = (0u32, 0u32, false);
    let raw = raw_lines(text);
    let mut push = |kind, text: &str, old_line, new_line| {
        out.lines.push(DiffLine {
            kind,
            text: text.to_string(),
            old_line,
            new_line,
        })
    };
    let mut paths: (Option<String>, Option<String>, bool, bool, bool) =
        (None, None, false, false, false);
    for &line in &raw {
        if line.starts_with("diff --git ") {
            in_hunk = false;
            push(LineKind::Header, line, None, None);
        } else if !in_hunk && line.starts_with("--- ") {
            let p = line[4..].trim();
            if p == "/dev/null" {
                paths.2 = true;
            } else {
                paths.0 = Some(strip_prefix(p));
            }
            push(LineKind::Meta, line, None, None);
        } else if !in_hunk && line.starts_with("+++ ") {
            let p = line[4..].trim();
            if p == "/dev/null" {
                paths.3 = true;
            } else {
                paths.1 = Some(strip_prefix(p));
            }
            push(LineKind::Meta, line, None, None);
        } else if !in_hunk && line.starts_with("rename from ") {
            paths.0 = Some(line["rename from ".len()..].to_string());
            push(LineKind::Meta, line, None, None);
        } else if !in_hunk && line.starts_with("rename to ") {
            paths.1 = Some(line["rename to ".len()..].to_string());
            push(LineKind::Meta, line, None, None);
        } else if (line.starts_with("Binary files ") && line.ends_with(" differ"))
            || line.starts_with("GIT binary patch")
        {
            paths.4 = true;
            push(LineKind::Binary, line, None, None);
        } else if let Some((o, n)) = hunk_start(line) {
            old = o;
            new = n;
            in_hunk = true;
            push(LineKind::Hunk, line, None, None);
        } else if !in_hunk {
            push(LineKind::Meta, line, None, None);
        } else if let Some(body) = line.strip_prefix('+') {
            push(LineKind::Add, body, None, Some(new));
            new += 1;
        } else if let Some(body) = line.strip_prefix('-') {
            push(LineKind::Remove, body, Some(old), None);
            old += 1;
        } else if line.starts_with('\\') {
            push(LineKind::Meta, line, None, None);
        } else {
            let body = line.strip_prefix(' ').unwrap_or(line);
            push(LineKind::Context, body, Some(old), Some(new));
            old += 1;
            new += 1;
        }
    }
    out.old_path = paths.0;
    out.new_path = paths.1;
    out.added = paths.2;
    out.deleted = paths.3;
    out.binary = paths.4;
    out.hunks = extract_hunks(&raw, &out.lines);
    out
}

/// The diff text as lines, without the empty one after a final newline.
fn raw_lines(text: &str) -> Vec<&str> {
    let mut raw: Vec<&str> = if text.is_empty() {
        Vec::new()
    } else {
        text.split('\n').collect()
    };
    if raw.last() == Some(&"") {
        raw.pop();
    }
    raw
}

/// `extractDiffHunks`: each hunk as its own patch, repeating the preamble
/// (`diff --git`, `index`, `---`, `+++`) because `git apply` needs the file
/// names as well as the selected `@@` block. Aligned with the parsed hunk
/// lines by order.
fn extract_hunks(raw: &[&str], lines: &[DiffLine]) -> Vec<DiffHunk> {
    let starts: Vec<usize> = raw
        .iter()
        .enumerate()
        .filter(|(_, l)| hunk_start(l).is_some())
        .map(|(i, _)| i)
        .collect();
    let Some(&first) = starts.first() else {
        return Vec::new();
    };
    let preamble = &raw[..first];
    let rendered = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| l.kind == LineKind::Hunk)
        .map(|(i, _)| i);
    starts
        .iter()
        .enumerate()
        .zip(rendered)
        .map(|((n, &start), line_index)| {
            let end = starts.get(n + 1).copied().unwrap_or(raw.len());
            let mut patch = preamble
                .iter()
                .chain(&raw[start..end])
                .copied()
                .collect::<Vec<_>>()
                .join("\n");
            patch.push('\n');
            DiffHunk { line_index, patch }
        })
        .collect()
}

/// `visibleDiffLines`: file headers and git metadata are not drawn.
pub fn visible_lines(parsed: &ParsedDiff) -> Vec<&DiffLine> {
    visible_indexed(parsed)
        .into_iter()
        .map(|(_, l)| l)
        .collect()
}

/// [`visible_lines`] with each line's index in [`ParsedDiff::lines`] (a
/// hunk line finds its patch with [`ParsedDiff::hunk_at`]).
pub fn visible_indexed(parsed: &ParsedDiff) -> Vec<(usize, &DiffLine)> {
    parsed
        .lines
        .iter()
        .enumerate()
        .filter(|(_, l)| !matches!(l.kind, LineKind::Header | LineKind::Meta))
        .collect()
}

/// `highlightDiffLine` for every code line of `parsed`, by line index: each
/// line is tokenised alone, in the language of `path`'s extension (an
/// unknown one, or a header, hunk or meta line, has no tokens).
pub fn highlight_lines(parsed: &ParsedDiff, path: &str) -> Vec<LineTokens> {
    let lang = crate::domain::syntax::language_for_file(path);
    parsed
        .lines
        .iter()
        .map(|l| match l.kind {
            LineKind::Add | LineKind::Remove | LineKind::Context => {
                crate::domain::syntax::highlight(&l.text, lang)
                    .and_then(|mut t| t.pop())
                    .unwrap_or_default()
            }
            _ => LineTokens::new(),
        })
        .collect()
}

/// `diffSubtitle`: added / deleted / renamed, else the side shown.
pub fn subtitle(parsed: &ParsedDiff, staged: bool) -> String {
    if parsed.added {
        "added".into()
    } else if parsed.deleted {
        "deleted".into()
    } else if let (Some(old), Some(new)) = (&parsed.old_path, &parsed.new_path) {
        if old != new {
            format!("renamed from {old}")
        } else if staged {
            "staged".into()
        } else {
            "unstaged".into()
        }
    } else if staged {
        "staged".into()
    } else {
        "unstaged".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIFF: &str = "diff --git a/src/App.tsx b/src/App.tsx\nindex 1..2 100644\n--- a/src/App.tsx\n+++ b/src/App.tsx\n@@ -1,3 +1,3 @@\n keep\n-old\n+new\n-- not a header inside a hunk\n\\ No newline at end of file\n";

    #[test]
    fn lines_carry_kinds_and_both_sides_numbers() {
        let p = parse_unified_diff(DIFF);
        assert_eq!(p.old_path.as_deref(), Some("src/App.tsx"));
        assert_eq!(p.new_path.as_deref(), Some("src/App.tsx"));
        let shown: Vec<(LineKind, &str, Option<u32>, Option<u32>)> = visible_lines(&p)
            .into_iter()
            .map(|l| (l.kind, l.text.as_str(), l.old_line, l.new_line))
            .collect();
        assert_eq!(
            shown,
            [
                (LineKind::Hunk, "@@ -1,3 +1,3 @@", None, None),
                (LineKind::Context, "keep", Some(1), Some(1)),
                (LineKind::Remove, "old", Some(2), None),
                (LineKind::Add, "new", None, Some(2)),
                (
                    LineKind::Remove,
                    "- not a header inside a hunk",
                    Some(3),
                    None
                ),
            ]
        );
        assert_eq!(subtitle(&p, true), "staged");
        assert_eq!(subtitle(&p, false), "unstaged");
    }

    #[test]
    fn added_deleted_renamed_and_binary_are_recognised() {
        let added = parse_unified_diff("--- /dev/null\n+++ b/x\n@@ -0,0 +1 @@\n+x\n");
        assert_eq!(subtitle(&added, false), "added");
        let deleted = parse_unified_diff("--- a/x\n+++ /dev/null\n@@ -1 +0,0 @@\n-x\n");
        assert_eq!(subtitle(&deleted, true), "deleted");
        let renamed = parse_unified_diff("rename from a.txt\nrename to b.txt\n");
        assert_eq!(subtitle(&renamed, true), "renamed from a.txt");
        assert!(parse_unified_diff("Binary files a/x and b/x differ\n").binary);
        assert!(parse_unified_diff("").lines.is_empty());
    }

    /// `extractDiffHunks`: two hunks become two patches, each with the file
    /// preamble, its own lines (including a "No newline" marker) and a
    /// final newline, keyed by the rendered `@@` line.
    #[test]
    fn each_hunk_is_a_patch_with_the_preamble() {
        let text = "diff --git a/f b/f\nindex 1..2 100644\n--- a/f\n+++ b/f\n@@ -1,2 +1,2 @@\n-a\n+A\n b\n@@ -10,2 +10,2 @@\n y\n-z\n+Z\n\\ No newline at end of file\n";
        let p = parse_unified_diff(text);
        assert_eq!(p.hunks.len(), 2);
        let pre = "diff --git a/f b/f\nindex 1..2 100644\n--- a/f\n+++ b/f\n";
        assert_eq!(
            p.hunks[0].patch,
            format!("{pre}@@ -1,2 +1,2 @@\n-a\n+A\n b\n")
        );
        assert_eq!(
            p.hunks[1].patch,
            format!("{pre}@@ -10,2 +10,2 @@\n y\n-z\n+Z\n\\ No newline at end of file\n")
        );
        for h in &p.hunks {
            assert_eq!(p.lines[h.line_index].kind, LineKind::Hunk);
            assert_eq!(p.hunk_at(h.line_index), Some(h));
        }
        assert!(p.lines[p.hunks[1].line_index].text.starts_with("@@ -10,2"));
        let shown = visible_indexed(&p);
        assert_eq!(
            shown[0].0, p.hunks[0].line_index,
            "the first drawn line is the first hunk"
        );
        // No hunks: a binary or empty diff has nothing to apply.
        assert!(parse_unified_diff("Binary files a/x and b/x differ\n")
            .hunks
            .is_empty());
        assert!(parse_unified_diff("").hunks.is_empty());
    }
}
