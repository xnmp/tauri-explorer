//! Drift between this shell's copies of WebView settings data and the
//! WebView's TypeScript sources in this repository: `DEFAULT_SETTINGS`
//! (`src/lib/state/settings.svelte.ts`), the highest migration in
//! `src/lib/domain/settings-migration.ts` and the Settings rows' search
//! terms (`src/lib/domain/settings-rows.ts`), and the palette registry's
//! order around the generated setting toggles (`view-commands.ts`,
//! `settings-toggles.ts`). A change on the WebView side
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
    let keys =
        |m: &Map<String, Value>| m.keys().cloned().collect::<std::collections::BTreeSet<_>>();
    assert_eq!(keys(&ours), keys(&expected), "the same keys");
    for (key, value) in &expected {
        // This shell moves files to the trash without asking (#2497).
        if key == "confirmDelete" {
            assert_eq!((value, &ours[key]), (&true.into(), &false.into()));
            continue;
        }
        // Numbers compare by value (`100` and `100.0` are one JS number).
        let same = match (value.as_f64(), ours[key].as_f64()) {
            (Some(a), Some(b)) => a == b,
            _ => *value == ours[key],
        };
        assert!(same, "{key}: WebView {value}, shell {}", ours[key]);
    }
}

/// Every `SETTINGS_ROWS` entry with a row here searches by the same terms:
/// its label, description and extra keywords. The Keyboard Shortcuts terms
/// find a section, not a row.
#[test]
fn settings_rows_search_by_the_webviews_terms() {
    let source = webview_source("src/lib/domain/settings-rows.ts");
    let body = object_body(&source, "export const SETTINGS_ROWS = {");
    let mut seen = 0;
    for line in body {
        let Some((id, rest)) = line.trim().split_once(": [") else {
            continue;
        };
        if id == "keyboardShortcuts" {
            continue;
        }
        let terms: Vec<String> = serde_json::from_str(&format!("[{}", rest.trim_end_matches(',')))
            .unwrap_or_else(|e| panic!("{id}: {e}"));
        let row = ROWS
            .iter()
            .find(|r| r.label == terms[0])
            .unwrap_or_else(|| panic!("{id}: no row labelled {:?}", terms[0]));
        // Only this shell blurs behind its windows on Linux, and says so.
        let search = match id {
            "translucency" => row
                .search
                .replace(", or the compositor's blur on Linux", ""),
            _ => row.search.to_string(),
        };
        assert_eq!(search, terms[1], "{id}: search description");
        // Terminal replaced Hairline Ledger in this shell only (#2362).
        let keywords: Vec<_> = terms[2..]
            .iter()
            .map(|t| t.replace("hairline ledger", "terminal"))
            .collect();
        assert_eq!(row.keywords.to_vec(), keywords, "{id}: keywords");
        seen += 1;
    }
    assert!(seen > 40, "parsed {seen} rows");
}

/// The ids `generateToggleCommands` registers, in `TOGGLE_SETTINGS` order:
/// each entry's `id`, or `setting.toggle.<key>`.
fn generated_toggle_ids() -> Vec<String> {
    let source = webview_source("src/lib/state/settings-toggles.ts");
    let start = source
        .find("export const TOGGLE_SETTINGS")
        .expect("TOGGLE_SETTINGS");
    let end = start
        + source[start..]
            .find("\n];")
            .expect("end of TOGGLE_SETTINGS");
    let body = &source[start..end];
    // Entries span one line or several; each opens with its `key`.
    body.split("key: \"")
        .skip(1)
        .map(|entry| {
            let key = entry.split('"').next().expect("key");
            entry
                .find("id: \"")
                .and_then(|at| entry[at..].split('"').nth(1))
                .map_or_else(|| format!("setting.toggle.{key}"), str::to_string)
        })
        .collect()
}

/// The ids `viewCommands` writes out by hand, before it spreads
/// `generateToggleCommands()`.
fn hand_written_view_ids() -> Vec<String> {
    let source = webview_source("src/lib/state/commands/view-commands.ts");
    let start = source
        .find("export const viewCommands")
        .expect("viewCommands");
    let end = start
        + source[start..]
            .find("...generateToggleCommands()")
            .expect("generateToggleCommands");
    source[start..end]
        .lines()
        .filter_map(|l| l.trim().strip_prefix("id: \""))
        .filter_map(|rest| rest.split('"').next())
        .map(str::to_string)
        .collect()
}

