//! AI filter (#1506, `src/lib/domain/ai-filter.ts`): natural-language
//! filtering of the current folder over the host text service. The bounded
//! listing prompt, validation of the reply against the exact names sent, and
//! the request state machine whose request id is the staleness token. Pure:
//! the clock comes in as [`Now`].

use std::collections::{HashMap, HashSet};

/// Most entries one request describes.
pub const MAX_ENTRIES: usize = 2000;
/// UTF-8 bytes for instructions plus input; the service refuses more than
/// 64 KiB combined, and the margin absorbs the truncation note.
pub const MAX_BYTES: usize = 60 * 1024;
const MAX_QUERY: usize = 500;
pub const MAX_OUTPUT_TOKENS: u32 = 4096;

pub const UNAVAILABLE: &str = "AI filter needs a language model. Set one up in Settings → AI.";
pub const EMPTY_QUERY: &str =
    "Type what you are looking for, then press Alt+Enter for an AI filter.";
pub const MALFORMED: &str = "The language model did not return a list of matching items.";
/// The box's hint while it is focused and a model is available.
/// The hint's `<kbd>`, the start of [`HINT`].
pub const HINT_KEY: &str = "Alt+Enter";
pub const HINT: &str = "Alt+Enter AI filter";

pub const INSTRUCTIONS: &str = "You filter a file manager's folder listing for a user.\n\
Each listing line is: kind (d = folder, f = file), name, extension, size in bytes (- for folders), modified local time.\n\
Select every entry that satisfies the user's request, interpreting relative dates against the stated current time.\n\
Reply with JSON only, no prose or code fences: {\"names\":[\"exact name\", ...]}.\n\
Copy names exactly as listed. Reply {\"names\":[]} when nothing matches.";

/// One listed entry, as the prompt describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    /// Local `YYYY-MM-DD HH:MM`, or empty when unknown.
    pub modified: String,
}

/// The request's clock: local `YYYY-MM-DD HH:MM`, the UTC offset in
/// seconds and the weekday's English name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Now {
    pub local: String,
    pub offset_secs: i32,
    pub weekday: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prompt {
    pub instructions: String,
    pub input: String,
    /// Exact names the model saw; replies are checked against these.
    pub sent: Vec<String>,
    /// Entries in the folder before truncation.
    pub total: usize,
    pub truncated: bool,
}

fn cell(text: &str) -> String {
    text.replace(['\t', '\r', '\n'], " ")
}

fn extension(entry: &Entry) -> String {
    if entry.is_dir {
        return String::new();
    }
    match entry.name.rfind('.') {
        Some(dot) if dot > 0 => entry.name[dot + 1..].to_lowercase(),
        _ => String::new(),
    }
}

pub fn entry_line(entry: &Entry) -> String {
    let kind = if entry.is_dir { "d" } else { "f" };
    let size = if entry.is_dir {
        "-".to_string()
    } else {
        entry.size.to_string()
    };
    [
        kind.to_string(),
        cell(&entry.name),
        extension(entry),
        size,
        entry.modified.clone(),
    ]
    .join("\t")
}

/// Control characters become spaces, then trimmed and capped at 500 chars.
pub fn normalize_query(query: &str) -> String {
    let mut out = String::with_capacity(query.len());
    let mut in_control = false;
    for c in query.chars() {
        if c.is_control() {
            if !in_control {
                out.push(' ');
            }
            in_control = true;
        } else {
            out.push(c);
            in_control = false;
        }
    }
    out.trim().chars().take(MAX_QUERY).collect()
}

fn utc_offset(secs: i32) -> String {
    let minutes = secs / 60;
    let sign = if minutes >= 0 { '+' } else { '-' };
    let abs = minutes.abs();
    format!("UTC{sign}{:02}:{:02}", abs / 60, abs % 60)
}

/// The request for `query` over `entries` (in display order): entries are
/// included until the entry cap or byte budget runs out, and the model is
/// told when the listing was cut.
pub fn build_prompt(query: &str, directory: &str, entries: &[Entry], now: &Now) -> Prompt {
    let request = normalize_query(query);
    let total = entries.len();
    let header = [
        format!("Request: {request}"),
        format!(
            "Current time: {} ({}, {})",
            now.local,
            utc_offset(now.offset_secs),
            now.weekday
        ),
        format!("Folder: {}", cell(directory)),
    ];
    let reserve = INSTRUCTIONS.len() + header.join("\n").len() + 160;
    let mut used = reserve;
    let mut lines = Vec::new();
    let mut sent = Vec::new();
    for entry in entries {
        if sent.len() >= MAX_ENTRIES {
            break;
        }
        let line = entry_line(entry);
        let size = line.len() + 1;
        if used + size > MAX_BYTES {
            break;
        }
        used += size;
        lines.push(line);
        sent.push(entry.name.clone());
    }
    let truncated = sent.len() < total;
    let summary = if truncated {
        format!(
            "Entries (listing truncated: {} of {total} shown; consider only these):",
            sent.len()
        )
    } else {
        format!("Entries ({total}):")
    };
    let input = header
        .into_iter()
        .chain(std::iter::once(summary))
        .chain(lines)
        .collect::<Vec<_>>()
        .join("\n");
    Prompt {
        instructions: INSTRUCTIONS.to_string(),
        input,
        sent,
        total,
        truncated,
    }
}

