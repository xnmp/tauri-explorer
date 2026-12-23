//! Code highlighting for the Markdown preview's fenced blocks
//! (`domain/syntax-highlight.ts::highlightLanguage`). The WebView runs
//! highlight.js and colours its token classes with the GitHub palettes in
//! `themes/syntax.css`; here syntect's Sublime grammars tokenise, each scope
//! stack maps to the hljs class it corresponds to, and the class takes the
//! same colour. As in the WebView, an unknown or missing language renders
//! plain (no auto-detection).

use std::ops::Range;
use std::sync::OnceLock;

use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxReference, SyntaxSet};

use crate::domain::theme::Rgba;

/// An hljs token class (`syntax.css` groups them by colour).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenKind {
    /// `.hljs` itself: unclassified text.
    Plain,
    /// `keyword`, `type`, `variable.language_`, `template-tag`.
    Keyword,
    /// `title`, `title.function_`, `title.class_`.
    Title,
    /// `attr`, `literal`, `number`, `operator`, `meta`, `variable`,
    /// selector attributes.
    Literal,
    /// `string`, `regexp`.
    String,
    /// `built_in`, `symbol`.
    BuiltIn,
    /// `comment`, `code`, `formula`.
    Comment,
    /// `name`, `quote`, `selector-tag`, `selector-pseudo`.
    Name,
    /// `section` (bold).
    Section,
    /// `bullet`.
    Bullet,
}

impl TokenKind {
    /// The token's colour in GitHub Light (`.hljs-light`) or GitHub Dark
    /// (`.hljs-dark`).
    pub fn color(self, dark: bool) -> Rgba {
        let hex = match (self, dark) {
            (TokenKind::Plain, false) => 0x24292e,
            (TokenKind::Plain, true) => 0xc9d1d9,
            (TokenKind::Keyword, false) => 0xd73a49,
            (TokenKind::Keyword, true) => 0xff7b72,
            (TokenKind::Title, false) => 0x6f42c1,
            (TokenKind::Title, true) => 0xd2a8ff,
            (TokenKind::Literal, false) => 0x005cc5,
            (TokenKind::Literal, true) => 0x79c0ff,
            (TokenKind::String, false) => 0x032f62,
            (TokenKind::String, true) => 0xa5d6ff,
            (TokenKind::BuiltIn, false) => 0xe36209,
            (TokenKind::BuiltIn, true) => 0xffa657,
            (TokenKind::Comment, false) => 0x6a737d,
            (TokenKind::Comment, true) => 0x8b949e,
            (TokenKind::Name, false) => 0x22863a,
            (TokenKind::Name, true) => 0x7ee787,
            (TokenKind::Section, false) => 0x005cc5,
            (TokenKind::Section, true) => 0x1f6feb,
            (TokenKind::Bullet, false) => 0x735c0f,
            (TokenKind::Bullet, true) => 0xf2cc60,
        };
        Rgba::hex(hex)
    }

    pub fn bold(self) -> bool {
        self == TokenKind::Section
    }
}

/// The hljs class for the innermost scope that names one, over `text`.
/// highlight.js's grammars class no symbolic operator (`=`, `+`, `=>`) and
/// no placeholder inside a string (`"{x}"` is all string), and call a
/// macro (`println!`) a built-in; a word operator (`and`, `in`) is a
/// keyword.
fn classify(stack: &[Scope], text: &str) -> TokenKind {
    for scope in stack.iter().rev() {
        let s = scope.build_string();
        let has = |prefix: &str| s == prefix || s.starts_with(&format!("{prefix}."));
        // Sublime's Rust grammar scopes SCREAMING_CASE names (`const ID`)
        // `constant.other.rust`; hljs's Rust grammar leaves them unclassed.
        let kind = if has("constant.other.placeholder") || s == "constant.other.rust" {
            continue;
        } else if has("keyword.operator") {
            if text.trim().chars().all(char::is_alphabetic) && !text.trim().is_empty() {
                TokenKind::Keyword
            } else {
                TokenKind::Plain
            }
        } else if has("comment") {
            TokenKind::Comment
        } else if has("string") {
            TokenKind::String
        } else if has("constant.other.symbol") {
            TokenKind::BuiltIn
        } else if has("constant.numeric")
            || has("constant.language")
            || has("constant.character")
            || has("constant.other")
            || has("entity.other.attribute-name")
            || has("variable.other.constant")
        {
            TokenKind::Literal
        } else if has("keyword") || has("storage") || has("variable.language") {
            TokenKind::Keyword
        } else if has("entity.name.tag") {
            TokenKind::Name
        } else if has("entity.name.section") || has("markup.heading") {
            TokenKind::Section
        } else if has("entity.name") || has("entity.other.inherited-class") {
            TokenKind::Title
        } else if has("support.function")
            || has("support.macro")
            || has("support.type")
            || has("support.class")
            || has("support.constant")
        {
            TokenKind::BuiltIn
        } else if has("markup.list") || has("punctuation.definition.list") {
            TokenKind::Bullet
        } else if has("markup.quote") {
            TokenKind::Name
        } else {
            continue;
        };
        return kind;
    }
    TokenKind::Plain
}