/// Palette ties keep registry order (`commands::search_all`, the WebView's
/// stable sort over `getAllCommands()`). The WebView registers its
/// hand-written view commands, then the generated setting toggles, so a
/// query that ties "Toggle Terminal" with "Toggle Terminal Follows
/// Explorer" runs the panel toggle, not the setting. The registry here must
/// keep that order, and the generated toggles in `TOGGLE_SETTINGS` order
/// (docs/lessons/2022-gpui-palette-tie-registry-order.md).
#[test]
fn the_registry_lists_hand_written_view_commands_before_generated_toggles() {
    use explorer_gpui::domain::commands::COMMANDS;
    let position = |key: &str| COMMANDS.iter().position(|c| c.key == key);
    let generated: Vec<(usize, String)> = generated_toggle_ids()
        .into_iter()
        .filter_map(|id| position(&id).map(|at| (at, id)))
        .collect();
    let hand: Vec<(usize, String)> = hand_written_view_ids()
        .into_iter()
        .filter_map(|id| position(&id).map(|at| (at, id)))
        .collect();
    assert!(
        generated.len() > 25,
        "found {} generated toggles",
        generated.len()
    );
    assert!(
        hand.len() > 20,
        "found {} hand-written view commands",
        hand.len()
    );
    let first_generated = generated.iter().map(|(at, _)| *at).min().unwrap();
    let late: Vec<&str> = hand
        .iter()
        .filter(|(at, _)| *at > first_generated)
        .map(|(_, id)| id.as_str())
        .collect();
    assert!(
        late.is_empty(),
        "hand-written view commands after the first generated toggle ({}): {late:?}",
        COMMANDS[first_generated].key
    );
    let order: Vec<&str> = generated.iter().map(|(_, id)| id.as_str()).collect();
    let mut sorted = generated.clone();
    sorted.sort();
    let sorted: Vec<&str> = sorted.iter().map(|(_, id)| id.as_str()).collect();
    assert_eq!(sorted, order, "generated toggles in TOGGLE_SETTINGS order");
}

/// Every command id the WebView registers, in its registry order:
/// `registerAllCommands` (`command-definitions.ts`) spreads each module's
/// array in turn, and `viewCommands` ends with `generateToggleCommands()`.
/// An id is a line opening `id: "..."` or `id: '...'` at an entry's top
/// level (nested option objects open with `{`).
fn webview_registry_ids() -> Vec<String> {
    let defs = webview_source("src/lib/state/command-definitions.ts");
    let start = defs.find("const allCommands = [").expect("allCommands");
    let end = start + defs[start..].find("];").expect("end of allCommands");
    let arrays: Vec<&str> = defs[start..end]
        .lines()
        .filter_map(|l| l.trim().strip_prefix("..."))
        .map(|n| n.trim_end_matches(','))
        .collect();
    assert!(arrays.len() > 10, "{arrays:?}");
    let modules: Vec<String> = [
        "navigation-commands",
        "file-commands",
        "view-commands",
        "pane-commands",
        "general-commands",
    ]
    .iter()
    .map(|m| webview_source(&format!("src/lib/state/commands/{m}.ts")))
    .collect();
    let mut ids = Vec::new();
    for name in arrays {
        let opening = format!("export const {name}: Command[] = [");
        let source = modules
            .iter()
            .find(|m| m.contains(&opening))
            .unwrap_or_else(|| panic!("no module exports {name}"));
        let at = source.find(&opening).unwrap();
        let body = &source[at..at + source[at..].find("\n];").expect("end of array")];
        for line in body.lines().map(str::trim) {
            if line.starts_with("...generateToggleCommands()") {
                ids.extend(generated_toggle_ids());
            } else if let Some(rest) = line
                .strip_prefix("id: \"")
                .or_else(|| line.strip_prefix("id: '"))
            {
                ids.push(rest.split(['"', '\'']).next().unwrap().to_string());
            }
        }
    }
    ids
}

