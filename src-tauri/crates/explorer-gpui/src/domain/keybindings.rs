//! User keybindings: overrides over the registry defaults, the bindings they
//! produce, conflict detection, recording, and the shortcut cheatsheet
//! (`state/keybindings.svelte.ts`, `domain/keybinding-parser.ts`,
//! `domain/shortcut-conflicts.ts`, `components/KeybindingsSettings.svelte`,
//! `components/ShortcutCheatsheet.svelte`).
//!
//! Overrides use the WebView's persisted shape: command id → shortcut in its
//! spelling (`"Ctrl+Shift+C"`, chords `"Alt+M B"`), or `null` for a command
//! the user unbound. Bindings and the registry use GPUI's spelling
//! (`"ctrl-shift-c"`, `"alt-m b"`).

use std::collections::{BTreeMap, HashSet};

use crate::domain::commands::{
    is_git_graph_scoped, spec, Category, CommandId, CommandSpec, ALT_SHORTCUTS, COMMANDS,
};

/// Command id → override (`None` = explicitly unbound).
pub type Overrides = BTreeMap<String, Option<String>>;

/// Fixed secondary chords the cheatsheet lists beside the registry's
/// (`BUILTIN_ENTRIES` in `ShortcutCheatsheet.svelte`).
pub const CHEATSHEET_ALTS: &[CommandId] = &[
    CommandId::OpenSettings,
    CommandId::OpenJobsPanel,
    CommandId::ToggleDualPane,
];

/// One key press of a binding, compared by meaning rather than spelling.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Stroke {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub cmd: bool,
    pub key: String,
}

/// Named keys a binding may use besides single characters and F1–F24
/// (the names GPUI reports in `Keystroke::key`).
const NAMED_KEYS: &[&str] = &[
    "left",
    "right",
    "up",
    "down",
    "enter",
    "escape",
    "delete",
    "tab",
    "space",
    "pageup",
    "pagedown",
    "backspace",
    "home",
    "end",
    "insert",
    "menu",
    "add",
    "subtract",
    "multiply",
    "divide",
    "decimal",
];

/// The numeric keypad's operator keys: GPUI's name for each on Linux (a
/// keypad keysym, `kp_add` → "add"; Windows and macOS report the
/// character) and the character, its `event.key` in the WebView. A binding
/// on the character also fires on the keypad key ([`variants`]). Its digits
/// are plain digits everywhere.
pub const KEYPAD: &[(&str, char)] = &[
    ("add", '+'),
    ("subtract", '-'),
    ("multiply", '*'),
    ("divide", '/'),
    ("decimal", '.'),
];

/// Whether a key can come from a key press, so a binding on it is
/// reachable (`"Ctrl+Foo"` is not).
fn known_key(key: &str) -> bool {
    let function = key
        .strip_prefix('f')
        .and_then(|n| n.parse::<u8>().ok())
        .is_some_and(|n| (1..=24).contains(&n));
    key.chars().count() == 1 || function || NAMED_KEYS.contains(&key)
}

/// The symbols Shift types on a US layout (`US_KEY_BY_CODE`). GPUI
/// reports such a press as the symbol without Shift (Shift+/ is `?`:
/// Linux `keystroke_from_xkb`, macOS `events.rs`); the WebView records
/// `event.key` with Shift ("Shift+?"), but a shifted digit as its digit
/// ("Shift+1", `shortcutKeyIdentity`).
const SHIFTED_PUNCTUATION: &[char] = &['~', '_', '+', '{', '}', '|', ':', '"', '<', '>', '?'];
const SHIFTED_DIGITS: &[(char, char)] = &[
    ('1', '!'),
    ('2', '@'),
    ('3', '#'),
    ('4', '$'),
    ('5', '%'),
    ('6', '^'),
    ('7', '&'),
    ('8', '*'),
    ('9', '('),
    ('0', ')'),
];

fn single(key: &str) -> Option<char> {
    let mut chars = key.chars();
    chars.next().filter(|_| chars.next().is_none())
}

/// The key the WebView writes after "Shift+" for a GPUI key that is a
/// shifted symbol ("?" → "?", "!" → "1"); `None` for any other key.
pub fn webview_shifted_key(key: &str) -> Option<char> {
    let c = single(key)?;
    if SHIFTED_PUNCTUATION.contains(&c) {
        return Some(c);
    }
    SHIFTED_DIGITS
        .iter()
        .find(|(_, s)| *s == c)
        .map(|(d, _)| *d)
}

/// GPUI's key for the WebView's Shift + `key`, when Shift turns that key
/// into a symbol ("?" → "?", "1" → "!", and a digit's own symbol, "!" →
/// "!", which `shortcutKeyIdentity` reads as its digit).
fn gpui_shifted_key(key: &str) -> Option<char> {
    let c = single(key)?;
    if SHIFTED_PUNCTUATION.contains(&c) || SHIFTED_DIGITS.iter().any(|(_, s)| *s == c) {
        return Some(c);
    }
    SHIFTED_DIGITS
        .iter()
        .find(|(d, _)| *d == c)
        .map(|(_, s)| *s)
}

const MODIFIER_KEYS: &[&str] = &[
    "shift", "control", "ctrl", "alt", "platform", "cmd", "super", "function", "fn",
];

/// Splits `step` into modifier tokens and the key, where `sep` joins them
/// and a trailing doubled separator is the separator key itself
/// (`"ctrl--"`, `"Ctrl++"`).
fn split_step(step: &str, sep: char) -> Option<(Vec<&str>, &str)> {
    let (mods, key) = if let Some(rest) = step.strip_suffix(sep) {
        if rest.is_empty() {
            ("", step)
        } else {
            (rest.strip_suffix(sep)?, &step[rest.len()..])
        }
    } else {
        step.rsplit_once(sep).unwrap_or(("", step))
    };
    let mods = if mods.is_empty() {
        Vec::new()
    } else {
        mods.split(sep).collect()
    };
    (!key.is_empty()).then_some((mods, key))
}

fn stroke_from(mods: &[&str], key: &str, webview: bool) -> Option<Stroke> {
    let mut s = Stroke {
        ctrl: false,
        alt: false,
        shift: false,
        cmd: false,
        key: String::new(),
    };
    for m in mods {
        match m.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => s.ctrl = true,
            "alt" | "option" | "opt" => s.alt = true,
            "shift" => s.shift = true,
            "cmd" | "command" | "meta" | "super" | "win" | "windows" => s.cmd = true,
            _ => return None,
        }
    }
    let lower = key.to_lowercase();
    let key = if webview {
        match lower.as_str() {
            "arrowleft" => "left",
            "arrowright" => "right",
            "arrowup" => "up",
            "arrowdown" => "down",
            " " | "spacebar" => "space",
            "esc" => "escape",
            "del" => "delete",
            "return" => "enter",
            _ => lower.as_str(),
        }
        .to_string()
    } else {
        // GPUI reads an upper-case letter as Shift + that letter.
        if key.len() == 1 && key.as_bytes()[0].is_ascii_uppercase() {
            s.shift = true;
        }
        lower
    };
    // "Shift+?" and "Shift+1" are GPUI's "?" and "!", which carry no Shift.
    let key = match gpui_shifted_key(&key).filter(|_| webview && s.shift) {
        Some(symbol) => {
            s.shift = false;
            symbol.to_string()
        }
        None => key,
    };
    if key.trim().is_empty() || MODIFIER_KEYS.contains(&key.as_str()) || !known_key(&key) {
        return None;
    }
    s.key = key;
    Some(s)
}

fn parse_step(step: &str, sep: char, webview: bool) -> Option<Stroke> {
    split_step(step, sep).and_then(|(m, k)| stroke_from(&m, k, webview))
}

fn parse_steps(keys: &str, sep: char, webview: bool) -> Option<Vec<Stroke>> {
    let steps: Vec<&str> = keys.split_whitespace().collect();
    if steps.is_empty() || steps.len() > 2 {
        return None;
    }
    steps
        .into_iter()
        .map(|step| parse_step(step, sep, webview))
        .collect()
}

/// Parses GPUI spelling: one or two space-separated steps.
pub fn parse(keys: &str) -> Option<Vec<Stroke>> {
    parse_steps(keys, '-', false)
}

