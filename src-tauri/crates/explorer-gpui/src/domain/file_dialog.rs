//! What Windows' Open dialog component (`crates/explorer-file-dialog`, which
//! includes this file) and `tauri-explorer --file-dialog` say to each other:
//! one [`Request`] line on stdin, answered on stdout by a [`READY`] line once
//! the picker's window is open and one [`Reply`] line when it closes. The end of
//! stdin means the program no longer waits.

use serde::{Deserialize, Serialize};

pub const FLAG: &str = "--file-dialog";
pub const READY: &str = "ready";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Request {
    /// Empty when the program set none.
    pub title: String,
    pub multiple: bool,
    pub directory: bool,
    pub folder: Option<String>,
    pub filters: Vec<Filter>,
    /// The chosen filter's place in `filters`.
    pub filter: usize,
    /// The window the dialog belongs to (HWND), or 0.
    pub owner: isize,
}

/// A row of the dialog's file type list; no extensions allows every file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Filter {
    pub name: String,
    pub extensions: Vec<String>,
}

/// No paths: cancelled.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reply {
    pub paths: Vec<String>,
    pub filter: usize,
}

impl Filter {
    /// From a Windows pattern list (`*.png;*.jpg`). A pattern that is not a
    /// plain extension allows every file rather than hiding one the program
    /// would take.
    pub fn new(name: String, patterns: &str) -> Self {
        let extensions: Option<Vec<String>> = patterns
            .split(';')
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .map(|p| p.strip_prefix("*.").filter(|e| !e.contains(['*', '?'])))
            .map(|e| e.map(str::to_string))
            .collect();
        Self {
            name,
            extensions: extensions.unwrap_or_default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns_become_extensions_or_allow_everything() {
        let extensions = |p| Filter::new(String::new(), p).extensions;
        assert_eq!(extensions("*.png; *.tar.gz"), ["png", "tar.gz"]);
        for all in ["*.*", "*", "", "*.png;*.*", "report*.txt", "*.do?"] {
            assert!(extensions(all).is_empty(), "{all}");
        }
    }
}
