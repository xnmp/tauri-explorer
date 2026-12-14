//! Report Issue rules (`domain/user-report.ts`, `report-diagnostics.ts`,
//! `report-sections.ts`, `user-report-route.ts`, `crash-report-draft.ts`):
//! attachment admission with the dialog's messages, the GitHub fallback URL,
//! the toasts for each failure, and fitting diagnostic sections into the
//! room the description leaves so the preview is exactly what is sent.
//! Assembly, the native checks and sending are `explorer_platform::user_report`.
//! Lengths are UTF-16 units, as the WebView and the relay count them.

pub const MAX_ATTACHMENTS: usize = 3;
pub const MAX_ATTACHMENT_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_ATTACHMENTS_BYTES: usize = 3 * 1024 * 1024;
pub const MAX_TITLE_UNITS: usize = 120;
pub const MAX_DESCRIPTION_UNITS: usize = 8000;
pub const MAX_CONTACT_UNITS: usize = 100;

/// The issue kind (`UserReportKind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    Bug,
    Feature,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Bug => "bug",
            Kind::Feature => "feature",
        }
    }
}

/// UTF-16 length, as JS `length` counts.
pub fn units(value: &str) -> usize {
    value.encode_utf16().count()
}

/// Keeps at most `max` UTF-16 units (an input's `maxlength`).
pub fn clip_units(value: &str, max: usize) -> String {
    let mut used = 0;
    value
        .chars()
        .take_while(|c| {
            used += c.len_utf16();
            used <= max
        })
        .collect()
}

/// The media type the picker assigns a file by its extension (the input's
/// `accept` list); `None` is refused.
pub fn media_type_for(name: &str) -> Option<&'static str> {
    let ext = std::path::Path::new(name)
        .extension()?
        .to_str()?
        .to_ascii_lowercase();
    Some(match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        _ => return None,
    })
}

/// The attachment media types the report accepts, as `'static` names: a
/// clipboard attachment's type from the platform maps onto one, or is
/// refused.
pub fn known_media_type(media_type: &str) -> Option<&'static str> {
    [
        "image/png",
        "image/jpeg",
        "image/gif",
        "video/mp4",
        "video/webm",
        "video/quicktime",
    ]
    .into_iter()
    .find(|known| *known == media_type)
}

/// A picked file before its bytes are read (`UserReportAttachmentFile`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickedFile {
    pub name: String,
    /// `None`: not an accepted type.
    pub media_type: Option<&'static str>,
    pub size: usize,
}

/// Attachments already in the draft.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Usage {
    pub count: usize,
    pub bytes: usize,
}

/// `validateUserReportAttachmentFiles`: the dialog's message for the first
/// limit `files` break on top of `existing`, or `None`.
pub fn validate_files(files: &[PickedFile], existing: Usage) -> Option<String> {
    if existing.count + files.len() > MAX_ATTACHMENTS {
        return Some(format!("Attach up to {MAX_ATTACHMENTS} images and videos."));
    }
    let mut added = 0;
    for file in files {
        let Some(media_type) = file.media_type else {
            return Some("Attachments must be PNG, JPEG, GIF, MP4, WebM, or MOV.".into());
        };
        let name = |fallback: &str| {
            if file.name.is_empty() {
                fallback.to_string()
            } else {
                file.name.clone()
            }
        };
        if file.size == 0 {
            return Some(format!("{} is empty.", name("The selected attachment")));
        }
        if file.size > MAX_ATTACHMENT_BYTES {
            return Some(if media_type.starts_with("video/") {
                format!(
                    "{} is too large (2 MiB maximum). Try a shorter clip or a recording at lower quality.",
                    name("The clip")
                )
            } else {
                format!("{} must be 2 MiB or smaller.", name("Each image"))
            });
        }
        added += file.size;
    }
    if existing.bytes + added > MAX_ATTACHMENTS_BYTES {
        return Some("Attachments must total 3 MiB or less.".into());
    }
    None
}

