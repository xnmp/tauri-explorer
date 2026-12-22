//! Markdown frontmatter for the preview's properties panel (ADR 0007,
//! `domain/markdown.ts` `extractFrontmatter`).
//!
//! A `---`-delimited header at the very start of the document becomes a
//! properties panel only when it is a non-empty mapping of string keys to
//! scalars or sequences of scalars. Anything else (empty, malformed, nested
//! or using YAML features beyond that) leaves the document to ordinary
//! Markdown rendering and never yields a partial panel.
//!
//! The WebView parses the header with a full YAML library. This parser reads
//! only the subset the panel can show (plain, single- and double-quoted
//! scalars; block and flow sequences of them; comments) and rejects every
//! other construct, so where the two disagree the shell falls back to plain
//! Markdown rather than inventing properties.

/// One property row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Property {
    Scalar {
        key: String,
        value: String,
    },
    /// Kept a list even with one item (ADR 0007).
    Sequence {
        key: String,
        values: Vec<String>,
    },
}

impl Property {
    pub fn key(&self) -> &str {
        match self {
            Property::Scalar { key, .. } | Property::Sequence { key, .. } => key,
        }
    }
}

/// The properties and the Markdown body after the header, or `None` to
/// render the whole document as Markdown.
pub fn extract(md: &str) -> Option<(Vec<Property>, &str)> {
    let (header, body) = split_header(md)?;
    let properties = parse_mapping(header)?;
    (!properties.is_empty()).then_some((properties, body))
}

/// `^\u{FEFF}?---[ \t]*\r?\n(header)\r?\n---[ \t]*(\r?\n|$)`, with the
/// shortest header.
fn split_header(md: &str) -> Option<(&str, &str)> {
    let rest = md.strip_prefix('\u{feff}').unwrap_or(md);
    let rest = rest.strip_prefix("---")?;
    let first_break = rest.find('\n')?;
    if !rest[..first_break]
        .trim_end_matches('\r')
        .trim_matches([' ', '\t'])
        .is_empty()
    {
        return None;
    }
    let header_start = &rest[first_break + 1..];
    let mut offset = 0;
    for line in header_start.split_inclusive('\n') {
        let bare = line.trim_end_matches('\n').trim_end_matches('\r');
        if let Some(after) = bare.strip_prefix("---") {
            if after.trim_matches([' ', '\t']).is_empty() && offset > 0 {
                // The header excludes the line break before the closing fence.
                let header = header_start[..offset]
                    .strip_suffix('\n')
                    .map(|h| h.strip_suffix('\r').unwrap_or(h))?;
                return Some((header, &header_start[offset + line.len()..]));
            }
        }
        offset += line.len();
    }
    None
}

fn parse_mapping(header: &str) -> Option<Vec<Property>> {
    let lines: Vec<&str> = header
        .lines()
        .map(|l| l.trim_end_matches('\r'))
        .filter(|l| !is_blank_or_comment(l))
        .collect();
    let mut properties: Vec<Property> = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        if line.starts_with([' ', '\t']) {
            return None; // an indented line outside a sequence: nesting
        }
        let (key, rest) = split_key(line)?;
        if properties.iter().any(|p| p.key() == key) {
            return None; // duplicate keys are a YAML error
        }
        let rest = strip_comment(rest).trim();
        i += 1;
        let property = if rest.is_empty() {
            // A block sequence, or a null value (which the panel rejects).
            let mut values = Vec::new();
            while i < lines.len() {
                let item = lines[i].trim_start_matches([' ', '\t']);
                let Some(value) = item.strip_prefix('-') else {
                    break;
                };
                if !(value.is_empty() || value.starts_with([' ', '\t'])) {
                    return None;
                }
                values.push(scalar(strip_comment(value).trim())?);
                i += 1;
            }
            if values.is_empty() {
                return None;
            }
            Property::Sequence { key, values }
        } else if let Some(inner) = rest.strip_prefix('[') {
            Property::Sequence {
                key,
                values: flow_sequence(inner)?,
            }
        } else {
            Property::Scalar {
                key,
                value: scalar(rest)?,
            }
        };
        properties.push(property);
    }
    Some(properties)
}

fn is_blank_or_comment(line: &str) -> bool {
    let t = line.trim();
    t.is_empty() || t.starts_with('#')
}

/// `key: rest` with a string key (quoted or plain).
fn split_key(line: &str) -> Option<(String, &str)> {
    if let Some(q @ ('"' | '\'')) = line.chars().next() {
        let (key, len) = quoted(line, q)?;
        let rest = line[len..].strip_prefix(':')?;
        if !(rest.is_empty() || rest.starts_with([' ', '\t'])) {
            return None;
        }
        return Some((key, rest));
    }
    let colon = line
        .find(": ")
        .or_else(|| line.strip_suffix(':').map(|k| k.len()))?;
    let key = line[..colon].trim_end();
    if key.is_empty() || key.starts_with(INDICATORS) || key.contains(" #") {
        return None;
    }
    // YAML reads these keys as numbers, booleans or null: not string keys.
    if typed_plain(key).is_some() {
        return None;
    }
    Some((key.to_string(), &line[colon + 1..]))
}

