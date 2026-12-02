//! `usertheme:` URI scheme: user colour themes served as ordinary stylesheets (#1996).
//!
//! The webview loads `<config>/themes/*.css` the way it loads built-in CSS,
//! through a `<link rel="stylesheet">`, instead of JS fetching every file over
//! IPC and injecting it. A failed one-shot IPC load used to leave a window with
//! only built-in themes until a theme file changed.
//!
//! - `/` is a generated index that `@import`s each theme. Imports keep every
//!   file a separate parsed sheet, so a syntax error in one theme cannot
//!   swallow the rules of the next, as it would in one concatenated sheet.
//!   The request's query string is copied onto each import, so a cache-busting
//!   `?v=` on the index reaches every file.
//! - `/<file>.css` is one theme file, read with the same rules as the listing
//!   (#1595): a file that is not a regular file, is too large, unreadable or
//!   not UTF-8 is a 404 for that file alone.
//!
//! Responses carry `Access-Control-Allow-Origin: *`: the page origin differs
//! from this scheme's, and the frontend reads the sheets' rules to discover
//! theme metadata, which needs a CORS-enabled (`crossorigin`) load.

use std::path::Path;

use percent_encoding::{percent_decode_str, utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use tauri::http::{Request, Response};

use crate::config::{list_user_themes_in, read_user_theme_file};
use crate::error::AppError;

/// Scheme name. The CSP `style-src` in `tauri.conf.json` and the frontend
/// (`src/app.html`, `src/lib/api/user-themes.ts`) name it too.
pub const SCHEME: &str = "usertheme";

/// Characters left unescaped in an import URL: RFC 3986 unreserved.
const FILE_NAME_ESCAPES: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

/// What a request path resolves to.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum UserThemeAsset {
    Index,
    File(String),
}

/// Map a request path to an asset. `None` for anything that is not the index
/// or a single `.css` file name directly in the themes dir: no separators, no
/// dot segments, so a request can never leave that directory.
pub(crate) fn resolve_asset(raw_path: &str) -> Option<UserThemeAsset> {
    let decoded = percent_decode_str(raw_path).decode_utf8().ok()?;
    let name = decoded.strip_prefix('/').unwrap_or(&decoded);
    if name.is_empty() {
        return Some(UserThemeAsset::Index);
    }
    let plain = !name.contains(['/', '\\', '\0'])
        && name != "."
        && name != ".."
        && Path::new(name).extension().and_then(|e| e.to_str()) == Some("css");
    plain.then(|| UserThemeAsset::File(name.to_owned()))
}

/// The index stylesheet for the given theme file names, in their order.
pub(crate) fn index_css(file_names: &[String], query: Option<&str>) -> String {
    let suffix = query
        .filter(|q| !q.is_empty())
        .map(|q| format!("?{q}"))
        .unwrap_or_default();
    let mut css = String::from("/* User colour themes (#1996): one import per file. */\n");
    for name in file_names {
        let encoded = utf8_percent_encode(name, FILE_NAME_ESCAPES);
        css.push_str(&format!("@import url(\"{encoded}{suffix}\");\n"));
    }
    css
}

/// Body for a request, or `None` for a 404.
pub(crate) fn serve(
    themes_dir: &Path,
    raw_path: &str,
    query: Option<&str>,
) -> Result<Option<String>, AppError> {
    match resolve_asset(raw_path) {
        None => Ok(None),
        Some(UserThemeAsset::Index) => {
            let names: Vec<String> = list_user_themes_in(themes_dir)?
                .into_iter()
                .map(|(name, _css)| name)
                .collect();
            Ok(Some(index_css(&names, query)))
        }
        Some(UserThemeAsset::File(name)) => Ok(read_user_theme_file(themes_dir, &name)),
    }
}