fn syntaxes() -> &'static SyntaxSet {
    static SET: OnceLock<SyntaxSet> = OnceLock::new();
    SET.get_or_init(SyntaxSet::load_defaults_newlines)
}

/// Grammars syntect's default set lacks and highlight.js registers (Kotlin,
/// Swift, SCSS, INI and TOML), from bat's set. Loaded the first time a
/// block asks for one of them, never at startup.
fn extra_syntaxes() -> &'static SyntaxSet {
    static SET: OnceLock<SyntaxSet> = OnceLock::new();
    SET.get_or_init(two_face::syntax::extra_newlines)
}

/// The grammar for a fence's info string, with the set it belongs to.
/// hljs aliases that syntect's default set lacks fall back to their nearest
/// grammar (TypeScript to JavaScript), or to bat's extra set.
fn syntax_for(lang: &str) -> Option<(&'static SyntaxSet, &'static SyntaxReference)> {
    let lang = lang.trim().to_ascii_lowercase();
    if lang.is_empty() {
        return None;
    }
    let alias = match lang.as_str() {
        "ts" | "typescript" | "tsx" | "jsx" | "mjs" | "cjs" | "javascript" | "mts" | "cts" => "js",
        "shell" | "zsh" | "console" | "bash" | "fish" => "sh",
        "csharp" => "cs",
        "makefile" | "mk" => "make",
        "html" | "htm" | "svg" | "svelte" | "vue" => "xml",
        "py" => "python",
        "rs" => "rust",
        "yml" => "yaml",
        "md" => "markdown",
        "c++" => "cpp",
        "golang" => "go",
        // hljs's `ini` grammar also takes TOML, and `scss` takes Sass.
        "toml" | "cfg" | "conf" | "env" | "properties" => "ini",
        "sass" => "scss",
        "kt" | "kts" => "kotlin",
        other => other,
    };
    let defaults = syntaxes();
    match defaults.find_syntax_by_token(alias) {
        Some(syntax) => Some((defaults, syntax)),
        None => {
            let extra = extra_syntaxes();
            extra.find_syntax_by_token(alias).map(|s| (extra, s))
        }
    }
}