/// Characters that start a YAML construct the panel does not read.
const INDICATORS: [char; 13] = [
    '&', '*', '!', '|', '>', '{', '}', '[', ']', '%', '@', '`', ',',
];

/// Drops a ` #` comment from an unquoted value.
fn strip_comment(s: &str) -> &str {
    let mut in_quote: Option<char> = None;
    let mut prev_space = true;
    for (i, c) in s.char_indices() {
        match in_quote {
            Some(q) if c == q => in_quote = None,
            Some(_) => {}
            None if (c == '"' || c == '\'') && prev_space => in_quote = Some(c),
            None if c == '#' && prev_space => return &s[..i],
            None => {}
        }
        prev_space = c == ' ' || c == '\t';
    }
    s
}

/// One scalar value as the WebView shows it (`String(value ?? "")`).
fn scalar(s: &str) -> Option<String> {
    let s = s.trim();
    if s.is_empty() {
        return Some(String::new()); // `- ` is a null item: shown empty
    }
    if let Some(q @ ('"' | '\'')) = s.chars().next() {
        let (value, len) = quoted(s, q)?;
        return s[len..].trim().is_empty().then_some(value);
    }
    if s.starts_with(INDICATORS) || s.starts_with("- ") || s == "-" || s.contains(": ") {
        return None;
    }
    if s.ends_with(':') {
        return None; // a nested mapping key
    }
    Some(typed_plain(s).unwrap_or_else(|| s.to_string()))
}

/// The text YAML's core schema gives a typed plain scalar, or `None` for a
/// string: `null`/`~` show empty, booleans lowercase, numbers normalized.
fn typed_plain(s: &str) -> Option<String> {
    match s {
        "null" | "Null" | "NULL" | "~" => return Some(String::new()),
        "true" | "True" | "TRUE" => return Some("true".into()),
        "false" | "False" | "FALSE" => return Some("false".into()),
        _ => {}
    }
    let digits = s.strip_prefix(['-', '+']).unwrap_or(s);
    if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
        return s.parse::<i64>().ok().map(|n| n.to_string());
    }
    let numeric = digits
        .bytes()
        .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'e' | b'E' | b'-' | b'+'))
        && digits.bytes().any(|b| b.is_ascii_digit())
        && digits
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_digit() || b == b'.');
    if numeric {
        if let Ok(f) = s.parse::<f64>() {
            if f.is_finite() {
                return Some(f.to_string());
            }
        }
    }
    None
}

/// A quoted scalar at the start of `s`: its value and the bytes it spans.
fn quoted(s: &str, q: char) -> Option<(String, usize)> {
    let mut out = String::new();
    let mut chars = s.char_indices().skip(1).peekable();
    while let Some((i, c)) = chars.next() {
        match (q, c) {
            ('\'', '\'') => {
                if chars.peek().map(|&(_, n)| n) == Some('\'') {
                    chars.next();
                    out.push('\'');
                } else {
                    return Some((out, i + 1));
                }
            }
            ('"', '"') => return Some((out, i + 1)),
            ('"', '\\') => {
                let (_, e) = chars.next()?;
                out.push(match e {
                    'n' => '\n',
                    't' => '\t',
                    '\\' => '\\',
                    '"' => '"',
                    '/' => '/',
                    '0' => '\0',
                    _ => return None, // \x, \u and the rest: not read here
                });
            }
            _ => out.push(c),
        }
    }
    None
}

/// The items of `[a, "b", 'c']` (after the `[`), flat only.
fn flow_sequence(inner: &str) -> Option<Vec<String>> {
    let inner = inner.trim_end();
    let body = inner.strip_suffix(']')?;
    let mut values = Vec::new();
    let mut rest = body.trim();
    while !rest.is_empty() {
        let (value, len) = match rest.chars().next() {
            Some(q @ ('"' | '\'')) => quoted(rest, q)?,
            _ => {
                let end = rest.find(',').unwrap_or(rest.len());
                let item = rest[..end].trim();
                if item.is_empty() || item.contains(['[', ']', '{', '}']) {
                    return None;
                }
                (scalar(item)?, end)
            }
        };
        values.push(value);
        rest = rest[len..].trim_start();
        match rest.strip_prefix(',') {
            Some(after) => rest = after.trim_start(),
            None if rest.is_empty() => {}
            None => return None,
        }
    }
    Some(values)
}