/// PX6-N2: palette ties keep registry order, so every command both apps
/// have sits in the WebView's registry order. Before, the "toggle" query
/// listed Toggle Floating Islands Layout before Toggle Dark/Light Theme
/// and the generated toggles' neighbours apart from the WebView's.
#[test]
fn the_registry_keeps_the_webviews_command_order() {
    use explorer_gpui::domain::commands::COMMANDS;
    let web = webview_registry_ids();
    assert!(web.len() > 120, "parsed {} ids", web.len());
    for id in [
        "navigation.openRecycleBin",
        "view.focusFilesSidebar",
        "general.filterCurrentDir",
    ] {
        assert!(web.iter().any(|w| w == id), "{id} not parsed");
    }
    let ours: Vec<&str> = COMMANDS
        .iter()
        .map(|c| c.key)
        .filter(|k| web.iter().any(|w| w == k))
        .collect();
    let theirs: Vec<&str> = web
        .iter()
        .map(String::as_str)
        .filter(|w| COMMANDS.iter().any(|c| c.key == *w))
        .collect();
    assert_eq!(ours, theirs);
}

/// `KEYBINDING_DEFAULT_CHANGES` in `src/lib/domain/keybinding-migration.ts`
/// as `(version, commandId, previous)`.
fn webview_keybinding_ledger() -> Vec<(u64, String, Option<String>)> {
    let source = webview_source("src/lib/domain/keybinding-migration.ts");
    let start = source
        .find("export const KEYBINDING_DEFAULT_CHANGES")
        .expect("KEYBINDING_DEFAULT_CHANGES");
    let end = start + source[start..].find("\n];").expect("end of the ledger");
    source[start..end]
        .lines()
        .filter_map(|l| l.trim().strip_prefix("{ version: "))
        .map(|entry| {
            let (version, rest) = entry.split_once(',').expect("version");
            let command = rest.split('"').nth(1).expect("commandId").to_string();
            let previous = rest
                .split_once("previous: ")
                .map(|(_, p)| p.trim_end_matches(" },").trim())
                .expect("previous");
            let previous = (previous != "null").then(|| previous.trim_matches('"').to_string());
            (version.trim().parse().expect("a number"), command, previous)
        })
        .collect()
}

/// The keybinding ledger (#2104, #2105) is the WebView's, entry for entry,
/// so both shells pin the same previous defaults on the same profile.
#[test]
fn the_keybinding_ledger_is_the_webviews() {
    use explorer_gpui::domain::keybinding_migration::{CURRENT_VERSION, DEFAULT_CHANGES};
    let ours: Vec<(u64, String, Option<String>)> = DEFAULT_CHANGES
        .iter()
        .map(|c| {
            (
                c.version,
                c.command.to_string(),
                c.previous.map(str::to_string),
            )
        })
        .collect();
    let theirs = webview_keybinding_ledger();
    assert!(theirs.len() >= 7, "parsed {theirs:?}");
    assert_eq!(ours, theirs);
    assert_eq!(
        CURRENT_VERSION,
        theirs.iter().map(|(v, _, _)| *v).max().unwrap()
    );
}

/// Every command the ledger names has the WebView's current default
/// (`shortcut:` in `commands/*.ts` or `TOGGLE_SETTINGS`), so a fresh
/// profile shows the same keys in both shells.
#[test]
fn ledger_commands_default_to_the_webviews_shortcuts() {
    use explorer_gpui::domain::commands::{display_shortcut, COMMANDS};
    let sources: String = [
        "src/lib/state/commands/general-commands.ts",
        "src/lib/state/commands/view-commands.ts",
        "src/lib/state/settings-toggles.ts",
    ]
    .iter()
    .map(|f| webview_source(f))
    .collect::<Vec<_>>()
    .join("\n");
    // Each `id: "…"` up to the next one; its `shortcut: "…"`, if any.
    let defaults: Vec<(&str, Option<&str>)> = sources
        .split("id: \"")
        .skip(1)
        .map(|chunk| {
            let id = chunk.split('"').next().unwrap();
            let shortcut = chunk
                .split_once("shortcut: \"")
                .and_then(|(_, rest)| rest.split('"').next());
            (id, shortcut)
        })
        .collect();
    for (_, command, _) in webview_keybinding_ledger() {
        let theirs: Vec<&str> = defaults
            .iter()
            .filter(|(id, _)| *id == command)
            .filter_map(|(_, s)| *s)
            .collect();
        assert_eq!(theirs.len(), 1, "{command}: {theirs:?}");
        let ours = COMMANDS
            .iter()
            .find(|c| c.key == command)
            .unwrap_or_else(|| panic!("no command {command}"))
            .shortcut
            .map(display_shortcut);
        assert_eq!(ours.as_deref(), Some(theirs[0]), "{command}");
    }
}