/// The highlight.js language a preview highlights `name` in
/// (`syntax-highlight.ts::hasLanguageSupport`, with each registered
/// language's built-in aliases and the app's `registerAliases`, the later
/// winning: `jsx`/`tsx` are XML): the text after the last
/// dot, lowercased, when it names a registered language or alias, so
/// `Makefile` (no dot) is `makefile` and `notes.txt` has none.
pub fn language_for_file(name: &str) -> Option<&'static str> {
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    let lang = match ext.as_str() {
        "bash" | "sh" | "zsh" | "fish" => "bash",
        "c" | "h" => "c",
        "cpp" | "cc" | "cxx" | "hpp" | "hxx" | "hh" | "c++" | "h++" => "cpp",
        "csharp" | "cs" | "c#" => "csharp",
        "css" => "css",
        "diff" | "patch" => "diff",
        "go" | "golang" => "go",
        "xml" | "htm" | "html" | "svg" | "svelte" | "vue" | "jsx" | "tsx" | "xhtml" | "rss"
        | "atom" | "xjb" | "xsd" | "xsl" | "plist" | "wsf" => "xml",
        "ini" | "toml" | "cfg" | "conf" | "env" | "properties" => "ini",
        "java" | "jsp" => "java",
        "javascript" | "js" | "mjs" | "cjs" => "javascript",
        "json" | "jsonc" | "json5" => "json",
        "kotlin" | "kt" | "kts" => "kotlin",
        "lua" | "pluto" => "lua",
        "makefile" | "mk" | "mak" | "make" => "makefile",
        "markdown" | "md" | "mdx" | "mkdown" | "mkd" => "markdown",
        "perl" | "pl" | "pm" => "perl",
        "php" => "php",
        "python" | "py" | "pyw" | "pyi" | "gyp" | "ipython" => "python",
        "ruby" | "rb" | "gemspec" | "rake" | "podspec" | "thor" | "irb" => "ruby",
        "rust" | "rs" => "rust",
        "scss" | "sass" => "scss",
        "shell" | "console" | "shellsession" => "shell",
        "sql" => "sql",
        "swift" => "swift",
        "typescript" | "ts" | "mts" | "cts" => "typescript",
        "yaml" | "yml" => "yaml",
        _ => return None,
    };
    Some(lang)
}

/// One line's tokens: byte ranges into that line, contiguous and covering
/// it, with adjacent equal kinds merged.
pub type LineTokens = Vec<(Range<usize>, TokenKind)>;

/// Tokenises `code` in `lang`, line by line (lines split on `\n`, without
/// it). `None` when the language is missing or unknown: the WebView then
/// shows the block unhighlighted.
pub fn highlight(code: &str, lang: Option<&str>) -> Option<Vec<LineTokens>> {
    let (set, syntax) = syntax_for(lang?)?;
    let mut state = ParseState::new(syntax);
    let mut stack = ScopeStack::new();
    let mut out = Vec::new();
    for line in code.split('\n') {
        // The grammars expect the newline (`load_defaults_newlines`).
        let with_nl = format!("{line}\n");
        let ops = match state.parse_line(&with_nl, set) {
            Ok(ops) => ops,
            Err(_) => return None,
        };
        let mut tokens: LineTokens = Vec::new();
        let mut push = |range: Range<usize>, kind: TokenKind| {
            if range.is_empty() {
                return;
            }
            match tokens.last_mut() {
                Some((last, k)) if *k == kind && last.end == range.start => last.end = range.end,
                _ => tokens.push((range, kind)),
            }
        };
        let mut at = 0;
        for (offset, op) in ops {
            let offset = offset.min(line.len());
            push(at..offset, classify(stack.as_slice(), &line[at..offset]));
            at = offset;
            if stack.apply(&op).is_err() {
                return None;
            }
        }
        push(at..line.len(), classify(stack.as_slice(), &line[at..]));
        if syntax.name == "Rust" {
            rust_bindings(line, &mut tokens);
            tokens = rust_calls(line, tokens);
        }
        out.push(tokens);
    }
    Some(out)
}