/// The narrowest Markdown container (CSS px) that keeps a property's key
/// beside its value (`PreviewTextDocument.svelte`, #792): the properties
/// box's 22px of padding and border, the 76px key column, the 8px gap and
/// a 96px value. Narrower, the key stacks above its value so the value
/// keeps a readable width.
pub const SIDE_BY_SIDE_MIN_WIDTH: f32 = 202.0;

/// Whether properties stack (key above value) in a Markdown container
/// `width` CSS px wide (`@container preview-markdown (width < 202px)`). An
/// unmeasured (non-finite) width keeps them side by side.
pub fn stacks(width: f32) -> bool {
    width < SIDE_BY_SIDE_MIN_WIDTH
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn properties_stack_below_the_side_by_side_width() {
        assert!(stacks(201.9));
        assert!(stacks(0.0));
        assert!(!stacks(202.0));
        assert!(!stacks(f32::NAN), "unmeasured stays side by side");
        assert!(!stacks(f32::INFINITY));
    }

    fn scalar_prop(key: &str, value: &str) -> Property {
        Property::Scalar {
            key: key.into(),
            value: value.into(),
        }
    }

    fn seq(key: &str, values: &[&str]) -> Property {
        Property::Sequence {
            key: key.into(),
            values: values.iter().map(|v| v.to_string()).collect(),
        }
    }

    #[test]
    fn scalars_and_sequences_become_properties_and_the_body_follows() {
        let md = "---\ntitle: Hello world\ntags: [rust, \"gpui, ui\"]\naliases:\n  - one\nempty_list: []\n---\n# Body\n";
        let (props, body) = extract(md).unwrap();
        assert_eq!(
            props,
            [
                scalar_prop("title", "Hello world"),
                seq("tags", &["rust", "gpui, ui"]),
                seq("aliases", &["one"]),
                seq("empty_list", &[]),
            ]
        );
        assert_eq!(body, "# Body\n");
    }

    #[test]
    fn typed_scalars_read_as_yaml_shows_them() {
        let md = "---\ndraft: True\ncount: 007\nratio: 1.50\nnothing: ~\nquoted: 'it''s'\nescaped: \"a\\tb\"\nnote: keep # a comment\n---\n";
        let (props, body) = extract(md).unwrap();
        assert_eq!(
            props,
            [
                scalar_prop("draft", "true"),
                scalar_prop("count", "7"),
                scalar_prop("ratio", "1.5"),
                scalar_prop("nothing", ""),
                scalar_prop("quoted", "it's"),
                scalar_prop("escaped", "a\tb"),
                scalar_prop("note", "keep"),
            ]
        );
        assert_eq!(body, "");
    }

    #[test]
    fn the_header_must_open_the_document_and_close() {
        assert!(
            extract("# Title\n---\na: b\n---\n").is_none(),
            "not at the start"
        );
        assert!(extract("---\na: b\n").is_none(), "never closed");
        assert!(extract("---\n---\n").is_none(), "empty");
        assert!(
            extract("\u{feff}---\r\na: b\r\n---\r\nbody").is_some(),
            "BOM and CRLF"
        );
        assert!(
            extract("--- \na: b\n---  \n").is_some(),
            "trailing blanks on fences"
        );
        assert!(extract("----\na: b\n---\n").is_none());
    }

    /// Nested, malformed or unsupported metadata never yields a partial
    /// panel: the whole document renders as Markdown (ADR 0007).
    #[test]
    fn anything_the_panel_cannot_show_falls_back_to_markdown() {
        for header in [
            "author:\n  name: Ada", // nested mapping
            "list:\n  - a: 1",      // mapping inside a sequence
            "a: [1, [2]]",          // nested flow sequence
            "a: {b: c}",            // flow mapping
            "a: |\n  block",        // block scalar
            "a: &x 1\nb: *x",       // anchors and aliases
            "a: 1\na: 2",           // duplicate key
            "1: numeric key",       // not a string key
            "a:",                   // a null value
            "a: b\n  continued",    // multi-line plain scalar
            "just text",            // not a mapping
            "a: \"unterminated",
            "a: [1, 2",
            "a: b: c",
        ] {
            let md = format!("---\n{header}\n---\nbody");
            assert!(extract(&md).is_none(), "{header:?}");
        }
    }

    /// Keys and values stay text: markup in them is never interpreted.
    #[test]
    fn hostile_keys_and_values_are_kept_as_text() {
        let md = "---\n\"<b>key</b>\": \"<img src=x onerror=alert(1)>\"\nlinks: ['javascript:alert(1)']\n---\n";
        let (props, _) = extract(md).unwrap();
        assert_eq!(
            props,
            [
                scalar_prop("<b>key</b>", "<img src=x onerror=alert(1)>"),
                seq("links", &["javascript:alert(1)"]),
            ]
        );
    }
}