/// Answer one `usertheme:` request. Runs off the main thread: the caller
/// hands it to a blocking task because it reads files.
pub fn respond(request: &Request<Vec<u8>>) -> Response<Vec<u8>> {
    let result = crate::config::config_dir().and_then(|dir| {
        serve(
            &dir.join("themes"),
            request.uri().path(),
            request.uri().query(),
        )
    });
    let builder = Response::builder()
        .header("Access-Control-Allow-Origin", "*")
        .header("Cache-Control", "no-store");
    match result {
        Ok(Some(css)) => builder
            .header("Content-Type", "text/css; charset=utf-8")
            .header("X-Content-Type-Options", "nosniff")
            .body(css.into_bytes()),
        Ok(None) => builder.status(404).body(Vec::new()),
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
    fn resolves_index_and_plain_css_names_only() {
        assert_eq!(resolve_asset("/"), Some(UserThemeAsset::Index));
        assert_eq!(resolve_asset(""), Some(UserThemeAsset::Index));
        assert_eq!(
            resolve_asset("/ethereal.css"),
            Some(UserThemeAsset::File("ethereal.css".into()))
        );
        assert_eq!(
            resolve_asset("/my%20theme.css"),
            Some(UserThemeAsset::File("my theme.css".into()))
        );
        for escaping in [
            "/../settings.json",
            "/..%2Fsettings.css",
            "/sub/theme.css",
            "/%2E%2E",
            "/a%5Cb.css",
            "/settings.json",
            "/theme.css%00",
            "/%FF.css",
        ] {
            assert_eq!(resolve_asset(escaping), None, "{escaping}");
        }
    }

    #[test]
    fn index_imports_each_file_in_order_with_the_query() {
        let css = index_css(&["a b.css".into(), "z\"q.css".into()], Some("v=3"));
        let imports: Vec<&str> = css.lines().filter(|l| l.starts_with("@import")).collect();
        assert_eq!(
            imports,
            vec![
                "@import url(\"a%20b.css?v=3\");",
                "@import url(\"z%22q.css?v=3\");"
            ]
        );
        assert!(!index_css(&["a.css".into()], None).contains('?'));
        assert!(!index_css(&["a.css".into()], Some("")).contains('?'));
    }

    #[test]
    fn index_of_a_missing_dir_is_an_empty_stylesheet() {
        let dir = tempfile::tempdir().unwrap();
        let css = serve(&dir.path().join("absent"), "/", None)
            .unwrap()
            .unwrap();
        assert!(!css.contains("@import"));
    }

    #[test]
    fn index_skips_unreadable_files_and_serves_the_rest() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("good.css"), "[data-theme=\"g\"]{}").unwrap();
        fs::write(dir.path().join("bad.css"), [0xff, 0xfe]).unwrap();
        fs::write(dir.path().join("notes.txt"), "x").unwrap();
        let index = serve(dir.path(), "/", None).unwrap().unwrap();
        assert!(index.contains("good.css"));
        assert!(!index.contains("bad.css"));
        assert!(!index.contains("notes.txt"));
        assert_eq!(
            serve(dir.path(), "/good.css", None).unwrap().as_deref(),
            Some("[data-theme=\"g\"]{}")
        );
        assert_eq!(serve(dir.path(), "/bad.css", None).unwrap(), None);
        assert_eq!(serve(dir.path(), "/absent.css", None).unwrap(), None);
    }

    #[test]
    fn a_themes_path_that_is_a_file_is_an_error_not_an_empty_list() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("themes");
        fs::write(&file, "").unwrap();
        assert!(serve(&file, "/", None).is_err());
    }

    #[test]
    fn response_allows_cross_origin_reads_and_is_never_cached() {
        let request = Request::builder()
            .uri("usertheme://localhost/%2E%2E")
            .body(Vec::new())
            .unwrap();
        let response = respond(&request);
        assert_eq!(response.status(), 404);
        assert_eq!(response.headers()["Access-Control-Allow-Origin"], "*");
        assert_eq!(response.headers()["Cache-Control"], "no-store");
    }
}