/// highlight.js's Rust grammar classes every called name (`name(`,
/// `.name(`, `Path::name(`) as `title.function.invoke`, drawn as a title;
/// syntect leaves a path call plain and a method call `support.function`
/// (the built-in colour). A macro (`name!(`) stays a built-in, and only
/// plain or built-in text is looked at, so strings and comments stay out.
/// A name not called that the grammar lists with the primitives as a
/// `type` (`RUST_STD_TYPES`) takes the keyword colour.
fn rust_calls(line: &str, tokens: LineTokens) -> LineTokens {
    const RUST_STD_TYPES: [&str; 5] = ["Box", "Option", "Result", "String", "Vec"];
    let mut out: LineTokens = Vec::with_capacity(tokens.len());
    let mut push = |range: Range<usize>, kind: TokenKind| match out.last_mut() {
        Some((last, k)) if *k == kind && last.end == range.start => last.end = range.end,
        _ if range.is_empty() => {}
        _ => out.push((range, kind)),
    };
    for (range, kind) in tokens {
        if !matches!(kind, TokenKind::Plain | TokenKind::BuiltIn) {
            push(range, kind);
            continue;
        }
        let mut at = range.start;
        let text = &line[range.clone()];
        let mut chars = text.char_indices().peekable();
        while let Some((i, c)) = chars.next() {
            if !(c == '_' || c.is_alphabetic()) {
                continue;
            }
            let start = range.start + i;
            let mut end = start + c.len_utf8();
            while let Some(&(j, d)) = chars.peek() {
                if !(d == '_' || d.is_alphanumeric()) {
                    break;
                }
                end = range.start + j + d.len_utf8();
                chars.next();
            }
            let class = if line[end..].trim_start().starts_with('(') {
                TokenKind::Title
            } else if RUST_STD_TYPES.contains(&&line[start..end]) {
                TokenKind::Keyword
            } else {
                continue;
            };
            push(at..start, kind);
            push(start..end, class);
            at = end;
        }
        push(at..range.end, kind);
    }
    out
}