/// `validateUserReportAttachments`: read bytes must match their type
/// (the platform's magic check, shared with the native boundary), then the
/// limits hold against the selection as it is now.
pub fn validate_read(read: &[(String, &'static str, Vec<u8>)], existing: Usage) -> Option<String> {
    for (name, media_type, bytes) in read {
        if !explorer_platform::media_magic::valid_media_magic(media_type, bytes) {
            return Some(format!(
                "{name} is invalid: its bytes do not match its media type."
            ));
        }
    }
    let files: Vec<PickedFile> = read
        .iter()
        .map(|(name, media_type, bytes)| PickedFile {
            name: name.clone(),
            media_type: Some(media_type),
            size: bytes.len(),
        })
        .collect();
    validate_files(&files, existing)
}

const NOTHING_SENT: &str = "Couldn't reach the report server \u{2014} nothing was sent";

/// `userReportFallbackNotice`: the toast for a definite failure that falls
/// back to GitHub's form. `submission_uncertain` never reaches it.
pub fn fallback_notice(kind: &str) -> String {
    match kind {
        "network_unreachable" => format!("{NOTHING_SENT}. Opening GitHub instead"),
        "daily_cap" => "Reports are temporarily unavailable \u{2014} opening GitHub instead".into(),
        "authentication_failed" => "GitHub didn't accept your saved token, so nothing was sent \u{2014} opening GitHub instead. Update the token in Settings \u{2192} Issue Reports".into(),
        "credential_unavailable" => "Couldn't read your saved GitHub token (credential storage is locked) \u{2014} opening GitHub instead".into(),
        _ => "Could not submit in-app \u{2014} opening GitHub instead".into(),
    }
}

/// `userReportAttachmentFailureMessage`.
pub fn attachment_failure_message(kind: &str, detail: &str) -> String {
    let retry = "Your text is saved; images and videos remain available until this window closes.";
    let detail = detail.trim();
    let reason = if detail.is_empty() {
        String::new()
    } else {
        let stop = if detail.ends_with(['.', '!', '?']) {
            ""
        } else {
            "."
        };
        format!(" Reason: {detail}{stop}")
    };
    match kind {
        "attachment_uploader_unavailable" => {
            format!("Could not reach an attachment uploader. {retry}")
        }
        "attachment_upload_failed" => format!("Could not upload the attachment. {retry}"),
        "malformed_input" => format!(
            "One of your attached images or videos is not valid.{reason} {retry} Reopen Report Issue, remove it, and try again."
        ),
        "daily_cap" => format!("Reports are temporarily unavailable. {retry}"),
        "network_unreachable" => format!("{NOTHING_SENT}. {retry}"),
        "rate_limited" => format!("Too many reports were submitted. {retry} Try again later."),
        _ => format!("Could not submit the report with its attachments.{reason} {retry}"),
    }
}

/// The toast for a report that may have been created anyway.
pub const UNCERTAIN: &str = "The report may have been submitted. Check recent issues before retrying. Text is saved; images and videos remain until this window closes.";
/// The toast when the draft cannot fit GitHub's browser form.
pub const TOO_LONG: &str = "Report is too long for GitHub\u{2019}s browser form. Your draft is saved; reopen Report Issue to retry.";
/// The toast when the browser fallback could not open.
pub const BROWSER_FAILED: &str =
    "Could not open GitHub. Your draft is saved; reopen Report Issue to retry.";

pub use explorer_platform::user_report_github::ReportTokenState;

/// Which submission path a report takes (`user-report-route.ts`, #1455).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    GitHubToken,
    Relay,
}

/// `userReportRoute`: a saved GitHub token creates the issue directly as that
/// user only when there are no attachments (attachments need the relay's
/// public hosting).
pub fn route(token_state: ReportTokenState, attachment_count: usize) -> Route {
    if token_state == ReportTokenState::Configured && attachment_count == 0 {
        Route::GitHubToken
    } else {
        Route::Relay
    }
}

/// `userReportRouteNotice`: one sentence for the report dialog saying who
/// the issue will be filed as.
pub fn route_notice(token_state: ReportTokenState, attachment_count: usize) -> &'static str {
    if route(token_state, attachment_count) == Route::GitHubToken {
        return "It will be created by your GitHub account, using the token saved in Settings.";
    }
    if token_state == ReportTokenState::Configured {
        return "Reports with images or videos are sent anonymously through the Tauri Explorer report service, not your GitHub token.";
    }
    "It is sent anonymously through the Tauri Explorer report service."
}