fn gpui_step(s: &Stroke) -> String {
    let mut out = String::new();
    for (on, name) in [
        (s.ctrl, "ctrl-"),
        (s.alt, "alt-"),
        (s.shift, "shift-"),
        (s.cmd, "cmd-"),
    ] {
        if on {
            out.push_str(name);
        }
    }
    out.push_str(&s.key);
    out
}

/// A WebView-spelled shortcut in GPUI spelling, keeping its modifier order
/// where it is one GPUI accepts; `None` when it does not parse.
pub fn from_webview(shortcut: &str) -> Option<String> {
    let strokes = parse_steps(shortcut, '+', true)?;
    Some(strokes.iter().map(gpui_step).collect::<Vec<_>>().join(" "))
}

#[derive(Clone, Copy)]
pub(crate) enum FormatStyle {
    /// Persisted WebView spelling (`eventToShortcutString`): Ctrl, Meta, Shift, Alt.
    Webview,
    /// Display spelling (`Ctrl`, `Cmd`/`Super`, `Alt`, `Shift`), full key names.
    Display,
    /// Short display spelling (`formatShortcut` `DISPLAY_NAMES`): arrow glyphs, `Esc`, `Del`.
    Label,
}

fn format_key(key: &str, short: bool) -> String {
    let named = match (key, short) {
        ("left", true) => "\u{2190}",
        ("left", false) => "Left",
        ("right", true) => "\u{2192}",
        ("right", false) => "Right",
        ("up", true) => "\u{2191}",
        ("up", false) => "Up",
        ("down", true) => "\u{2193}",
        ("down", false) => "Down",
        ("escape", true) => "Esc",
        ("escape", false) => "Escape",
        ("delete", true) => "Del",
        ("delete", false) => "Delete",
        ("enter", _) => "Enter",
        ("tab", _) => "Tab",
        ("space", _) => "Space",
        ("pageup", _) => "PageUp",
        ("pagedown", _) => "PageDown",
        ("backspace", _) => "Backspace",
        ("home", _) => "Home",
        ("end", _) => "End",
        ("insert", _) => "Insert",
        _ => {
            return KEYPAD
                .iter()
                .find(|(n, _)| *n == key)
                .map_or_else(|| key.to_uppercase(), |(_, c)| c.to_string());
        }
    };
    named.to_string()
}