/// highlight.js's Rust grammar classes the name after `let` (or `let mut`)
/// and a `for` loop's name before `in` as `variable`; syntect leaves them
/// plain. The keywords are already tokens, so strings and comments stay
/// out of it.
fn rust_bindings(line: &str, tokens: &mut LineTokens) {
    let mut k = 0;
    while k < tokens.len() {
        let text = |k: usize| tokens.get(k).map(|(r, kind)| (&line[r.clone()], *kind));
        let name_at = match text(k) {
            Some(("let", TokenKind::Keyword)) => match (text(k + 1), text(k + 2)) {
                (Some((gap, TokenKind::Plain)), Some(("mut", TokenKind::Keyword)))
                    if gap.trim().is_empty() =>
                {
                    Some(k + 3)
                }
                _ => Some(k + 1),
            },
            Some(("for", TokenKind::Keyword)) => {
                matches!(text(k + 2), Some(("in", TokenKind::Keyword))).then_some(k + 1)
            }
            _ => None,
        };
        if let Some(n) = name_at.filter(|&n| matches!(text(n), Some((_, TokenKind::Plain)))) {
            let range = tokens[n].0.clone();
            let gap = &line[range.clone()];
            let start = range.start + (gap.len() - gap.trim_start().len());
            let len = line[start..range.end]
                .char_indices()
                .find(|&(i, c)| !(c == '_' || c.is_alphanumeric()) || (i == 0 && c.is_numeric()))
                .map_or(range.end - start, |(i, _)| i);
            if start > range.start && len > 0 {
                let name = start..start + len;
                let after =
                    (name.end < range.end).then_some((name.end..range.end, TokenKind::Plain));
                tokens.splice(
                    n..=n,
                    [
                        (range.start..start, TokenKind::Plain),
                        (name, TokenKind::Literal),
                    ]
                    .into_iter()
                    .chain(after),
                );
            }
        }
        k += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds_of(code: &str, lang: &str) -> Vec<(String, TokenKind)> {
        let lines = highlight(code, Some(lang)).expect("known language");
        code.split('\n')
            .zip(lines)
            .flat_map(|(line, tokens)| {
                tokens
                    .into_iter()
                    .map(move |(r, k)| (line[r].to_string(), k))
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    fn kind(tokens: &[(String, TokenKind)], text: &str) -> TokenKind {
        tokens
            .iter()
            .find(|(t, _)| t.contains(text))
            .unwrap_or_else(|| panic!("{text} in {tokens:?}"))
            .1
    }

    /// `LB:code-preview-font`: highlight.js registers Kotlin, Swift, SCSS and
    /// INI (which also takes TOML); syntect's default set has none of them,
    /// so each came out plain until bat's grammars were added.
    #[test]
    fn kotlin_swift_scss_and_ini_are_highlighted() {
        let kt = kinds_of("fun main() {\n    val x = \"hi\" // note\n}", "kotlin");
        assert_eq!(kind(&kt, "fun"), TokenKind::Keyword, "{kt:?}");
        assert_eq!(kind(&kt, "\"hi\""), TokenKind::String);
        assert_eq!(kind(&kt, "// note"), TokenKind::Comment);
        let sw = kinds_of("func greet() -> String {\n    let n = 42 // c\n}", "swift");
        assert_eq!(kind(&sw, "func"), TokenKind::Keyword, "{sw:?}");
        assert_eq!(kind(&sw, "42"), TokenKind::Literal);
        assert_eq!(kind(&sw, "// c"), TokenKind::Comment);
        let scss = kinds_of("$gap: 4px;\n.a { color: red; // x\n}", "scss");
        assert_eq!(kind(&scss, "// x"), TokenKind::Comment, "{scss:?}");
        assert!(
            scss.iter().any(|(_, k)| *k != TokenKind::Plain),
            "scss draws more than plain text: {scss:?}"
        );
        for lang in ["ini", "toml"] {
            let ini = kinds_of("[server]\n# note\nport = 8080", lang);
            assert_ne!(kind(&ini, "port"), TokenKind::Plain, "{lang}: {ini:?}");
            assert_eq!(kind(&ini, "# note"), TokenKind::Comment, "{lang}: {ini:?}");
        }
        // Files take them by extension, and the defaults keep their own.
        for name in [
            "a.kt", "a.kts", "a.swift", "a.scss", "a.sass", "a.toml", "a.ini",
        ] {
            let lang = language_for_file(name).expect(name);
            assert!(highlight("x", Some(lang)).is_some(), "{name}: {lang}");
        }
        assert_eq!(
            kind(&kinds_of("fn a() {}", "rust"), "fn"),
            TokenKind::Keyword
        );
    }

    #[test]
    fn rust_tokens_take_the_hljs_classes() {
        let tokens = kinds_of("fn main() {\n    // hi\n    let s = \"x\"; 42\n}", "rust");
        assert_eq!(kind(&tokens, "fn"), TokenKind::Keyword);
        assert_eq!(kind(&tokens, "main"), TokenKind::Title);
        assert_eq!(kind(&tokens, "// hi"), TokenKind::Comment);
        assert_eq!(kind(&tokens, "\"x\""), TokenKind::String);
        assert_eq!(kind(&tokens, "42"), TokenKind::Literal);
    }

    /// PIX-2(f), preview-markdown of parity run 2026-12-13-143452: the
    /// WebView draws `=` and the `{greeting}` placeholder unclassed (the
    /// base colour and the string's), `println!` as a built-in (orange).
    #[test]
    fn rust_operators_placeholders_and_macros_take_the_webviews_classes() {
        let tokens = kinds_of(
            "let greeting = \"hello\";\nprintln!(\"{greeting}\");\nlet b = x + 1;",
            "rust",
        );
        assert_eq!(kind(&tokens, "="), TokenKind::Plain, "{tokens:?}");
        assert_eq!(kind(&tokens, "+"), TokenKind::Plain);
        assert_eq!(kind(&tokens, "{greeting}"), TokenKind::String);
        assert_eq!(kind(&tokens, "println!"), TokenKind::BuiltIn);
        let py = kinds_of("x = a and not b", "python");
        assert_eq!(kind(&py, "and"), TokenKind::Keyword, "{py:?}");
    }

    /// PIX-3(f), preview-markdown of parity run 2026-12-14-041742: hljs's
    /// Rust grammar classes the name a `let` (or `let mut`) binds, and a
    /// `for` loop's, as `variable` (light blue); syntect leaves them plain.
    #[test]
    fn rust_bindings_take_the_variable_class() {
        let tokens = kinds_of(
            "let greeting = 1;\nlet mut n = 2;\nfor item in v {}\n// let note = 3;\nlet s = \"let x\";",
            "rust",
        );
        let exact = |text: &str| {
            tokens
                .iter()
                .find(|(t, _)| t.trim() == text)
                .unwrap_or_else(|| panic!("{text} alone in {tokens:?}"))
                .1
        };
        assert_eq!(exact("greeting"), TokenKind::Literal, "{tokens:?}");
        assert_eq!(exact("n"), TokenKind::Literal);
        assert_eq!(exact("item"), TokenKind::Literal);
        assert_eq!(exact("s"), TokenKind::Literal);
        assert_eq!(kind(&tokens, "let note"), TokenKind::Comment);
        assert_eq!(kind(&tokens, "let x"), TokenKind::String);
        assert_eq!(kind(&tokens, "v {}"), TokenKind::Plain);
    }

    /// PIX-4(d), preview-code of parity run 2026-12-14-125409: hljs draws
    /// every called name as a title (purple in GitHub Light): methods,
    /// path calls and plain calls, where GPUI drew methods orange and
    /// `HashMap::new` plain. Macros stay built-ins; a name not called, a
    /// string and a comment keep their classes.
    #[test]
    fn rust_calls_take_the_title_class() {
        let tokens = kinds_of(
            "let m = HashMap::new();\nfor w in text.split_whitespace() {}\n\
             *c.entry(w).or_insert(0) += 1;\nlet n = word_counts (\"x(\");\n\
             println!(\"{w}\"); // f(x)\nlet v: Vec<_> = it.into_iter().collect();",
            "rust",
        );
        let exact = |text: &str| {
            tokens
                .iter()
                .find(|(t, _)| t == text)
                .unwrap_or_else(|| panic!("{text} alone in {tokens:?}"))
                .1
        };
        for name in [
            "new",
            "split_whitespace",
            "entry",
            "or_insert",
            "word_counts",
            "into_iter",
            "collect",
        ] {
            assert_eq!(exact(name), TokenKind::Title, "{name} in {tokens:?}");
        }
        assert_eq!(kind(&tokens, "println!"), TokenKind::BuiltIn);
        assert_eq!(kind(&tokens, "\"x(\""), TokenKind::String);
        assert_eq!(kind(&tokens, "// f(x)"), TokenKind::Comment);
        assert_ne!(kind(&tokens, "HashMap"), TokenKind::Title);
        assert_ne!(kind(&tokens, "text"), TokenKind::Title);
    }

    /// git-lab-scm-diff of parity run 2026-12-19-174145: hljs's Rust
    /// grammar classes neither a `const` name nor a SCREAMING_CASE one
    /// (`pub const ID: u32 = 4;` draws `ID` plain); syntect scopes them
    /// `constant.other`, which drew them as literals.
    #[test]
    fn rust_screaming_case_names_stay_plain() {
        let tokens = kinds_of(
            "pub const ID: u32 = 4;
let x = MAX_LEN + 1;",
            "rust",
        );
        let exact = |text: &str| {
            tokens
                .iter()
                .find(|(t, _)| t.trim() == text)
                .unwrap_or_else(|| panic!("{text} alone in {tokens:?}"))
                .1
        };
        assert_eq!(kind(&tokens, "ID"), TokenKind::Plain, "{tokens:?}");
        assert_eq!(kind(&tokens, "MAX_LEN"), TokenKind::Plain, "{tokens:?}");
        assert_eq!(exact("4"), TokenKind::Literal);
        assert_eq!(exact("x"), TokenKind::Literal);
    }

    /// preview-code of parity run 2026-12-20-143153: hljs's Rust grammar
    /// lists `Box`, `Option`, `Result`, `String` and `Vec` with the
    /// primitives as `type` (the keyword colour); syntect left them plain.
    /// Other capitalised names (`HashMap`) stay plain, a called one is a
    /// title, and strings and comments keep their classes.
    #[test]
    fn rusts_std_types_take_the_type_class() {
        let tokens = kinds_of(
            "let v: Vec<_> = x;\nfn f(o: Option<String>) -> Result<Box<u8>, ()> {}\n\
             let m = HashMap::new(); let s = String::from(\"Vec\"); // Vec",
            "rust",
        );
        let exact = |text: &str| {
            tokens
                .iter()
                .find(|(t, _)| t == text)
                .unwrap_or_else(|| panic!("{text} alone in {tokens:?}"))
                .1
        };
        for name in ["Vec", "Option", "String", "Result", "Box"] {
            assert_eq!(exact(name), TokenKind::Keyword, "{name} in {tokens:?}");
        }
        assert_eq!(exact("from"), TokenKind::Title);
        assert_ne!(kind(&tokens, "HashMap"), TokenKind::Keyword);
        assert_eq!(kind(&tokens, "\"Vec\""), TokenKind::String);
        assert_eq!(kind(&tokens, "// Vec"), TokenKind::Comment);
    }

    #[test]
    fn symbols_take_the_built_in_colour() {
        let tokens = kinds_of("x = :sym", "ruby");
        assert_eq!(kind(&tokens, ":sym"), TokenKind::BuiltIn, "{tokens:?}");
    }

    #[test]
    fn tokens_cover_every_line_exactly() {
        let code = "def f(a):\n\n    return a  # done\n";
        let lines = highlight(code, Some("python")).unwrap();
        for (line, tokens) in code.split('\n').zip(&lines) {
            let mut at = 0;
            for (r, _) in tokens {
                assert_eq!(r.start, at, "contiguous in {line:?}");
                at = r.end;
            }
            assert_eq!(at, line.len(), "covers {line:?}");
        }
        assert_eq!(lines.len(), code.split('\n').count());
    }

    #[test]
    fn missing_or_unknown_languages_stay_plain_and_aliases_resolve() {
        assert_eq!(highlight("x", None), None);
        assert_eq!(highlight("x", Some("")), None);
        assert_eq!(highlight("x", Some("no-such-language")), None);
        assert!(highlight("const a = 1", Some("ts")).is_some());
        assert!(highlight("echo hi", Some("bash")).is_some());
        assert!(highlight("", Some("rust")).is_some(), "empty code");
    }

    #[test]
    fn palettes_match_the_webview_in_both_schemes() {
        assert_eq!(TokenKind::Keyword.color(false), Rgba::hex(0xd73a49));
        assert_eq!(TokenKind::Keyword.color(true), Rgba::hex(0xff7b72));
        assert_eq!(TokenKind::String.color(false), Rgba::hex(0x032f62));
        assert_eq!(TokenKind::Comment.color(true), Rgba::hex(0x8b949e));
        assert!(TokenKind::Section.bold() && !TokenKind::Title.bold());
    }

    #[test]
    fn files_take_the_webviews_registered_languages_by_extension() {
        for (name, lang) in [
            ("main.rs", Some("rust")),
            ("App.TSX", Some("xml")),
            ("Makefile", Some("makefile")),
            ("Cargo.toml", Some("ini")),
            ("script.sh", Some("bash")),
            ("notes.txt", None),
            ("README", None),
            ("archive.tar.gz", None),
            // highlight.js's own aliases (the review found these missing).
            ("Info.plist", Some("xml")),
            ("schema.xsd", Some("xml")),
            ("page.jsp", Some("java")),
            ("build.mak", Some("makefile")),
            ("session.irb", Some("ruby")),
            ("deps.gyp", Some("python")),
            ("run.console", Some("shell")),
            ("", None),
        ] {
            assert_eq!(language_for_file(name), lang, "{name}");
        }
    }

    #[test]
    fn the_preview_languages_syntect_carries_are_highlighted() {
        for (name, code) in [
            ("a.rs", "fn main() {}"),
            ("a.py", "def f(): pass"),
            ("a.ts", "const a = 1"),
            ("a.json", "{\"a\": 1}"),
            ("a.sh", "echo hi"),
            ("a.go", "package main"),
            ("a.c", "int main() {}"),
            ("a.cs", "class A {}"),
            ("a.html", "<p>x</p>"),
            ("a.yml", "a: 1"),
            ("Makefile", "all:\n\techo hi"),
        ] {
            let lang = language_for_file(name).unwrap();
            assert!(highlight(code, Some(lang)).is_some(), "{name} ({lang})");
        }
    }

    #[test]
    fn a_huge_block_tokenises_without_panicking() {
        let code = "let x = 1;\n".repeat(5_000);
        let lines = highlight(&code, Some("rust")).unwrap();
        assert_eq!(lines.len(), 5_001);
    }
}