const ISSUES_URL: &str = "https://github.com/xnmp/tauri-explorer/issues/new";
const MAX_GITHUB_ISSUE_URL_CHARS: usize = 6000;

/// `stripControls`: C0 controls except tab, LF and CR, and DEL.
fn strip_controls(value: &str) -> String {
    value
        .chars()
        .filter(|&c| !((c < '\u{20}' && !matches!(c, '\t' | '\n' | '\r')) || c == '\u{7f}'))
        .collect()
}

/// `URLSearchParams` serialisation (application/x-www-form-urlencoded).
fn form_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for b in value.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'*' | b'-' | b'.' | b'_' => {
                out.push(b as char)
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn bounded_issue_url(title: &str, body: &str, labels: &str) -> Option<String> {
    let url = format!(
        "{ISSUES_URL}?title={}&body={}&labels={}",
        form_encode(title),
        form_encode(body),
        form_encode(labels)
    );
    (units(&url) <= MAX_GITHUB_ISSUE_URL_CHARS).then_some(url)
}

/// A reporter-approved diagnostic section (`ReportDiagnostic`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagnosticKind {
    CrashReport,
    SlowLoads,
    RecentErrors,
    RecentActions,
}

impl DiagnosticKind {
    fn heading(self) -> &'static str {
        match self {
            DiagnosticKind::CrashReport => "Crash report",
            DiagnosticKind::SlowLoads => "Slow folder-load diagnostics",
            DiagnosticKind::RecentErrors => "Recent errors",
            DiagnosticKind::RecentActions => "Recent actions",
        }
    }

    /// The platform's kind, for the submission.
    pub fn platform(self) -> explorer_platform::user_report::DiagnosticKind {
        use explorer_platform::user_report::DiagnosticKind as P;
        match self {
            DiagnosticKind::CrashReport => P::CrashReport,
            DiagnosticKind::SlowLoads => P::SlowLoads,
            DiagnosticKind::RecentErrors => P::RecentErrors,
            DiagnosticKind::RecentActions => P::RecentActions,
        }
    }
}

/// What the fallback needs of a draft.
#[derive(Debug, Clone, Default)]
pub struct FallbackDraft<'a> {
    pub title: &'a str,
    pub body: &'a str,
    pub contact: &'a str,
    pub kind: Kind,
    pub diagnostics: &'a [(DiagnosticKind, String)],
}

fn fallback_block(kind: DiagnosticKind, text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    let longest = text
        .split(|c| c != '`')
        .map(str::len)
        .max()
        .unwrap_or(0)
        .max(2);
    let fence = "`".repeat(longest + 1);
    format!(
        "<details><summary>{}</summary>\n\n{fence}text\n{text}\n{fence}\n\n</details>",
        kind.heading()
    )
}

/// `userReportFallbackUrl`: GitHub's new-issue form prefilled with the
/// draft, diagnostics while they fit, or `None` when even the reporter's own
/// words do not fit (never truncated).
pub fn fallback_url(draft: &FallbackDraft<'_>) -> Option<String> {
    // `\s*\r?\n\s*` → one space: blank lines collapse too.
    let title = strip_controls(draft.title)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .trim()
        .to_string();
    let description = strip_controls(draft.body).trim().to_string();
    let contact = strip_controls(draft.contact).trim().to_string();
    let contact = if contact.is_empty() {
        String::new()
    } else {
        format!("How to reach me: {contact}")
    };
    let body = [description, contact]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    let labels = match draft.kind {
        Kind::Bug => "bug",
        Kind::Feature => "enhancement",
    };
    let blocks: Vec<String> = draft
        .diagnostics
        .iter()
        .map(|(kind, text)| fallback_block(*kind, strip_controls(text).trim()))
        .filter(|b| !b.is_empty())
        .collect();
    for keep in (1..=blocks.len()).rev() {
        let full = std::iter::once(body.clone())
            .chain(blocks[..keep].iter().cloned())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");
        if let Some(url) = bounded_issue_url(&title, &full, labels) {
            return Some(url);
        }
    }
    bounded_issue_url(&title, &body, labels)
}

