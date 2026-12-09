//! Drift between this shell's copies of WebView settings data and the
//! WebView's TypeScript sources in this repository: `DEFAULT_SETTINGS`
//! (`src/lib/state/settings.svelte.ts`), the highest migration in
//! `src/lib/domain/settings-migration.ts` and the Settings rows' search
//! terms (`src/lib/domain/settings-rows.ts`). A change on the WebView side
//! fails here until the shell's copy follows. The parsing is deliberately
//! simple: it reads the literal shapes those files use today.

use std::path::PathBuf;

use explorer_gpui::domain::settings::{webview_defaults, CURRENT_SETTINGS_VERSION, ROWS};
use serde_json::{Map, Value};

fn webview_source(relative: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .join(relative);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The lines of the object literal that opens with `opening` (a line
/// ending in `{`), up to its closing brace at the start of a line.
fn object_body<'a>(source: &'a str, opening: &str) -> Vec<&'a str> {
    let mut lines = source.lines().skip_while(|l| !l.starts_with(opening));
    assert!(lines.next().is_some(), "`{opening}` not found");
    lines.take_while(|l| !l.starts_with('}')).collect()
}

/// A TypeScript object literal of literals (and the named constants in
/// `constants`) as JSON: line comments dropped, keys quoted, trailing
/// commas removed.
fn ts_object_to_json(body: &[&str], constants: &[(&str, String)]) -> Value {
    let mut text = String::from("{");
    for line in body {
        let line = match line.find(" //") {
            Some(at) => &line[..at],
            None => line,
        };
        text.push_str(line);
        text.push('\n');
    }
    text.push('}');
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '"' {
            out.push(c);
            while let Some(c) = chars.next() {
                out.push(c);
                if c == '\\' {
                    out.extend(chars.next());
                } else if c == '"' {
                    break;
                }
            }
        } else if c.is_ascii_alphabetic() || c == '_' {
            let mut ident = String::from(c);
            while let Some(&n) = chars.peek() {
                if n.is_ascii_alphanumeric() || n == '_' {
                    ident.push(n);
                    chars.next();
                } else {
                    break;
                }
            }
            let rest: String = chars.clone().collect();
            if rest.trim_start().starts_with(':') {
                out.push_str(&format!("\"{ident}\""));
            } else if let Some((_, value)) = constants.iter().find(|(name, _)| *name == ident) {
                out.push_str(value);
            } else {
                out.push_str(&ident);
            }
        } else {
            out.push(c);
        }
    }
    // Trailing commas.
    let mut json = String::new();
    let compact: Vec<char> = out.chars().collect();
    for (i, c) in compact.iter().enumerate() {
        if *c == ',' {
            let next = compact[i + 1..].iter().find(|c| !c.is_whitespace());
            if matches!(next, Some('}') | Some(']')) {
                continue;
            }
        }
        json.push(*c);
    }
    serde_json::from_str(&json).unwrap_or_else(|e| panic!("{e}\n{json}"))
}

fn highest_migration() -> u64 {
    webview_source("src/lib/domain/settings-migration.ts")
        .lines()
        .filter_map(|l| l.trim().strip_prefix("version: "))
        .filter_map(|v| v.trim_end_matches(',').parse::<u64>().ok())
        .max()
        .expect("migrations")
}

#[test]
fn the_settings_version_is_the_webviews_highest_migration() {
    assert_eq!(CURRENT_SETTINGS_VERSION, highest_migration());
}

#[test]
fn webview_defaults_are_the_webviews_default_settings() {
    let layout_ids = webview_source("src/lib/domain/layout-theme-ids.ts");
    let default_layout = layout_ids
        .lines()
        .find_map(|l| l.strip_prefix("export const DEFAULT_LAYOUT_ID = "))
        .map(|v| v.trim_end_matches(';').to_string())
        .expect("DEFAULT_LAYOUT_ID");
    let source = webview_source("src/lib/state/settings.svelte.ts");
    let body = object_body(&source, "const DEFAULT_SETTINGS: Settings = {");
    let parsed = ts_object_to_json(
        &body,
        &[
            ("DEFAULT_LAYOUT_ID", default_layout),
            ("CURRENT_SETTINGS_VERSION", highest_migration().to_string()),
        ],
    );
    let expected: Map<String, Value> = parsed.as_object().unwrap().clone();
    let ours = webview_defaults();
    let keys = |m: &Map<String, Value>| m.keys().cloned().collect::<Vec<_>>();
    assert_eq!(keys(&ours), keys(&expected), "the same keys");
    for (key, value) in &expected {
        // Numbers compare by value (`100` and `100.0` are one JS number).
        let same = match (value.as_f64(), ours[key].as_f64()) {
            (Some(a), Some(b)) => a == b,
            _ => *value == ours[key],
        };
        assert!(same, "{key}: WebView {value}, shell {}", ours[key]);
    }
}

/// Every `SETTINGS_ROWS` entry with a row here searches by the same terms:
/// its label, description and extra keywords. The GitHub report token
/// (`ST-R1`) has no row yet, and the Keyboard Shortcuts terms find a
/// section, not a row.
#[test]
fn settings_rows_search_by_the_webviews_terms() {
    let source = webview_source("src/lib/domain/settings-rows.ts");
    let body = object_body(&source, "export const SETTINGS_ROWS = {");
    let mut seen = 0;
    for line in body {
        let Some((id, rest)) = line.trim().split_once(": [") else {
            continue;
        };
        if matches!(id, "githubReportToken" | "keyboardShortcuts") {
            continue;
        }
        let terms: Vec<String> = serde_json::from_str(&format!("[{}", rest.trim_end_matches(',')))
            .unwrap_or_else(|e| panic!("{id}: {e}"));
        let row = ROWS
            .iter()
            .find(|r| r.label == terms[0])
            .unwrap_or_else(|| panic!("{id}: no row labelled {:?}", terms[0]));
        assert_eq!(row.search, terms[1], "{id}: search description");
        assert_eq!(
            row.keywords.to_vec(),
            terms[2..].iter().map(String::as_str).collect::<Vec<_>>(),
            "{id}: keywords"
        );
        seen += 1;
    }
    assert!(seen > 40, "parsed {seen} rows");
}
