//! `usertheme:` URI scheme: user colour themes served as one ordinary
//! stylesheet (#1996).
//!
//! The webview loads `<config>/themes/*.css` the way it loads built-in CSS,
//! through a `<link rel="stylesheet">`, instead of JS fetching every file over
//! IPC and injecting it. A failed one-shot IPC load used to leave a window with
//! only built-in themes until a theme file changed.
//!
//! `/` is every theme file, in filename order, under the listing's per-file
//! rules (#1595). It is one sheet, not an `@import` index: the frontend reads
//! the sheet's rules to discover theme metadata, which needs a CORS-enabled
//! load (`crossorigin` + `Access-Control-Allow-Origin`), and WebKit fetches
//! `@import`ed sheets without CORS, so their rules stay unreadable.
//!
//! Concatenation must not let one file break the next, as separate `<style>`
//! elements never could: a file that leaves a block, bracket, string or
//! comment open would swallow the following file's rules. Such a file is
//! skipped with a warning, like an unreadable one.

use std::path::Path;

use tauri::http::{Request, Response};

use crate::config::list_user_themes_in;
use crate::error::AppError;

/// Scheme name. The CSP `style-src` in `tauri.conf.json` and the frontend
/// (`src/app.html`, `src/lib/api/user-themes.ts`) name it too.
pub const SCHEME: &str = "usertheme";

/// Whether `css` closes every block, bracket, string and comment it opens, so
/// text appended after it is parsed on its own.
pub(crate) fn is_self_contained(css: &str) -> bool {
    let mut open = Vec::new();
    let mut chars = css.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                chars.next();
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                let mut previous = '\0';
                let closed = chars.by_ref().any(|d| {
                    let end = previous == '*' && d == '/';
                    previous = d;
                    end
                });
                if !closed {
                    return false;
                }
            }
            '"' | '\'' => loop {
                match chars.next() {
                    None => return false,
                    Some('\\') => {
                        chars.next();
                    }
                    // An unescaped newline ends a (bad) string: CSS strings
                    // cannot span lines.
                    Some(d) if d == c || d == '\n' => break,
                    Some(_) => {}
                }
            },
            '{' => open.push('}'),
            '(' => open.push(')'),
            '[' => open.push(']'),
            '}' | ')' | ']' if open.pop() != Some(c) => return false,
            _ => {}
        }
    }
    open.is_empty()
}

/// The stylesheet for the theme files in `themes_dir`.
pub(crate) fn user_themes_css(themes_dir: &Path) -> Result<String, AppError> {
    let mut css = String::from("/* User colour themes (#1996). */\n");
    for (name, text) in list_user_themes_in(themes_dir)? {
        if !is_self_contained(&text) {
            log::warn!(
                "Skipping theme '{name}': it leaves a block, bracket, string or comment open"
            );
            continue;
        }
        // A file name cannot contain `/`, so it cannot close this comment.
        css.push_str(&format!("\n/* {name} */\n"));
        css.push_str(&text);
        css.push('\n');
    }
    Ok(css)
}

/// Answer one `usertheme:` request. Runs off the main thread: the caller
/// hands it to a blocking task because it reads files.
pub fn respond(request: &Request<Vec<u8>>) -> Response<Vec<u8>> {
    let builder = Response::builder()
        // The page's origin differs from this scheme's; discovery reads the
        // sheet's rules, which a CORS-enabled load exposes only with this.
        .header("Access-Control-Allow-Origin", "*")
        .header("Cache-Control", "no-store");
    let result = match request.uri().path() {
        "" | "/" => {
            crate::config::config_dir().and_then(|dir| user_themes_css(&dir.join("themes")))
        }
        _ => {
            return builder
                .status(404)
                .body(Vec::new())
                .expect("valid response")
        }
    };
    match result {
        Ok(css) => builder
            .header("Content-Type", "text/css; charset=utf-8")
            .header("X-Content-Type-Options", "nosniff")
            .body(css.into_bytes()),
        Err(error) => {
            log::warn!("User themes could not be listed: {error}");
            builder.status(500).body(Vec::new())
        }
    }
    .expect("valid user theme response")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn well_formed_css_is_self_contained() {
        for css in [
            "",
            "[data-theme=\"a\"] { --x: url(\"a)b\"); --y: 'q}'; }",
            "/* { */ a { b: c }",
            "a { content: \"\\\"{\"; }",
            "a { --e: \\{; }",
            "@media (x) { a { b: calc((1px + 2px) * 2) } }",
            "a { content: \"bad\n; }",
        ] {
            assert!(is_self_contained(css), "{css}");
        }
    }

    #[test]
    fn css_leaving_anything_open_is_not_self_contained() {
        for css in [
            "a { b: c",
            "a { b: c }}",
            "a { b: calc(1px }",
            "a[x { }",
            "a { } /* open",
            "a { } /*/",
            "a { content: \"open",
            "a { b: c ) }",
        ] {
            assert!(!is_self_contained(css), "{css}");
        }
    }

    #[test]
    fn a_broken_theme_is_skipped_and_cannot_swallow_the_next() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("a-broken.css"),
            "[data-theme=\"x\"] { --a: b;",
        )
        .unwrap();
        fs::write(
            dir.path().join("b-good.css"),
            "[data-theme=\"g\"] { --a: b; }",
        )
        .unwrap();
        let css = user_themes_css(dir.path()).unwrap();
        assert!(!css.contains("data-theme=\"x\""));
        assert!(css.contains("[data-theme=\"g\"] { --a: b; }"));
        assert!(is_self_contained(&css));
    }

    #[test]
    fn themes_are_concatenated_in_filename_order_with_the_listing_rules() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("b.css"), "b{}").unwrap();
        fs::write(dir.path().join("a.css"), "a{}").unwrap();
        fs::write(dir.path().join("bad.css"), [0xff, 0xfe]).unwrap();
        fs::write(dir.path().join("notes.txt"), "n{}").unwrap();
        let css = user_themes_css(dir.path()).unwrap();
        let a = css.find("a{}").unwrap();
        let b = css.find("b{}").unwrap();
        assert!(a < b);
        assert!(!css.contains("n{}"));
    }

    #[test]
    fn a_missing_themes_dir_is_an_empty_stylesheet() {
        let dir = tempfile::tempdir().unwrap();
        let css = user_themes_css(&dir.path().join("absent")).unwrap();
        assert!(!css.contains('{'));
    }

    #[test]
    fn a_themes_path_that_is_a_file_is_an_error_not_an_empty_list() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("themes");
        fs::write(&file, "").unwrap();
        assert!(user_themes_css(&file).is_err());
    }

    #[test]
    fn only_the_root_is_served_and_responses_are_cors_readable_and_uncached() {
        for uri in [
            "usertheme://localhost/ethereal.css",
            "usertheme://localhost/../settings.json",
        ] {
            let request = Request::builder().uri(uri).body(Vec::new()).unwrap();
            let response = respond(&request);
            assert_eq!(response.status(), 404, "{uri}");
            assert_eq!(response.headers()["Access-Control-Allow-Origin"], "*");
            assert_eq!(response.headers()["Cache-Control"], "no-store");
        }
    }
}
