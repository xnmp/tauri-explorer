//! A package's Details columns: what the manifest declares and what their
//! method answers.

use serde::{Deserialize, Serialize};

/// A Details column for files with some extensions, offered while the folder
/// lists one. Its cells come from `method`, which is called with
/// [`DetailCellsParams`] for the rows on screen and answers
/// [`DetailCellsReply`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DetailColumnDecl {
    pub id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f32>,
    /// Lower case, without the dot.
    pub extensions: Vec<String>,
    pub method: String,
    /// Version 6: its header sorts the folder, which asks for the cells of
    /// every one of its files.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sortable: bool,
    /// Version 6: its cells carry `lengthSeconds`, so they are asked for also
    /// while the Length column shows.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub supplies_length: bool,
}

/// What a column's method is asked. `column` lets one method serve several.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetailCellsParams {
    pub column: String,
    pub directory: String,
    pub paths: Vec<String>,
}

/// Its answer, by path; a path left out has an empty cell.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DetailCellsReply {
    pub cells: std::collections::HashMap<String, DetailCell>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DetailCell {
    #[serde(default)]
    pub text: String,
    /// Version 6: what the file sorts by; without one, its text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort_key: Option<SortValue>,
    /// Version 6: how long it plays, for the Length column.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length_seconds: Option<f64>,
}

/// A number, or text compared without regard to case.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SortValue {
    Number(f64),
    Text(String),
}