// ── Diagnostics budget (`report-diagnostics.ts`) ─────────────────────────

pub const MAX_DIAGNOSTIC_UNITS: usize = 6000;
pub const MIN_DIAGNOSTIC_UNITS: usize = 200;
const WRAPPER_UNITS: usize = 100;
const MAX_RELAY_BODY_UNITS: usize = 8500;
const BODY_OVERHEAD_UNITS: usize = 600;
pub const TRUNCATED: &str = "\u{2026} (truncated to fit the report)";

/// Units left for every section after the reporter's own text.
pub fn diagnostics_budget(description: &str, contact: &str) -> usize {
    MAX_RELAY_BODY_UNITS
        .saturating_sub(BODY_OVERHEAD_UNITS)
        .saturating_sub(units(description.trim()))
        .saturating_sub(units(contact.trim()))
}

/// The share of `budget` one section may use.
pub fn section_budget(budget: usize) -> usize {
    budget
        .saturating_sub(WRAPPER_UNITS)
        .min(MAX_DIAGNOSTIC_UNITS)
}

/// What a fitted section leaves for the ones after it.
pub fn budget_after(budget: usize, text: &str) -> usize {
    if text.is_empty() {
        budget
    } else {
        budget.saturating_sub(units(text) + WRAPPER_UNITS)
    }
}

/// Controls the platform's `sanitize` drops (Cc except line breaks), removed
/// here so the preview shows exactly what is sent.
fn strip_unsent(value: &str) -> String {
    value
        .chars()
        .filter(|&c| !(c.is_control() && c != '\n' && c != '\r'))
        .collect()
}

/// `fitTextForReport`: the leading whole lines within `max` units, marked
/// when cut; "" when the room is too small to help.
pub fn fit_text(text: &str, max: usize) -> String {
    let trimmed = strip_unsent(text);
    let trimmed = trimmed.trim();
    if trimmed.is_empty() || max < MIN_DIAGNOSTIC_UNITS {
        return String::new();
    }
    if units(trimmed) <= max {
        return trimmed.to_string();
    }
    let room = max - units(TRUNCATED) - 1;
    let mut kept: Vec<&str> = Vec::new();
    let mut used = 0;
    for line in trimmed.split('\n') {
        let cost = units(line) + usize::from(!kept.is_empty());
        if used + cost > room {
            break;
        }
        kept.push(line);
        used += cost;
    }
    let head = if kept.is_empty() {
        clip_units(trimmed, room)
    } else {
        kept.join("\n")
    };
    format!("{head}\n{TRUNCATED}")
}

/// An opt-in section (`OPT_IN_SECTIONS`): off on every open, bug reports
/// only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptInSection {
    pub kind: DiagnosticKind,
    pub label: &'static str,
    pub toggle: &'static str,
    pub hint: &'static str,
}

pub fn opt_in_sections() -> [OptInSection; 2] {
    [
        OptInSection {
            kind: DiagnosticKind::RecentErrors,
            label: "Recent errors",
            toggle: "Include recent errors",
            hint: "Warning and error lines from this session and the previous one, as Tauri Explorer logged them. Your home folder is shown as ~, but lines can still mention other folder or file names; they will be public in the issue.",
        },
        OptInSection {
            kind: DiagnosticKind::RecentActions,
            label: "Recent actions",
            toggle: "Include my recent actions",
            hint: "The last commands, view changes and navigation steps of this session, by name only. No folder paths, file names or typed text are recorded.",
        },
    ]
}

/// One planned section: the text it would send, whether it is offered, and
/// whether it is sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Planned {
    pub section: OptInSection,
    pub text: String,
    pub offered: bool,
    pub included: bool,
}

/// `planOptInSections`: fit each candidate into what is left, in order;
/// only ticked sections use room.
pub fn plan_opt_in(
    candidates: &[(DiagnosticKind, String)],
    ticked: &[DiagnosticKind],
    budget: usize,
) -> Vec<Planned> {
    let mut remaining = budget;
    opt_in_sections()
        .into_iter()
        .map(|section| {
            let candidate = candidates
                .iter()
                .find(|(k, _)| *k == section.kind)
                .map_or("", |(_, t)| t.as_str());
            let text = fit_text(candidate, section_budget(remaining));
            let offered = !text.is_empty();
            let included = offered && ticked.contains(&section.kind);
            if included {
                remaining = budget_after(remaining, &text);
            }
            Planned {
                section,
                text,
                offered,
                included,
            }
        })
        .collect()
}

