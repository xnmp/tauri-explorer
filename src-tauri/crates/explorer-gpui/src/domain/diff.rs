//! Unified-diff parsing for the SCM diff view (`domain/diff.ts`, #55): the
//! text `explorer_platform::git::git_diff` returns, as a line stream with
//! kinds and old/new line numbers, plus the view's badge.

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

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedDiff {
    pub binary: bool,
    pub added: bool,
    pub deleted: bool,
    pub old_path: Option<String>,
    pub new_path: Option<String>,
    pub lines: Vec<DiffLine>,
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
    let mut raw: Vec<&str> = if text.is_empty() {
        Vec::new()
    } else {
        text.split('\n').collect()
    };
    if raw.last() == Some(&"") {
        raw.pop();
    }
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
    for line in raw {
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
    out
}

/// `visibleDiffLines`: file headers and git metadata are not drawn.
pub fn visible_lines(parsed: &ParsedDiff) -> Vec<&DiffLine> {
    parsed
        .lines
        .iter()
        .filter(|l| !matches!(l.kind, LineKind::Header | LineKind::Meta))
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
}