pub(crate) fn format_shortcut(keys: &str, style: FormatStyle) -> String {
    let platform = if cfg!(target_os = "macos") {
        "Cmd"
    } else {
        "Super"
    };
    keys.split(' ')
        .map(|step| {
            let Some(s) = parse_step(step, '-', false) else {
                return step.to_string();
            };
            let shifted = webview_shifted_key(&s.key);
            let shift = s.shift || shifted.is_some();
            let key = shifted.map_or_else(
                || format_key(&s.key, matches!(style, FormatStyle::Label)),
                |c| c.to_string(),
            );
            let mods = match style {
                FormatStyle::Webview => [
                    (s.cmd && !s.ctrl, platform),
                    (s.ctrl, "Ctrl"),
                    (s.ctrl && s.cmd, "Meta"),
                    (shift, "Shift"),
                    (s.alt, "Alt"),
                ],
                FormatStyle::Display | FormatStyle::Label => [
                    (s.ctrl, "Ctrl"),
                    (s.cmd, platform),
                    (s.alt, "Alt"),
                    (shift, "Shift"),
                    (false, ""),
                ],
            };
            let mut out: Vec<&str> = mods
                .into_iter()
                .filter_map(|(on, m)| on.then_some(m))
                .collect();
            out.push(&key);
            out.join("+")
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// GPUI spelling → the WebView's persisted spelling, as
/// `eventToShortcutString` writes it: Ctrl, Meta (Ctrl and Cmd both held),
/// Shift, Alt, then the key ("Ctrl+Shift+Alt+C", "Shift+?", "Ctrl++" for
/// the keypad plus). A Cmd step without Ctrl, which the recorder never
/// makes (only a default can hold one), keeps `formatShortcut`'s name.
pub fn to_webview(keys: &str) -> String {
    format_shortcut(keys, FormatStyle::Webview)
}

/// A recorded key press in GPUI spelling; `None` for a bare modifier.
pub fn stroke_string(ctrl: bool, alt: bool, shift: bool, cmd: bool, key: &str) -> Option<String> {
    let stroke = stroke_from(&[], key, false)?;
    Some(gpui_step(&Stroke {
        ctrl,
        alt,
        shift: shift || stroke.shift,
        cmd,
        key: stroke.key,
    }))
}

/// A press as the WebView's recorders store it (`eventToShortcutString`),
/// in GPUI spelling: Cmd (or the Windows key, or Super with the WebView's
/// tracked meta) records as Ctrl, and Ctrl with it as Ctrl+Meta (`ctrl-cmd`).
/// `None` for a bare modifier.
pub fn recorded(ctrl: bool, alt: bool, shift: bool, cmd: bool, key: &str) -> Option<String> {
    stroke_string(ctrl || cmd, alt, shift, ctrl && cmd, key)
}

/// Every key spelling a binding on `keys` fires on, `keys` last: the
/// WebView matches a "Ctrl" step on exactly one of Ctrl or Cmd (Super on
/// Linux, through its tracked meta; `matchesShortcut`), and a keypad
/// character's step ("+", "-", "*", "/", ".") on GPUI's Linux keypad key
/// too (`event.key` is the character either way).
/// Register the twins first, so an explicit binding on a twin's keys wins.
pub fn variants(keys: &str) -> Vec<String> {
    let Some(steps) = parse(keys) else {
        return vec![keys.to_string()];
    };
    let per_step: Vec<Vec<Stroke>> = steps
        .iter()
        .map(|s| {
            let mut out = vec![s.clone()];
            if s.ctrl && !s.cmd {
                out.push(Stroke {
                    ctrl: false,
                    cmd: true,
                    ..s.clone()
                });
            }
            let keypad = KEYPAD.iter().find(|(_, c)| single(&s.key) == Some(*c));
            if let Some((name, _)) = keypad {
                let more: Vec<Stroke> = out
                    .iter()
                    .map(|v| Stroke {
                        key: name.to_string(),
                        ..v.clone()
                    })
                    .collect();
                out.extend(more);
            }
            out
        })
        .collect();
    let mut all: Vec<String> = vec![String::new()];
    for options in &per_step {
        all = all
            .iter()
            .flat_map(|head| {
                options.iter().map(move |s| {
                    let step = gpui_step(s);
                    if head.is_empty() {
                        step
                    } else {
                        format!("{head} {step}")
                    }
                })
            })
            .collect();
    }
    // The spelling as given goes last (the first combination is it).
    all.rotate_left(1);
    all
}

/// Whether `keys` (GPUI spelling) starts with a press a text field keeps
/// for typing (`isWindowShortcutInField` in `domain/window-keys.ts`): no
/// Ctrl or Cmd, or Ctrl+Alt without Cmd (AltGr on Windows). Such bindings
/// must not fire while a text field has focus. Alt alone types nothing
/// outside macOS, where Option does (#2525, #2527).
pub fn types_in_fields(keys: &str, macos: bool) -> bool {
    parse(keys).is_some_and(|steps| {
        let s = &steps[0];
        match (s.ctrl || s.cmd, s.alt) {
            (false, alt) => macos || !alt,
            (true, alt) => s.ctrl && alt && !s.cmd,
        }
    })
}

/// Whether `keys` starts with Alt and neither Ctrl nor Cmd: a press that a
/// dialog's field may have a use for.
pub fn starts_with_alt(keys: &str) -> bool {
    parse(keys).is_some_and(|steps| steps[0].alt && !(steps[0].ctrl || steps[0].cmd))
}

fn same_class(a: CommandId, b: CommandId) -> bool {
    is_git_graph_scoped(a) == is_git_graph_scoped(b)
}

/// `shortcutsConflict`: equal first steps, and equal second steps unless
/// either is a single step (which shadows the other's chord prefix).
pub fn overlaps(a: &str, b: &str) -> bool {
    match (parse(a), parse(b)) {
        (Some(a), Some(b)) => a[0] == b[0] && (a.len() == 1 || b.len() == 1 || a[1] == b[1]),
        _ => false,
    }
}

/// The binding `id` runs on, in GPUI spelling: the user's override, `None`
/// when unbound, else the registry default. An override that does not parse
/// is ignored (the default applies), so a hand-edited typo cannot leave a
/// command unreachable.
pub fn effective(overrides: &Overrides, id: CommandId) -> Option<String> {
    let default = spec(id).shortcut.map(str::to_string);
    match overrides.get(spec(id).key) {
        Some(None) => None,
        Some(Some(s)) => from_webview(s).or(default),
        None => default,
    }
}

pub fn is_custom(overrides: &Overrides, id: CommandId) -> bool {
    overrides.contains_key(spec(id).key)
}

/// Each command's effective chord.
fn effective_chords(overrides: &Overrides) -> Vec<(CommandId, String)> {
    let chord = |c: &CommandSpec| effective(overrides, c.id).map(|k| (c.id, k));
    COMMANDS.iter().filter_map(chord).collect()
}

/// Every key binding to register: each command's effective chord, then the
/// fixed secondary chords that no effective chord in their key scope
/// overlaps. A user binding takes its keys over from either: a default may
/// be newer than the binding (#2495).
pub fn bindings(overrides: &Overrides) -> Vec<(CommandId, String)> {
    let all = effective_chords(overrides);
    let custom = |id: CommandId| is_custom(overrides, id);
    let taken = |(id, keys): &(CommandId, String)| {
        (all.iter()).any(|(c, k)| custom(*c) && same_class(*c, *id) && overlaps(k, keys))
    };
    let primary: Vec<(CommandId, String)> = (all.iter())
        .filter(|chord| custom(chord.0) || !taken(chord))
        .cloned()
        .collect();
    let fixed: Vec<(CommandId, String)> = ALT_SHORTCUTS
        .iter()
        .filter(|(id, keys)| {
            !primary
                .iter()
                .any(|(p, pk)| same_class(*p, *id) && overlaps(pk, keys))
        })
        .map(|(id, keys)| (*id, keys.to_string()))
        .collect();
    primary.into_iter().chain(fixed).collect()
}

/// A binding that `keys` would collide with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Conflict {
    pub id: CommandId,
    /// A fixed secondary chord (it yields to the new binding by itself).
    pub fixed: bool,
}

/// Bindings in `target`'s key scope that `keys` overlaps, excluding
/// `target`'s own.
pub fn conflicts(overrides: &Overrides, target: CommandId, keys: &str) -> Vec<Conflict> {
    let mut out: Vec<Conflict> = Vec::new();
    for (id, bound) in bindings(overrides) {
        if id == target || !same_class(id, target) || !overlaps(&bound, keys) {
            continue;
        }
        let fixed = effective(overrides, id).as_deref() != Some(bound.as_str());
        if !out.iter().any(|c| c.id == id && c.fixed == fixed) {
            out.push(Conflict { id, fixed });
        }
    }
    out
}

/// Commands whose effective binding overlaps another command's in the same
/// key scope (possible after resets or hand edits); the editor flags them.
pub fn conflicted(overrides: &Overrides) -> HashSet<CommandId> {
    let all = effective_chords(overrides);
    let mut out = HashSet::new();
    for (i, (a, ka)) in all.iter().enumerate() {
        for (b, kb) in &all[i + 1..] {
            if a != b && same_class(*a, *b) && overlaps(ka, kb) {
                out.insert(*a);
                out.insert(*b);
            }
        }
    }
    out
}

/// Binds `target` to `keys` and unbinds `displace` (an accepted override).
/// Recording a command's own default clears its override instead.
pub fn assign(
    overrides: &Overrides,
    target: CommandId,
    keys: &str,
    displace: &[CommandId],
) -> Overrides {
    let mut next = overrides.clone();
    let parsed = parse(keys);
    let is_default = parsed.is_some() && spec(target).shortcut.is_some_and(|d| parse(d) == parsed);
    if is_default {
        next.remove(spec(target).key);
    } else {
        next.insert(spec(target).key.to_string(), Some(to_webview(keys)));
    }
    for id in displace.iter().filter(|id| **id != target) {
        next.insert(spec(*id).key.to_string(), None);
    }
    next
}

pub fn reset(overrides: &Overrides, id: CommandId) -> Overrides {
    let mut next = overrides.clone();
    next.remove(spec(id).key);
    next
}

/// Editor rows: every command with a default chord, so one the user unbound
/// stays, "Not set", or with one of the user's, grouped by
/// category in registry order, filtered by label, category or effective
/// shortcut as shown (`getDisplayShortcut`: "←", "Esc").
pub fn editor_groups(overrides: &Overrides, query: &str) -> Vec<(Category, Vec<CommandId>)> {
    let q = query.trim().to_lowercase();
    let mut groups: Vec<(Category, Vec<CommandId>)> = Vec::new();
    let listed = |c: &&CommandSpec| c.shortcut.is_some() || is_custom(overrides, c.id);
    for c in COMMANDS.iter().filter(listed) {
        let shortcut = effective(overrides, c.id)
            .map(|k| format_shortcut(&k, FormatStyle::Label).to_lowercase())
            .unwrap_or_default();
        let hit = q.is_empty()
            || c.label.to_lowercase().contains(&q)
            || c.category.label().to_lowercase().contains(&q)
            || shortcut.contains(&q);
        if !hit {
            continue;
        }
        match groups.iter_mut().find(|(cat, _)| *cat == c.category) {
            Some((_, ids)) => ids.push(c.id),
            None => groups.push((c.category, vec![c.id])),
        }
    }
    groups
}

/// One line of the shortcut editor's list (`KeybindingsSettings.svelte:
/// 278-333`): a category's title or a command's row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorLine {
    Title(Category),
    Row(CommandId),
}

/// A `.shortcut-row` at `zoom`, in design px: 6px padding round the Chord
/// `.header-btn`, whose 8+8 padding holds a 12px CSS `normal` line inside
/// 1px edges, whole device pixels each (`domain::dialog`). 45px at 100%,
/// 61.2 device px at 140% (`PX2-N15`).
pub fn editor_row_height(zoom: f32) -> f32 {
    use crate::domain::dialog::{webkit_hairline, webkit_normal_line};
    12. + 16. + webkit_normal_line(12., zoom) + 2. * webkit_hairline(zoom)
}

/// The editor's lines in order, each with its height in design px at
/// `zoom` and the gap after it: `.keybindings-list { gap: 16px }` between
/// groups, `.category-group { gap: 4px }` within one; a title is its 11px
/// text on the page's 1.5 line, 4px padding and a 1px rule, then its 4px
/// margin (`:427-445`). Rows sit at these fractional offsets, as WebKit
/// lays them (`PX2-N15`).
pub fn editor_lines(groups: &[(Category, Vec<CommandId>)], zoom: f32) -> Vec<(EditorLine, f32)> {
    use crate::domain::dialog::webkit_hairline;
    let title = 11. * 1.5 + 4. + webkit_hairline(zoom) + 4.;
    let row = editor_row_height(zoom);
    let mut out = Vec::new();
    for (g, (category, ids)) in groups.iter().enumerate() {
        let after_group = if g + 1 < groups.len() { 16. } else { 0. };
        out.push((
            EditorLine::Title(*category),
            title + if ids.is_empty() { after_group } else { 4. },
        ));
        for (i, id) in ids.iter().enumerate() {
            let gap = if i + 1 < ids.len() { 4. } else { after_group };
            out.push((EditorLine::Row(*id), row + gap));
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheatGroup {
    pub label: &'static str,
    /// `(command label, displayed shortcut)`, sorted by label.
    pub entries: Vec<(String, String)>,
}

/// Quick Open's own keys, which no command has and its list does not show
/// (#2567).
const QUICK_OPEN_KEYS: [(&str, &str); 2] = [
    ("Quick Open: Downvote Result", "ctrl-delete"),
    ("Quick Open: Show Debug Scores", "alt-d"),
];

/// The live cheatsheet: every available bound command plus the listed fixed
/// chords and Quick Open's own keys, grouped by category, groups and entries sorted by label.
pub fn cheatsheet(overrides: &Overrides, available: impl Fn(CommandId) -> bool) -> Vec<CheatGroup> {
    let mut groups: Vec<CheatGroup> = Vec::new();
    for (id, keys) in bindings(overrides) {
        let primary = effective(overrides, id).as_deref() == Some(keys.as_str());
        if !available(id) || !(primary || CHEATSHEET_ALTS.contains(&id)) {
            continue;
        }
        let label = spec(id).category.label();
        let entry = (
            spec(id).label.to_string(),
            format_shortcut(&keys, FormatStyle::Label),
        );
        match groups.iter_mut().find(|g| g.label == label) {
            Some(g) => g.entries.push(entry),
            None => groups.push(CheatGroup {
                label,
                entries: vec![entry],
            }),
        }
    }
    let general = groups
        .iter_mut()
        .find(|g| g.label == Category::General.label());
    if let Some(general) = general {
        general.entries.extend(QUICK_OPEN_KEYS.map(|(label, keys)| {
            let keys = format_shortcut(keys, FormatStyle::Label);
            (label.to_string(), keys)
        }));
    }
    for g in &mut groups {
        g.entries.sort();
    }
    groups.sort_by_key(|g| g.label);
    groups
}

/// `keybindings.json`'s document (`keybindingsDocument`, #2176): the ledger
/// stamp, then the overrides in the WebView's spelling, `null` for an
/// explicit unbinding. A binding named like the stamp never shadows it.
pub fn document(overrides: &Overrides, version: u64) -> serde_json::Map<String, serde_json::Value> {
    let stamp = crate::domain::keybinding_migration::VERSION_FIELD;
    std::iter::once((stamp.to_string(), version.into()))
        .chain(
            overrides
                .iter()
                .filter(|(id, _)| *id != stamp)
                .map(|(id, keys)| (id.clone(), keys.as_deref().into())),
        )
        .collect()
}

/// The exported file (`exportKeybindings`): the same document as
/// `keybindings.json`, so either imports.
pub fn export(overrides: &Overrides, version: u64) -> String {
    serde_json::to_string_pretty(&document(overrides, version)).unwrap_or_else(|_| "{}".into())
}

/// What an import changed and skipped (`importKeybindings`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Imported {
    /// The overrides after the import.
    pub next: Overrides,
    pub applied: usize,
    /// Unknown command ids and shortcuts that do not parse.
    pub invalid: Vec<String>,
    /// Entries that would collide with a binding the import keeps.
    pub conflicting: Vec<String>,
    /// Fixed window chords an accepted binding takes over.
    pub window_overrides: Vec<String>,
}

impl Imported {
    /// The editor's `.import-status` line.
    pub fn status(&self) -> String {
        let mut parts = vec![format!("Imported {} shortcuts", self.applied)];
        for (label, list) in [
            ("skipped invalid entries", &self.invalid),
            ("skipped conflicting entries", &self.conflicting),
            ("overrides window shortcuts", &self.window_overrides),
        ] {
            if !list.is_empty() {
                parts.push(format!("{label}: {}", list.join(", ")));
            }
        }
        parts.join("; ")
    }
}

pub const IMPORT_NOT_JSON: &str = "Import failed: file is not valid JSON";
pub const IMPORT_NOT_OBJECT: &str =
    "Import failed: expected an object mapping command ids to shortcuts";

/// Validates and plans an imported keybindings file over `current`
/// (`importKeybindings` + `planShortcutImport`). Entries for unknown
/// commands or with unparseable shortcuts are skipped as invalid. The
/// rest are checked against the final map they would produce, so swaps
/// and cycles import cleanly; an entry that would still collide with
/// another command's binding is skipped as conflicting, and the check
/// repeats, since keeping a skipped entry's old binding can collide with
/// another accepted one. `Err` carries the failure message.
pub fn import(current: &Overrides, text: &str) -> Result<Imported, &'static str> {
    let parsed: serde_json::Value = serde_json::from_str(text).map_err(|_| IMPORT_NOT_JSON)?;
    let serde_json::Value::Object(entries) = parsed else {
        return Err(IMPORT_NOT_OBJECT);
    };
    let mut invalid = Vec::new();
    // Command, its key, and the imported binding (GPUI spelling).
    let mut candidates: Vec<(CommandId, String, Option<String>)> = Vec::new();
    // This install's defaults, not the exporter's, decide its stamp.
    let stamp = crate::domain::keybinding_migration::VERSION_FIELD;
    for (key, value) in entries.into_iter().filter(|(k, _)| k != stamp) {
        let id = COMMANDS
            .iter()
            .find(|c| c.key == key.as_str())
            .map(|c| c.id);
        let binding = match (id, &value) {
            (Some(id), serde_json::Value::Null) => Some((id, None)),
            (Some(id), serde_json::Value::String(s)) => from_webview(s).map(|k| (id, Some(k))),
            _ => None,
        };
        match binding {
            Some((id, keys)) => candidates.push((id, key, keys)),
            None => invalid.push(key),
        }
    }
    let mut conflicting = Vec::new();
    loop {
        let bound = |id: CommandId| {
            candidates
                .iter()
                .find(|(c, _, _)| *c == id)
                .map_or_else(|| effective(current, id), |(_, _, k)| k.clone())
        };
        let rejected: Vec<CommandId> = candidates
            .iter()
            .filter_map(|(id, _, keys)| {
                let keys = keys.as_deref()?;
                COMMANDS
                    .iter()
                    .any(|other| {
                        other.id != *id
                            && same_class(other.id, *id)
                            && bound(other.id).is_some_and(|k| overlaps(&k, keys))
                    })
                    .then_some(*id)
            })
            .collect();
        if rejected.is_empty() {
            break;
        }
        candidates.retain(|(id, key, _)| {
            let keep = !rejected.contains(id);
            if !keep {
                conflicting.push(key.clone());
            }
            keep
        });
    }
    let mut next = current.clone();
    let mut window_overrides: Vec<String> = Vec::new();
    for (id, key, keys) in &candidates {
        match keys {
            Some(k) => {
                next = assign(&next, *id, k, &[]);
                for (alt, alt_keys) in ALT_SHORTCUTS {
                    let label = spec(*alt).label.to_string();
                    if same_class(*alt, *id)
                        && overlaps(alt_keys, k)
                        && !window_overrides.contains(&label)
                    {
                        window_overrides.push(label);
                    }
                }
            }
            None => {
                next.insert(key.clone(), None);
            }
        }
    }
    Ok(Imported {
        next,
        applied: candidates.len(),
        invalid,
        conflicting,
        window_overrides,
    })
}

/// How long a chord recording waits for its second key
/// (`CHORD_TIMEOUT_MS` in `domain/shortcut-recording.ts`).
pub const CHORD_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(1500);
/// The status shown when it gives up.
pub const CHORD_TIMED_OUT: &str = "Chord recording timed out. Try again.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordMode {
    /// One key press ("Press keys...").
    Single,
    /// Two key presses ("Press first key…", then "… — Press second key…").
    Chord,
}

/// An unfinished recording (`domain/shortcut-recording.ts`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recording {
    pub target: CommandId,
    pub mode: RecordMode,
    /// The chord's first step once pressed.
    pub prefix: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Captured {
    Pending(Recording),
    Complete { target: CommandId, keys: String },
}

impl Recording {
    pub fn new(target: CommandId, mode: RecordMode) -> Self {
        Self {
            target,
            mode,
            prefix: None,
        }
    }

    /// Feeds one key press (GPUI spelling).
    pub fn capture(&self, stroke: String) -> Captured {
        match (self.mode, &self.prefix) {
            (RecordMode::Chord, None) => Captured::Pending(Recording {
                prefix: Some(stroke),
                ..self.clone()
            }),
            (RecordMode::Chord, Some(prefix)) => Captured::Complete {
                target: self.target,
                keys: format!("{prefix} {stroke}"),
            },
            (RecordMode::Single, _) => Captured::Complete {
                target: self.target,
                keys: stroke,
            },
        }
    }

    pub fn status(&self) -> String {
        match (self.mode, &self.prefix) {
            (RecordMode::Single, _) => "Press keys...".into(),
            (RecordMode::Chord, None) => "Press first key\u{2026}".into(),
            (RecordMode::Chord, Some(p)) => {
                format!(
                    "{} \u{2014} Press second key\u{2026}",
                    format_shortcut(p, FormatStyle::Display)
                )
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::commands::shortcut_label;
    use CommandId::*;

    fn ov(pairs: &[(&str, Option<&str>)]) -> Overrides {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.map(str::to_string)))
            .collect()
    }

    /// Scar `L:1309-legacy-sidebar-binding` (#1309, #1313): an obsolete
    /// `view.focusFilesSidebar` override on Alt+M T must not take Open
    /// Terminal's chord. The WebView strips that one value once on load
    /// (`migrateLegacySidebarBinding`); the shell, which now has the Files
    /// Sidebar command (PX6-N2), never stored it (its import refused the
    /// unknown id before), and an import of it against a profile that keeps
    /// Alt+M T for the terminal is refused as a conflict.
    #[test]
    fn a_stale_files_sidebar_chord_cannot_take_the_terminals() {
        let pinned =
            crate::domain::keybinding_migration::migrate(&Overrides::new(), 0, true).bindings;
        assert_eq!(effective(&pinned, OpenTerminal).as_deref(), Some("alt-m t"));
        let done = import(&pinned, r#"{"view.focusFilesSidebar": "Alt+M T"}"#).unwrap();
        assert_eq!(done.conflicting, ["view.focusFilesSidebar"]);
        assert_eq!(effective(&done.next, FocusFilesSidebar), None);
        let on_chord: Vec<CommandId> = bindings(&done.next)
            .into_iter()
            .filter(|(_, k)| k == "alt-m t")
            .map(|(id, _)| id)
            .collect();
        assert_eq!(on_chord, [OpenTerminal]);
        // A hand-edited profile holding both: GPUI's keymap lets the later
        // binding win, and Open Terminal registers after the Files Sidebar
        // (the WebView's registry order), so the chord stays the terminal's.
        let mut both = pinned.clone();
        both.insert("view.focusFilesSidebar".into(), Some("Alt+M T".into()));
        let last = bindings(&both)
            .into_iter()
            .filter(|(_, k)| k == "alt-m t")
            .map(|(id, _)| id)
            .next_back();
        assert_eq!(last, Some(OpenTerminal));
    }

    /// `PX2-N15`: a row is 45px at 100% and 61.2 device px at 140%, 4px
    /// apart in a group (49 and 66.8 device px a row: the parity run's 66.7)
    /// and 16 between groups; a title is 16.5 + 4 + a device-pixel rule +
    /// 4 margin, 4 above its first row.
    #[test]
    fn editor_lines_step_webkits_pitch() {
        let groups = [
            (
                Category::Navigation,
                vec![CommandId::GoBack, CommandId::GoForward],
            ),
            (Category::File, vec![CommandId::NewFolder]),
        ];
        let at100 = editor_lines(&groups, 1.);
        let heights: Vec<f32> = at100.iter().map(|(_, h)| *h).collect();
        assert_eq!(heights, [29.5, 49., 61., 29.5, 45.]);
        assert_eq!(at100[1].0, EditorLine::Row(CommandId::GoBack));
        assert_eq!(at100[3].0, EditorLine::Title(Category::File));
        let at140 = editor_lines(&groups, 1.4);
        let device: Vec<f32> = at140
            .iter()
            .map(|(_, h)| (h * 1.4 * 10.).round() / 10.)
            .collect();
        assert_eq!(device, [40.9, 66.8, 83.6, 40.9, 61.2]);
        assert!(editor_lines(&[], 1.).is_empty());
    }

    #[test]
    fn every_default_round_trips_through_the_webview_spelling() {
        for c in COMMANDS {
            if let Some(keys) = c.shortcut {
                let back = from_webview(&to_webview(keys)).unwrap();
                assert_eq!(parse(&back), parse(keys), "{keys}");
                assert!(parse(keys).is_some(), "{keys}");
            }
        }
        assert_eq!(
            from_webview("Ctrl+Shift+C").as_deref(),
            Some("ctrl-shift-c")
        );
        assert_eq!(from_webview("Alt+M B").as_deref(), Some("alt-m b"));
        assert_eq!(from_webview("Ctrl+-").as_deref(), Some("ctrl--"));
        assert_eq!(from_webview("Ctrl++").as_deref(), Some("ctrl-+"));
        assert_eq!(
            from_webview("Ctrl+Alt+ArrowLeft").as_deref(),
            Some("ctrl-alt-left")
        );
        assert_eq!(from_webview("Meta+Esc").as_deref(), Some("cmd-escape"));
        assert_eq!(from_webview("Cmd+Alt+L").as_deref(), Some("alt-cmd-l"));
    }

    #[test]
    fn malformed_shortcuts_are_rejected() {
        for bad in [
            "",
            "   ",
            "Ctrl+",
            "Hyper+K",
            "Ctrl+Shift",
            "A B C",
            "Shift",
        ] {
            assert_eq!(from_webview(bad), None, "{bad:?}");
        }
        for bad in ["", "ctrl-", "hyper-k", "a b c", "shift"] {
            assert_eq!(parse(bad), None, "{bad:?}");
        }
        let huge = "Ctrl+".repeat(10_000) + "K";
        assert_eq!(from_webview(&huge).as_deref(), Some("ctrl-k"));
    }

    #[test]
    fn effective_prefers_overrides_and_ignores_unparseable_ones() {
        let o = ov(&[
            ("edit.copy", Some("Ctrl+Shift+C")),
            ("edit.paste", None),
            ("edit.cut", Some("Hyper+K")),
        ]);
        assert_eq!(effective(&o, Copy).as_deref(), Some("ctrl-shift-c"));
        assert_eq!(effective(&o, Paste), None);
        assert_eq!(effective(&o, Cut).as_deref(), Some("ctrl-x"));
        assert_eq!(effective(&o, SelectAll).as_deref(), Some("ctrl-a"));
        let b = bindings(&o);
        assert!(b.contains(&(Copy, "ctrl-shift-c".into())));
        assert!(!b.iter().any(|(id, _)| *id == Paste));
        assert!(!b.contains(&(Copy, "ctrl-c".into())), "the old key is gone");
    }

    #[test]
    fn conflicts_cover_duplicates_prefixes_and_respect_scopes() {
        let o = Overrides::new();
        assert_eq!(
            conflicts(&o, Copy, "ctrl-v"),
            [Conflict {
                id: Paste,
                fixed: false
            }]
        );
        assert!(conflicts(&o, Copy, "ctrl-shift-c").is_empty());
        // A single key shadows chords that start with it, and vice versa.
        let prefix: Vec<CommandId> = conflicts(&o, Copy, "alt-m").iter().map(|c| c.id).collect();
        assert!(prefix.contains(&ToggleAddressBar) && prefix.contains(&ToggleStatusBar));
        assert_eq!(conflicts(&o, Copy, "alt-m d")[0].id, ToggleAddressBar);
        assert!(conflicts(&o, Copy, "alt-m z").is_empty());
        // Ctrl+K alone would shadow all of its default chords (#2104).
        let ctrl_k: Vec<CommandId> = conflicts(&o, Copy, "ctrl-k").iter().map(|c| c.id).collect();
        let panes = [FocusPaneLeft, FocusPaneRight, FocusPaneUp, FocusPaneDown];
        assert_eq!(ctrl_k[0], SwitchTheme);
        assert_eq!(ctrl_k[1..5], panes);
        assert_eq!(ctrl_k[5..], [OpenKeybindings]);
        assert!(conflicts(&o, Copy, "ctrl-k ctrl-x").is_empty());
        // F5 belongs to Refresh in the window and to the graph's refresh in
        // its own scope: no conflict across scopes.
        assert!(conflicts(&o, GitGraphRefresh, "f5").is_empty());
        assert_eq!(conflicts(&o, Copy, "f5")[0].id, Refresh);
        // A command never conflicts with itself, and a fixed chord is
        // reported as such.
        assert!(conflicts(&o, Copy, "ctrl-c").is_empty());
        assert_eq!(
            conflicts(&o, Copy, "ctrl-\\"),
            [Conflict {
                id: ToggleDualPane,
                fixed: true
            }]
        );
    }

    #[test]
    fn assign_displaces_and_fixed_chords_yield() {
        let o = assign(&Overrides::new(), Copy, "ctrl-v", &[Paste]);
        assert_eq!(effective(&o, Copy).as_deref(), Some("ctrl-v"));
        assert_eq!(effective(&o, Paste), None);
        assert_eq!(o.get("edit.copy"), Some(&Some("Ctrl+V".into())));
        assert!(conflicted(&o).is_empty());
        // Taking a fixed chord drops it from the bindings.
        let o = assign(&Overrides::new(), Copy, "ctrl-\\", &[]);
        let b = bindings(&o);
        assert!(b.contains(&(Copy, "ctrl-\\".into())));
        assert!(!b.contains(&(ToggleDualPane, "ctrl-\\".into())));
        assert!(b.contains(&(ToggleDualPane, "ctrl-shift-d".into())));
        // Recording the default removes the override; reset restores.
        let o = assign(&ov(&[("edit.copy", Some("Ctrl+K"))]), Copy, "ctrl-c", &[]);
        assert!(!is_custom(&o, Copy));
        let o = reset(&ov(&[("edit.copy", Some("Ctrl+K"))]), Copy);
        assert_eq!(effective(&o, Copy).as_deref(), Some("ctrl-c"));
    }

    /// #2495: Back and Forward took the keys other file managers have for
    /// them. The keys they had still work, and a user who had put something
    /// else on the new ones keeps it.
    #[test]
    fn a_users_key_outlives_a_new_default_on_it() {
        let runs = |o: &Overrides, id: CommandId| -> Vec<String> {
            let mut keys: Vec<String> = bindings(o)
                .into_iter()
                .filter_map(|(bound, k)| (bound == id).then_some(k))
                .collect();
            keys.sort();
            keys
        };
        let new = spec(GoBack).shortcut.unwrap();
        let fresh = Overrides::new();
        let mut both = [new, "ctrl-alt-left"];
        both.sort();
        assert_eq!(runs(&fresh, GoBack), both);

        let own = ov(&[("edit.copy", Some(&to_webview(new)))]);
        assert_eq!(runs(&own, Copy), [new]);
        assert_eq!(runs(&own, GoBack), ["ctrl-alt-left"]);
        assert_eq!(conflicted(&own), HashSet::from([Copy, GoBack]), "flagged");
        // A first step of its own shadows the pane chords.
        let own = ov(&[("edit.copy", Some("Ctrl+K"))]);
        assert_eq!(runs(&own, FocusPaneLeft), ["alt-l"]);
        assert_eq!(runs(&own, Copy), ["ctrl-k"]);
    }

    #[test]
    fn conflicted_flags_both_sides_of_a_hand_edited_duplicate() {
        let o = ov(&[("edit.copy", Some("Ctrl+V"))]);
        let c = conflicted(&o);
        assert!(c.contains(&Copy) && c.contains(&Paste));
        assert!(
            conflicted(&Overrides::new()).is_empty(),
            "defaults are clean"
        );
    }

    #[test]
    fn recording_single_and_chord() {
        let r = Recording::new(Copy, RecordMode::Single);
        assert_eq!(r.status(), "Press keys...");
        assert_eq!(
            r.capture("ctrl-k".into()),
            Captured::Complete {
                target: Copy,
                keys: "ctrl-k".into()
            }
        );
        let r = Recording::new(Copy, RecordMode::Chord);
        let Captured::Pending(r) = r.capture("alt-k".into()) else {
            panic!("chord waits for its second key")
        };
        assert_eq!(r.status(), "Alt+K \u{2014} Press second key\u{2026}");
        assert_eq!(
            r.capture("j".into()),
            Captured::Complete {
                target: Copy,
                keys: "alt-k j".into()
            }
        );
        assert_eq!(
            stroke_string(true, false, true, false, "c").as_deref(),
            Some("ctrl-shift-c")
        );
        assert_eq!(
            stroke_string(false, false, false, false, "C").as_deref(),
            Some("shift-c")
        );
        assert_eq!(stroke_string(true, false, false, false, "control"), None);
        assert_eq!(stroke_string(false, false, true, false, "shift"), None);
    }

    /// TM review L2 (round 2): GPUI reports a shifted symbol as the symbol
    /// without Shift (Shift+/ is `{key: "?", shift: false}`: Linux
    /// `keystroke_from_xkb`, macOS `events.rs`), while the WebView records
    /// `event.key` with Shift ("Shift+?") and a shifted digit as the digit
    /// ("Shift+1"). Both directions map between them, so a binding
    /// recorded in either app fires in both.
    #[test]
    fn shifted_punctuation_persists_as_the_typed_character() {
        // What the recorder builds from GPUI's real Ctrl+Shift+/ press.
        let keys = stroke_string(true, false, false, false, "?").unwrap();
        assert_eq!(keys, "ctrl-?");
        assert_eq!(to_webview(&keys), "Ctrl+Shift+?");
        assert_eq!(from_webview("Ctrl+Shift+?").as_deref(), Some("ctrl-?"));
        for (gpui, webview) in [
            ("?", "Shift+?"),
            ("~", "Shift+~"),
            ("_", "Shift+_"),
            ("+", "Shift++"),
            ("{", "Shift+{"),
            ("}", "Shift+}"),
            ("|", "Shift+|"),
            (":", "Shift+:"),
            ("\"", "Shift+\""),
            ("<", "Shift+<"),
            (">", "Shift+>"),
            ("alt-? ?", "Shift+Alt+? Shift+?"),
            ("!", "Shift+1"),
            ("ctrl-@", "Ctrl+Shift+2"),
            (")", "Shift+0"),
            ("ctrl-/", "Ctrl+/"),
            ("shift-a", "Shift+A"),
        ] {
            assert_eq!(to_webview(gpui), webview, "{gpui}");
            assert_eq!(from_webview(webview).as_deref(), Some(gpui), "{webview}");
        }
        // Overrides recorded in either app land on the same command, and
        // GPUI's keymap matches its own press shape.
        let o = ov(&[("edit.copy", Some("Ctrl+Shift+?"))]);
        assert_eq!(effective(&o, Copy).as_deref(), Some("ctrl-?"));
        assert_eq!(shortcut_label("ctrl-?"), "Ctrl+Shift+?");
    }

    #[test]
    fn cheatsheet_groups_live_bindings_and_listed_fixed_chords() {
        let o = ov(&[("edit.copy", Some("Ctrl+Shift+C"))]);
        let sheet = cheatsheet(&o, |id| !is_git_graph_scoped(id));
        let labels: Vec<&str> = sheet.iter().map(|g| g.label).collect();
        let mut sorted = labels.clone();
        sorted.sort_unstable();
        assert_eq!(labels, sorted, "groups sorted by label");
        let edit = sheet.iter().find(|g| g.label == "Edit").unwrap();
        assert!(edit
            .entries
            .contains(&("Copy".into(), "Ctrl+Shift+C".into())));
        let general = sheet.iter().find(|g| g.label == "General").unwrap();
        assert!(general
            .entries
            .contains(&("Settings".into(), "Ctrl+,".into())));
        // `BUILTIN_ENTRIES`: Jobs Panel Ctrl+J (PIX-2(i)).
        assert!(general
            .entries
            .contains(&("Jobs Panel".into(), "Ctrl+J".into())));
        let view = sheet.iter().find(|g| g.label == "View").unwrap();
        assert!(view
            .entries
            .contains(&("Toggle Dual Pane".into(), "Ctrl+\\".into())));
        assert!(view
            .entries
            .contains(&("Toggle Dual Pane".into(), "Ctrl+Shift+D".into())));
        assert!(
            !sheet
                .iter()
                .flat_map(|g| &g.entries)
                .any(|e| e.1 == "Ctrl+PageDown"),
            "unlisted fixed chords stay out"
        );
        assert!(
            !sheet
                .iter()
                .flat_map(|g| &g.entries)
                .any(|e| e.0.starts_with("Git Graph:")),
            "unavailable commands stay out"
        );
        let mut entries = edit.entries.clone();
        entries.sort();
        assert_eq!(entries, edit.entries, "entries sorted by label");
    }

    #[test]
    fn editor_groups_filter_by_label_category_and_shortcut() {
        let o = Overrides::new();
        let all: usize = editor_groups(&o, "").iter().map(|g| g.1.len()).sum();
        assert_eq!(
            all,
            COMMANDS.iter().filter(|c| c.shortcut.is_some()).count()
        );
        let copy: Vec<CommandId> = editor_groups(&o, "copy")
            .into_iter()
            .flat_map(|g| g.1)
            .collect();
        assert!(copy.contains(&Copy) && copy.contains(&CopyToOtherPane));
        assert!(copy.len() < all);
        let by_key: Vec<CommandId> = editor_groups(&o, "ctrl+shift+p")
            .into_iter()
            .flat_map(|g| g.1)
            .collect();
        assert_eq!(by_key, [CommandPalette]);
        assert!(editor_groups(&o, "xyznonexistent123").is_empty());
    }

    /// `PX2-N15`: `KeybindingsSettings.svelte` lists `getAllCommands()
    /// .filter(cmd => cmd.shortcut)`, the commands with a default chord, so
    /// "Open Recycle Bin" and "Go to Home" (none) are not rows, while a
    /// default the user unbound still is ("Not set"). Search matches the
    /// shortcut as it is shown (`getDisplayShortcut`: "←", not "Left").
    #[test]
    fn the_editor_lists_the_commands_with_a_default_chord() {
        let o = Overrides::new();
        let listed: Vec<CommandId> = editor_groups(&o, "")
            .into_iter()
            .flat_map(|g| g.1)
            .collect();
        let bound = COMMANDS.iter().filter(|c| c.shortcut.is_some()).count();
        assert_eq!(listed.len(), bound);
        assert!(bound < COMMANDS.len(), "some commands have no default");
        assert!(!listed.contains(&OpenRecycleBin) && !listed.contains(&GoHome));
        let mut unbound = Overrides::new();
        unbound.insert(spec(GoBack).key.to_string(), None);
        assert!(editor_groups(&unbound, "go back")
            .into_iter()
            .any(|g| g.1.contains(&GoBack)));
        // One without a default is a row once the user binds it.
        let own = ov(&[("view.switchPane", Some("Alt+W"))]);
        assert!(!listed.contains(&FocusNextPane));
        assert!(editor_groups(&own, "alt+w")[0].1.contains(&FocusNextPane));
        let shown = shortcut_label(spec(GoBack).shortcut.unwrap());
        let arrows: Vec<CommandId> = editor_groups(&o, &shown)
            .into_iter()
            .flat_map(|g| g.1)
            .collect();
        assert_eq!(arrows, [GoBack]);
    }

    /// TM-R3: the app recorder stores what `eventToShortcutString` stores:
    /// Cmd (or the Windows key, or Super, the WebView's tracked meta) as
    /// "Ctrl", Ctrl with it as "Ctrl+Meta", in the order Ctrl, Meta, Shift,
    /// Alt, then the key; every spelling reads back to the same binding.
    #[test]
    fn the_recorder_stores_cmd_as_the_webviews_ctrl_in_its_order() {
        let rec = |ctrl, alt, shift, cmd, key: &str| {
            to_webview(&recorded(ctrl, alt, shift, cmd, key).expect("a key"))
        };
        assert_eq!(rec(false, false, false, true, "k"), "Ctrl+K");
        assert_eq!(rec(true, false, false, false, "k"), "Ctrl+K");
        assert_eq!(rec(true, false, false, true, "k"), "Ctrl+Meta+K");
        assert_eq!(rec(false, true, true, true, "c"), "Ctrl+Shift+Alt+C");
        assert_eq!(
            rec(true, true, true, true, "left"),
            "Ctrl+Meta+Shift+Alt+Left"
        );
        assert_eq!(rec(false, true, false, false, "?"), "Shift+Alt+?");
        assert_eq!(rec(false, false, false, true, "!"), "Ctrl+Shift+1");
        assert_eq!(recorded(false, false, false, true, "shift"), None);
        // A chord is two recorded presses.
        let chord = format!(
            "{} {}",
            recorded(false, false, false, true, "k").unwrap(),
            recorded(false, false, false, false, "c").unwrap()
        );
        assert_eq!(to_webview(&chord), "Ctrl+K C");
        for webview in ["Ctrl+K", "Ctrl+Meta+K", "Ctrl+Shift+Alt+C", "Ctrl+K C"] {
            let keys = from_webview(webview).unwrap();
            assert_eq!(to_webview(&keys), webview, "{keys}");
        }
        // Recording Cmd+K stores the WebView's "Ctrl+K" override.
        let target = CommandId::Copy;
        let keys = recorded(false, false, true, true, "y").unwrap();
        let o = assign(&Overrides::new(), target, &keys, &[]);
        assert_eq!(o.get("edit.copy"), Some(&Some("Ctrl+Shift+Y".to_string())));
    }

    /// TM-R3: a "Ctrl" binding fires on exactly one of Ctrl or Cmd
    /// (`matchesShortcut`), so each registers a Cmd twin, ahead of the
    /// binding itself; "Ctrl+Meta" and a Cmd binding have none.
    #[test]
    fn a_ctrl_binding_also_fires_on_cmd() {
        assert_eq!(variants("ctrl-k"), ["cmd-k", "ctrl-k"]);
        assert_eq!(
            variants("ctrl-shift-alt-c"),
            ["alt-shift-cmd-c", "ctrl-alt-shift-c"]
        );
        assert_eq!(variants("ctrl-cmd-k"), ["ctrl-cmd-k"]);
        assert_eq!(variants("alt-cmd-p"), ["alt-cmd-p"]);
        assert_eq!(variants("f2"), ["f2"]);
        assert_eq!(
            variants("ctrl-k ctrl-c"),
            [
                "ctrl-k cmd-c",
                "cmd-k ctrl-c",
                "cmd-k cmd-c",
                "ctrl-k ctrl-c"
            ]
        );
        assert_eq!(variants("not a key"), ["not a key"]);
    }

    /// TM review round 2, item 1: the WebView's "Ctrl++" (`event.key` "+"
    /// without Shift) fires on the keypad plus, and on the "+" key of a
    /// layout that types it unshifted. GPUI reports both as "+", as it does
    /// US Shift+= (Shift dropped), except Linux's keypad, "add". So a "+"
    /// binding also fires on "add", and the keypad's other operators the
    /// same way; recorded from "add" it persists as the WebView's.
    #[test]
    fn a_plus_binding_fires_on_the_keypad_plus_too() {
        let fires_on = |webview: &str| variants(&from_webview(webview).unwrap());
        assert_eq!(
            fires_on("Ctrl++"),
            ["cmd-+", "ctrl-add", "cmd-add", "ctrl-+"]
        );
        assert_eq!(fires_on("Ctrl+Shift++"), fires_on("Ctrl++"));
        assert_eq!(fires_on("Alt+*"), ["alt-multiply", "alt-*"]);
        assert_eq!(fires_on("Alt+/"), ["alt-divide", "alt-/"]);
        assert_eq!(variants("ctrl-add"), ["cmd-add", "ctrl-add"]);
        let keys = recorded(true, false, false, false, "add").unwrap();
        assert_eq!(to_webview(&keys), "Ctrl++");
        assert_eq!(shortcut_label(&keys), "Ctrl++");
        let keys = recorded(true, false, false, false, "+").unwrap();
        assert_eq!(to_webview(&keys), "Ctrl+Shift++");
        assert_eq!(shortcut_label(&keys), "Ctrl+Shift++");
        assert_eq!(to_webview("ctrl-subtract"), "Ctrl+-");
    }

    /// TM review round 2, item 2: `shortcutKeyIdentity` reads a shifted
    /// digit's symbol as the digit, so "Ctrl+Shift+!" is "Ctrl+Shift+1":
    /// GPUI's Ctrl+Shift+1, `ctrl-!`, which GPUI emits (not `ctrl-shift-!`).
    #[test]
    fn a_shifted_digit_symbol_is_its_digits_press() {
        assert_eq!(from_webview("Ctrl+Shift+!").as_deref(), Some("ctrl-!"));
        assert_eq!(from_webview("Ctrl+Shift+1").as_deref(), Some("ctrl-!"));
        assert_eq!(from_webview("Shift+*").as_deref(), Some("*"));
        assert_eq!(from_webview("Alt+Shift+(").as_deref(), Some("alt-("));
        assert_eq!(to_webview("ctrl-!"), "Ctrl+Shift+1");
    }

    #[test]
    fn the_minus_key_round_trips_alone_and_as_a_chord_step() {
        for keys in ["-", "alt-k -", "ctrl--"] {
            let webview = to_webview(keys);
            assert!(!webview.trim().is_empty(), "{keys:?} has a label");
            assert_eq!(from_webview(&webview).as_deref(), Some(keys), "{webview:?}");
        }
        assert_eq!(to_webview("alt-k -"), "Alt+K -");
    }

    #[test]
    fn unknown_key_names_never_replace_a_default() {
        assert_eq!(from_webview("Ctrl+Foo"), None);
        assert_eq!(from_webview("Ctrl+F13").as_deref(), Some("ctrl-f13"));
        assert_eq!(from_webview("Ctrl+F25"), None);
        let ov: Overrides = [("edit.copy".to_string(), Some("Ctrl+Foo".to_string()))].into();
        assert_eq!(effective(&ov, CommandId::Copy).as_deref(), Some("ctrl-c"));
        assert_eq!(
            stroke_string(false, false, false, false, "audiovolumeup"),
            None
        );
        for c in COMMANDS {
            if let Some(keys) = c.shortcut {
                assert!(
                    parse(keys).is_some(),
                    "default {keys:?} of {:?} parses",
                    c.id
                );
            }
        }
    }

    #[test]
    fn the_keys_that_type_belong_to_text_fields() {
        for keys in ["h", "shift-h", "f5", "delete", "space", "ctrl-alt-q"] {
            assert!(types_in_fields(keys, false), "{keys}");
            assert!(types_in_fields(keys, true), "{keys}");
        }
        // Option types on macOS; Alt does nowhere else.
        for keys in ["alt-k h", "alt-'", "alt-right", "alt-shift-l"] {
            assert!(types_in_fields(keys, true), "{keys}");
            assert!(!types_in_fields(keys, false), "{keys}");
        }
        for keys in [
            "ctrl-h",
            "ctrl-shift-p",
            "cmd-k",
            "ctrl-alt-cmd-q",
            "ctrl-k h",
        ] {
            assert!(!types_in_fields(keys, false), "{keys}");
            assert!(!types_in_fields(keys, true), "{keys}");
        }
    }

    /// `separate-shortcut-settings.spec.ts` / `custom-chord-recording.spec.ts`:
    /// an export re-imports after Reset All, swaps import without
    /// intermediate conflicts, and explicit unbindings survive as `null`.
    #[test]
    fn exports_reimport_and_swaps_import_without_intermediate_conflicts() {
        let swapped = ov(&[
            ("navigation.goUp", Some("Alt+M B")),
            ("view.toggleSidebar", Some("Alt+Up")),
            ("edit.paste", None),
        ]);
        let text = export(&swapped, 1);
        let parsed: serde_json::Value = serde_json::from_str(&text).unwrap();
        // #2176: the export is `keybindings.json`'s document, stamp first,
        // and the import skips the stamp (not an invalid entry).
        assert_eq!(
            parsed.as_object().unwrap().keys().next().unwrap(),
            "$version"
        );
        assert_eq!(parsed["$version"], 1);
        assert_eq!(parsed["navigation.goUp"], "Alt+M B");
        assert_eq!(parsed["edit.paste"], serde_json::Value::Null);
        let done = import(&Overrides::new(), &text).unwrap();
        assert_eq!(done.next, swapped);
        assert_eq!(done.status(), "Imported 3 shortcuts");
        assert_eq!(effective(&done.next, GoUp).as_deref(), Some("alt-m b"));
        assert_eq!(effective(&done.next, Paste), None);
        // Importing over the same bindings changes nothing.
        assert_eq!(import(&swapped, &text).unwrap().next, swapped);
    }

    #[test]
    fn imports_skip_invalid_and_conflicting_entries_and_report_them() {
        let text = r#"{
            "navigation.goUp": "Ctrl+Shift+Y",
            "no.suchCommand": "Ctrl+Q",
            "view.toggleSidebar": "Ctrl+Nonsense+",
            "edit.copy": 42,
            "edit.paste": "Ctrl+`"
        }"#;
        let done = import(&Overrides::new(), text).unwrap();
        assert_eq!(done.applied, 1);
        assert_eq!(effective(&done.next, GoUp).as_deref(), Some("ctrl-shift-y"));
        // Ctrl+` is Terminal Here's, which the import keeps.
        assert_eq!(done.conflicting, ["edit.paste"]);
        assert_eq!(effective(&done.next, Paste).as_deref(), Some("ctrl-v"));
        let mut invalid = done.invalid.clone();
        invalid.sort();
        assert_eq!(
            invalid,
            ["edit.copy", "no.suchCommand", "view.toggleSidebar"]
        );
        assert!(done
            .status()
            .starts_with("Imported 1 shortcuts; skipped invalid entries: "));
        assert!(done
            .status()
            .ends_with("; skipped conflicting entries: edit.paste"));
    }

    /// Rejecting one entry keeps its old binding, which can then collide
    /// with another accepted entry: the plan rechecks until it is stable.
    #[test]
    fn a_rejected_entry_that_keeps_its_binding_rejects_what_took_it() {
        // Go Up takes Terminal Here's keys and Terminal Here moves onto
        // Paste's, which Paste keeps: Terminal Here is rejected, keeps
        // Ctrl+`, so Go Up must be rejected too.
        let text = r#"{"navigation.goUp": "Ctrl+`", "general.openTerminal": "Ctrl+V"}"#;
        let done = import(&Overrides::new(), text).unwrap();
        assert_eq!(done.applied, 0);
        let mut skipped = done.conflicting.clone();
        skipped.sort();
        assert_eq!(skipped, ["general.openTerminal", "navigation.goUp"]);
        assert_eq!(done.next, Overrides::new());
        // Freeing Paste's keys in the same file lets both through.
        let text = r#"{"navigation.goUp": "Ctrl+`", "general.openTerminal": "Ctrl+V", "edit.paste": null}"#;
        let done = import(&Overrides::new(), text).unwrap();
        assert_eq!((done.applied, done.conflicting.len()), (3, 0));
        assert_eq!(
            effective(&done.next, OpenTerminal).as_deref(),
            Some("ctrl-v")
        );
    }

    #[test]
    fn importing_a_window_chord_prefix_says_which_window_shortcut_it_overrides() {
        let done = import(&Overrides::new(), r#"{"navigation.goUp": "Ctrl+J M"}"#).unwrap();
        assert_eq!(
            done.status(),
            "Imported 1 shortcuts; overrides window shortcuts: Jobs Panel"
        );
        // The fixed chord yields to the user's binding.
        assert!(!bindings(&done.next)
            .iter()
            .any(|(id, k)| *id == OpenJobsPanel && k == "ctrl-j"));
    }

    #[test]
    fn malformed_import_files_fail_with_the_webviews_messages() {
        for (text, message) in [
            ("{not json", IMPORT_NOT_JSON),
            ("", IMPORT_NOT_JSON),
            ("[\"Ctrl+P\"]", IMPORT_NOT_OBJECT),
            ("null", IMPORT_NOT_OBJECT),
            ("\"Ctrl+P\"", IMPORT_NOT_OBJECT),
        ] {
            assert_eq!(import(&Overrides::new(), text), Err(message), "{text:?}");
        }
        // A large file of unknown ids is skipped, not applied.
        let big: String = format!(
            "{{{}}}",
            (0..5000)
                .map(|i| format!("\"x.{i}\": \"Ctrl+Q\""))
                .collect::<Vec<_>>()
                .join(",")
        );
        let done = import(&Overrides::new(), &big).unwrap();
        assert_eq!((done.applied, done.invalid.len()), (0, 5000));
    }
}