// ── Crash drafts (`crash-report-draft.ts`) ───────────────────────────────

/// The `panic:` line of a crash file.
pub fn crash_panic_message(contents: &str) -> String {
    contents
        .lines()
        .find_map(|l| l.strip_prefix("panic: "))
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .unwrap_or("unknown error")
        .to_string()
}

/// "Crash: <message>", clipped to 80 characters.
pub fn crash_title(contents: &str) -> String {
    let message = crash_panic_message(contents)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let clipped = if units(&message) > 80 {
        format!("{}\u{2026}", clip_units(&message, 79))
    } else {
        message
    };
    format!("Crash: {clipped}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn route_uses_github_token_only_when_configured_and_without_attachments() {
        assert_eq!(route(ReportTokenState::Configured, 0), Route::GitHubToken);
        assert_eq!(route(ReportTokenState::Configured, 1), Route::Relay);
        assert_eq!(route(ReportTokenState::Absent, 0), Route::Relay);
        assert_eq!(route(ReportTokenState::Unavailable, 0), Route::Relay);
        assert!(route_notice(ReportTokenState::Configured, 0).contains("your GitHub account"));
        assert!(route_notice(ReportTokenState::Configured, 2).contains("not your GitHub token"));
        assert!(route_notice(ReportTokenState::Absent, 0).contains("anonymously"));
        assert!(route_notice(ReportTokenState::Unavailable, 0).contains("anonymously"));
    }

    fn file(name: &str, size: usize) -> PickedFile {
        PickedFile {
            name: name.into(),
            media_type: media_type_for(name),
            size,
        }
    }

    #[test]
    fn picked_files_hit_each_limit_with_the_dialogs_message() {
        let none = Usage::default();
        assert_eq!(validate_files(&[file("a.png", 10)], none), None);
        assert_eq!(
            validate_files(&[file("notes.txt", 10)], none).unwrap(),
            "Attachments must be PNG, JPEG, GIF, MP4, WebM, or MOV."
        );
        assert_eq!(
            validate_files(&[file("empty.png", 0)], none).unwrap(),
            "empty.png is empty."
        );
        let four: Vec<_> = (0..4).map(|i| file(&format!("{i}.png"), 1)).collect();
        assert!(validate_files(&four, none).unwrap().contains("up to 3"));
        assert!(
            validate_files(&[file("a.png", 1)], Usage { count: 3, bytes: 3 })
                .unwrap()
                .contains("up to 3")
        );
        assert_eq!(
            validate_files(&[file("big.png", MAX_ATTACHMENT_BYTES + 1)], none).unwrap(),
            "big.png must be 2 MiB or smaller."
        );
        assert!(
            validate_files(&[file("clip.mov", MAX_ATTACHMENT_BYTES + 1)], none)
                .unwrap()
                .contains("Try a shorter clip")
        );
        let used = Usage {
            count: 1,
            bytes: 1600 * 1024,
        };
        assert_eq!(
            validate_files(&[file("b.png", 1600 * 1024)], used).unwrap(),
            "Attachments must total 3 MiB or less."
        );
    }

    #[test]
    fn read_bytes_must_match_their_type() {
        let png = b"\x89PNG\r\n\x1a\n0000".to_vec();
        assert_eq!(
            validate_read(
                &[("a.png".into(), "image/png", png.clone())],
                Usage::default()
            ),
            None
        );
        assert_eq!(
            validate_read(
                &[("a.png".into(), "image/png", b"text".to_vec())],
                Usage::default()
            )
            .unwrap(),
            "a.png is invalid: its bytes do not match its media type."
        );
    }

    #[test]
    fn the_fallback_url_carries_the_draft_and_refuses_to_truncate() {
        let url = fallback_url(&FallbackDraft {
            title: "Keep my\n\n  feature title",
            body: "Keep my typed description \u{1F41B}",
            contact: "@me",
            kind: Kind::Feature,
            diagnostics: &[],
        })
        .unwrap();
        assert!(url.starts_with(
            "https://github.com/xnmp/tauri-explorer/issues/new?title=Keep+my+feature+title&body="
        ));
        assert!(
            url.contains("Keep+my+typed+description+%F0%9F%90%9B%0A%0AHow+to+reach+me%3A+%40me")
        );
        assert!(url.ends_with("&labels=enhancement"));
        let long = "\u{1F41B}".repeat(4000);
        assert_eq!(
            fallback_url(&FallbackDraft {
                title: "t",
                body: &long,
                ..Default::default()
            }),
            None
        );
    }

    #[test]
    fn the_fallback_drops_diagnostics_before_the_reporters_words() {
        let diagnostics = [(DiagnosticKind::CrashReport, "x".repeat(7000))];
        let url = fallback_url(&FallbackDraft {
            title: "t",
            body: "mine",
            diagnostics: &diagnostics,
            ..Default::default()
        })
        .unwrap();
        assert!(url.contains("mine"));
        assert!(!url.contains("Crash+report"), "too big to ride along");
        let small = [(DiagnosticKind::CrashReport, "panic: boom".to_string())];
        let url = fallback_url(&FallbackDraft {
            title: "t",
            body: "mine",
            diagnostics: &small,
            ..Default::default()
        })
        .unwrap();
        assert!(url.contains("%3Csummary%3ECrash+report"));
    }

    #[test]
    fn failure_messages_name_the_cause() {
        assert!(fallback_notice("daily_cap").starts_with("Reports are temporarily unavailable"));
        assert!(fallback_notice("network_unreachable").contains("nothing was sent"));
        let m = attachment_failure_message("malformed_input", "bad bytes");
        assert!(m.contains("not valid. Reason: bad bytes."));
        assert!(
            attachment_failure_message("network_unreachable", "").contains("Your text is saved")
        );
    }

    #[test]
    fn fitting_keeps_whole_leading_lines_and_marks_the_cut() {
        assert_eq!(fit_text("short\n", 1000), "short");
        assert_eq!(
            fit_text("x", MIN_DIAGNOSTIC_UNITS - 1),
            "",
            "too little room"
        );
        let text = (0..100)
            .map(|i| format!("line {i:03} ........"))
            .collect::<Vec<_>>()
            .join("\n");
        let fitted = fit_text(&text, 300);
        assert!(units(&fitted) <= 300, "{}", units(&fitted));
        assert!(fitted.starts_with("line 000"));
        assert!(fitted.ends_with(TRUNCATED));
        assert!(
            fitted.lines().rev().nth(1).unwrap().ends_with('.'),
            "whole lines"
        );
        assert_eq!(
            fit_text("a\u{1}b", 1000),
            "ab",
            "unsent controls never preview"
        );
    }

    #[test]
    fn opt_in_sections_are_offered_unticked_and_share_the_room() {
        let candidates = [
            (DiagnosticKind::RecentErrors, "error line".to_string()),
            (DiagnosticKind::RecentActions, String::new()),
        ];
        let plan = plan_opt_in(&candidates, &[], 5000);
        assert!(plan[0].offered && !plan[0].included);
        assert!(!plan[1].offered, "nothing recorded, nothing offered");
        let plan = plan_opt_in(&candidates, &[DiagnosticKind::RecentErrors], 5000);
        assert!(plan[0].included);
        assert_eq!(plan[0].text, "error line");
        let budget = diagnostics_budget(&"d".repeat(7800), "");
        assert_eq!(budget, 100);
        assert!(!plan_opt_in(&candidates, &[], budget)[0].offered, "no room");
    }

    #[test]
    fn crash_titles_quote_the_panic() {
        assert_eq!(
            crash_title("x\npanic: index  out\tof range\n"),
            "Crash: index out of range"
        );
        assert_eq!(crash_title("nothing"), "Crash: unknown error");
        let long = format!("panic: {}", "y".repeat(200));
        assert_eq!(units(&crash_title(&long)), 7 + 80);
    }
}