/// The JSON values a reply may hold, in the order both AI replies are read
/// (`candidates` in `ai-filter.ts` and `ai-column.ts`): the whole reply or
/// its first fenced block, then the outermost object, then the outermost
/// array inside prose.
pub(crate) fn json_candidates(text: &str) -> impl Iterator<Item = serde_json::Value> + '_ {
    let body = fenced(text).unwrap_or(text).trim();
    let spans = [('{', '}'), ('[', ']')]
        .into_iter()
        .filter_map(move |(open, close)| {
            let (start, end) = (body.find(open)?, body.rfind(close)?);
            (end > start).then(|| &body[start..=end])
        });
    std::iter::once(body)
        .chain(spans)
        .filter_map(|source| serde_json::from_str(source).ok())
}

/// The first ```` ``` ```` block, without a `json` tag (any case).
fn fenced(text: &str) -> Option<&str> {
    let start = text.find("```")?;
    let rest = &text[start + 3..];
    let rest = match rest.get(..4) {
        Some(tag) if tag.eq_ignore_ascii_case("json") => &rest[4..],
        _ => rest,
    };
    let end = rest.find("```")?;
    Some(&rest[..end])
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Matches {
    /// Matched names, in reply order, without duplicates.
    pub names: Vec<String>,
    /// Reply items that named nothing that was sent.
    pub ignored: usize,
}

/// Checks a reply against the names that were sent. Exact names win; a
/// unique case-insensitive match is accepted; anything else is ignored and
/// counted. A reply without a names list is an error.
pub fn parse_response(text: &str, sent: &[String]) -> Result<Matches, String> {
    let value = json_candidates(text).next();
    let list = match &value {
        Some(serde_json::Value::Array(items)) => items,
        Some(serde_json::Value::Object(o)) => match o.get("names") {
            Some(serde_json::Value::Array(items)) => items,
            _ => return Err(MALFORMED.into()),
        },
        _ => return Err(MALFORMED.into()),
    };
    let exact: HashSet<&str> = sent.iter().map(String::as_str).collect();
    let mut folded: HashMap<String, Option<&str>> = HashMap::new();
    for name in sent {
        folded
            .entry(name.to_lowercase())
            .and_modify(|v| *v = None)
            .or_insert(Some(name));
    }
    let mut names = Vec::new();
    let mut seen = HashSet::new();
    let mut ignored = 0;
    for item in list {
        let matched = item.as_str().and_then(|name| {
            if exact.contains(name) {
                Some(name)
            } else {
                folded.get(&name.to_lowercase()).copied().flatten()
            }
        });
        match matched {
            Some(name) => {
                if seen.insert(name) {
                    names.push(name.to_string());
                }
            }
            None => ignored += 1,
        }
    }
    Ok(Matches { names, ignored })
}

// ── State machine ─────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub request_id: String,
    pub query: String,
    /// The folder the request describes; a result for another is stale.
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum State {
    #[default]
    Idle,
    Loading(Target),
    Applied {
        target: Target,
        names: HashSet<String>,
        sent: usize,
        total: usize,
        truncated: bool,
    },
    Error {
        target: Target,
        message: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Matched {
        names: Vec<String>,
        sent: usize,
        total: usize,
        truncated: bool,
    },
    Failed(String),
}

impl State {
    /// Whether the AI state replaces the box's substring filter: while it
    /// loads the whole folder shows, once applied only the matches.
    pub fn owns_listing(&self) -> bool {
        matches!(self, State::Loading(_) | State::Applied { .. })
    }

    /// The names the listing keeps: `None` shows everything.
    pub fn names(&self) -> Option<&HashSet<String>> {
        match self {
            State::Applied { names, .. } => Some(names),
            _ => None,
        }
    }

    pub fn target(&self) -> Option<&Target> {
        match self {
            State::Idle => None,
            State::Loading(t)
            | State::Applied { target: t, .. }
            | State::Error { target: t, .. } => Some(t),
        }
    }

    /// Settles the request `request_id` issued for the folder the pane
    /// shows now. Anything else is stale and leaves the state unchanged:
    /// another request superseded it, it was cleared, or the pane moved on.
    pub fn settle(&self, request_id: &str, current_path: &str, outcome: Outcome) -> Option<State> {
        let State::Loading(target) = self else {
            return None;
        };
        if target.request_id != request_id || target.path != current_path {
            return None;
        }
        let target = target.clone();
        Some(match outcome {
            Outcome::Failed(message) => State::Error { target, message },
            Outcome::Matched {
                names,
                sent,
                total,
                truncated,
            } => State::Applied {
                target,
                names: names.into_iter().collect(),
                sent,
                total,
                truncated,
            },
        })
    }

    /// The box's one-line status.
    pub fn status(&self) -> Option<String> {
        match self {
            State::Idle => None,
            State::Loading(_) => Some("AI filtering… Esc to cancel".into()),
            State::Error { message, .. } => Some(message.clone()),
            State::Applied {
                names,
                sent,
                total,
                truncated,
                ..
            } => {
                let count = names.len();
                let matched = match count {
                    0 => "No items match".to_string(),
                    1 => "1 item matches".to_string(),
                    n => format!("{n} items match"),
                };
                let scope = if *truncated {
                    format!(" (AI saw the first {sent} of {total})")
                } else {
                    String::new()
                };
                Some(format!("{matched}{scope} · Esc to clear"))
            }
        }
    }
}

/// The toast an outcome raises (#1522): every outcome that is not a
/// non-empty result says so, so Alt+Enter never looks like it did nothing.
/// `None` for a non-empty match (the listing itself is the answer).
pub fn notice(state: &State) -> Option<(String, bool)> {
    match state {
        State::Applied { names, target, .. } if names.is_empty() => Some((
            format!("AI filter: no items match \"{}\"", target.query),
            false,
        )),
        State::Error { message, .. } => Some((message.clone(), true)),
        _ => None,
    }
}

/// The unavailable message, with the service's reason when it gave one.
pub fn unavailable(reason: Option<&str>) -> String {
    match reason.map(str::trim).filter(|r| !r.is_empty()) {
        Some(reason) => format!("{UNAVAILABLE} ({reason})"),
        None => UNAVAILABLE.to_string(),
    }
}

/// Alt+Enter in the filter box. A right Alt mapped to AltGraph arrives
/// with Ctrl+Alt on some platforms and counts as Alt too (#1522); Shift or
/// the platform key make it something else.
pub fn is_ai_filter_key(key: &str, alt: bool, control: bool, shift: bool, platform: bool) -> bool {
    key == "enter" && alt && !shift && !platform && (!control || cfg!(windows))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, is_dir: bool) -> Entry {
        Entry {
            name: name.into(),
            is_dir,
            size: 12,
            modified: "2026-12-01 09:30".into(),
        }
    }

    fn now() -> Now {
        Now {
            local: "2026-12-07 10:00".into(),
            offset_secs: 3600,
            weekday: "Monday".into(),
        }
    }

    #[test]
    fn the_prompt_states_request_time_folder_and_tab_separated_lines() {
        let p = build_prompt(
            "  invoices\nfrom last 3 days ",
            "/home/ai-filter",
            &[entry("Invoice-0142.pdf", false), entry("Receipts", true)],
            &now(),
        );
        assert_eq!(
            p.input,
            "Request: invoices from last 3 days\n\
             Current time: 2026-12-07 10:00 (UTC+01:00, Monday)\n\
             Folder: /home/ai-filter\n\
             Entries (2):\n\
             f\tInvoice-0142.pdf\tpdf\t12\t2026-12-01 09:30\n\
             d\tReceipts\t\t-\t2026-12-01 09:30"
        );
        assert_eq!(p.instructions, INSTRUCTIONS);
        assert_eq!(p.sent, ["Invoice-0142.pdf", "Receipts"]);
        assert!(!p.truncated);
    }

    #[test]
    fn tabs_and_newlines_in_names_cannot_break_the_line_format() {
        assert_eq!(
            entry_line(&entry("a\tb\nc.TXT", false)).split('\t').count(),
            5
        );
        assert!(entry_line(&entry("a\tb\nc.TXT", false)).contains("\tt"));
    }

    #[test]
    fn a_huge_folder_is_cut_to_the_byte_budget_and_says_so() {
        let entries: Vec<Entry> = (0..5000)
            .map(|i| entry(&format!("{i:04}-{}", "x".repeat(40)), false))
            .collect();
        let p = build_prompt("q", "/d", &entries, &now());
        assert!(p.truncated);
        assert!(p.sent.len() < 5000);
        assert!(p.instructions.len() + p.input.len() <= MAX_BYTES);
        assert!(p.input.contains(&format!(
            "listing truncated: {} of 5000 shown",
            p.sent.len()
        )));
    }

    #[test]
    fn the_entry_cap_holds_even_with_tiny_names() {
        let entries: Vec<Entry> = (0..3000).map(|i| entry(&i.to_string(), false)).collect();
        assert_eq!(
            build_prompt("q", "/d", &entries, &now()).sent.len(),
            MAX_ENTRIES
        );
    }

    #[test]
    fn a_query_is_trimmed_and_capped() {
        assert_eq!(normalize_query("\u{7}a\u{1b}\u{1b}b "), "a b");
        assert_eq!(normalize_query(&"é".repeat(900)).chars().count(), 500);
        assert_eq!(normalize_query(" \n "), "");
    }

    #[test]
    fn replies_are_checked_against_the_names_sent() {
        let sent = vec![
            "Invoice-0142.pdf".to_string(),
            "invoice-0143.pdf".to_string(),
            "A.txt".to_string(),
            "a.txt".to_string(),
        ];
        let m = parse_response(
            r#"Sure: ```json
{"names":["Invoice-0142.pdf","INVOICE-0143.PDF","invented.pdf","A.TXT","Invoice-0142.pdf",7]}
```"#,
            &sent,
        )
        .unwrap();
        assert_eq!(m.names, ["Invoice-0142.pdf", "invoice-0143.pdf"]);
        // invented.pdf, the ambiguous A.TXT and the number.
        assert_eq!(m.ignored, 3);
        assert_eq!(
            parse_response(r#"here ["A.txt"] ok"#, &sent).unwrap().names,
            ["A.txt"]
        );
    }

    #[test]
    fn a_reply_without_a_list_is_an_error() {
        for bad in [
            "",
            "no idea",
            r#"{"files":[]}"#,
            "{\"names\": \"x\"}",
            "null",
        ] {
            assert_eq!(parse_response(bad, &[]), Err(MALFORMED.into()), "{bad}");
        }
    }

    fn target(id: &str, path: &str) -> Target {
        Target {
            request_id: id.into(),
            query: "invoices".into(),
            path: path.into(),
        }
    }

    #[test]
    fn only_the_live_request_for_the_current_folder_settles() {
        let loading = State::Loading(target("r2", "/a"));
        let done = Outcome::Matched {
            names: vec!["x".into()],
            sent: 3,
            total: 3,
            truncated: false,
        };
        assert_eq!(loading.settle("r1", "/a", done.clone()), None, "superseded");
        assert_eq!(loading.settle("r2", "/b", done.clone()), None, "navigated");
        assert_eq!(
            State::Idle.settle("r2", "/a", done.clone()),
            None,
            "cleared"
        );
        let applied = loading.settle("r2", "/a", done).unwrap();
        assert!(applied.owns_listing());
        assert!(applied.names().unwrap().contains("x"));
        assert_eq!(applied.status().unwrap(), "1 item matches · Esc to clear");
        assert!(loading.owns_listing() && loading.names().is_none());
        assert_eq!(loading.status().unwrap(), "AI filtering… Esc to cancel");
    }

    #[test]
    fn every_outcome_but_a_non_empty_match_raises_a_notice() {
        let loading = State::Loading(target("r", "/a"));
        let none = loading
            .settle(
                "r",
                "/a",
                Outcome::Matched {
                    names: vec![],
                    sent: 2,
                    total: 9,
                    truncated: true,
                },
            )
            .unwrap();
        assert_eq!(
            notice(&none),
            Some(("AI filter: no items match \"invoices\"".into(), false))
        );
        assert_eq!(
            none.status().unwrap(),
            "No items match (AI saw the first 2 of 9) · Esc to clear"
        );
        let failed = loading
            .settle("r", "/a", Outcome::Failed("boom".into()))
            .unwrap();
        assert!(!failed.owns_listing());
        assert_eq!(notice(&failed), Some(("boom".into(), true)));
        assert_eq!(
            unavailable(Some("no default profile")),
            format!("{UNAVAILABLE} (no default profile)")
        );
        assert_eq!(unavailable(Some(" ")), UNAVAILABLE);
    }

    #[test]
    fn alt_enter_is_the_key_and_altgraph_counts_on_windows() {
        assert!(is_ai_filter_key("enter", true, false, false, false));
        assert!(!is_ai_filter_key("enter", false, false, false, false));
        assert!(!is_ai_filter_key("enter", true, false, true, false));
        assert!(!is_ai_filter_key("enter", true, false, false, true));
        assert!(!is_ai_filter_key("a", true, false, false, false));
        assert_eq!(
            is_ai_filter_key("enter", true, true, false, false),
            cfg!(windows)
        );
    }
}
