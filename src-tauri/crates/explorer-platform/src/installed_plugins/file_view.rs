//! Plugin file views (UI protocol 3, ADR 0035): a folder shown as its own
//! listing with some files gathered into *groups*, each of which opens into
//! tiles joined by "made from" connectors.
//!
//! The backend says what belongs together, what is open and what each tile
//! says. The host lays the tiles out, draws them, and owns selection, keys,
//! menus, dragging, Preview and scrolling. No coordinates cross this
//! boundary.
//!
//! The host calls `fileView.open`, `fileView.event` and `fileView.close`. All
//! content arrives as `plugin:file-view-update` events, so replies and pushes
//! cannot overtake each other, and a large folder can come in several frames:
//! the host applies the parts together once `more` is false.

use super::ui_protocol::{check_id, check_label, check_text, invalid, validate_effects, UiEffect};
use crate::error::AppError;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub const OPEN: &str = "fileView.open";
pub const EVENT: &str = "fileView.event";
pub const CLOSE: &str = "fileView.close";
pub const UPDATE: &str = "plugin:file-view-update";

pub const MAX_GROUPS: usize = 50_000;
pub const MAX_ITEMS: usize = 5_000;
pub const MAX_MEMBERS: usize = 50_000;
pub const MAX_PARENTS: usize = 64;
pub const MAX_REFERENCES: usize = 64;
pub const MAX_ACTIONS: usize = 6;
pub const MAX_DETAILS: usize = 8;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FileViewOpen {
    pub surface_id: String,
    pub session_id: String,
    pub directory: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FileViewEventRequest {
    pub session_id: String,
    pub event: FileViewEvent,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum FileViewEvent {
    /// Opens or closes a group.
    OpenGroup { group: String, open: bool },
    /// Shows everything made from an item or reference; hides nothing.
    Expand { group: String, item: String },
    /// Flips an item or reference: shows or hides what was made from it.
    Toggle { group: String, item: String },
    /// Files of the folder were selected elsewhere: open what hides them.
    Reveal { paths: Vec<String> },
    /// One of an item's actions. `target` is the file the user chose, after
    /// a `pickSaveFile` effect.
    Act {
        group: String,
        item: String,
        action: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        target: Option<String>,
    },
    /// The folder's listing changed.
    Refresh,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FileViewReply {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<UiEffect>,
}

impl FileViewReply {
    pub fn validate(&self) -> Result<(), AppError> {
        validate_effects(&self.effects)
    }
}

/// One frame of a change to a view.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FileViewUpdate {
    pub session_id: String,
    /// Forget every group first.
    #[serde(default)]
    pub reset: bool,
    /// New and changed groups, whole.
    #[serde(default)]
    pub groups: Vec<FileGroup>,
    /// More of a group of this change, sent in an earlier frame or this one,
    /// that did not fit in its frame.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<FileGroupPart>,
    #[serde(default)]
    pub removed: Vec<String>,
    /// Further frames of this change follow.
    #[serde(default)]
    pub more: bool,
    /// The folder could not be read; the view keeps what it shows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Members and items to add to a group.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FileGroupPart {
    pub id: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub members: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<FileItem>,
}

/// Files shown as one tile in the listing. A closed group has no items.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FileGroup {
    /// Also the id of its first item, the cover.
    pub id: String,
    pub title: String,
    /// The cover's file. Listed, the group takes its place in the listing;
    /// otherwise groups follow the listing by `order`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default)]
    pub order: i64,
    /// Whether the cover's file is there, and its version.
    #[serde(default)]
    pub available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<FileVersion>,
    /// Listed files the group stands for, besides the cover's.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub members: Vec<String>,
    pub count: usize,
    #[serde(default)]
    pub open: bool,
    #[serde(default)]
    pub busy: bool,
    #[serde(default)]
    pub unsaved: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<FileItem>,
}

#[derive(Clone, Debug, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PlaceKind {
    Subfolder,
    Outside,
}

/// Where a file outside the folder is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Place {
    pub kind: PlaceKind,
    pub location: String,
}

/// A file's version, so a picture made of it is made again when it changes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FileVersion {
    /// Milliseconds since 1970.
    pub modified: i64,
    pub size: u64,
}

/// A tile of an open group.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FileItem {
    pub id: String,
    pub title: String,
    /// The file it shows; without one it is a placeholder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Whether the file is there as shown, so it can be selected and opened.
    #[serde(default)]
    pub available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<FileVersion>,
    /// Items of the same group this one was made from.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parents: Vec<String>,
    /// `true` when open; absent when toggling would change nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expanded: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<Place>,
    /// A line under the tile, such as "3 edits".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    #[serde(default)]
    pub busy: bool,
    #[serde(default)]
    pub unsaved: bool,
    #[serde(default)]
    pub discarded: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub details: Vec<String>,
    /// Files elsewhere it was also made from, drawn as small pictures on it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub references: Vec<FileReference>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<FileAction>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FileReference {
    pub id: String,
    pub path: String,
    pub title: String,
    pub place: PlaceKind,
    #[serde(default)]
    pub available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<FileVersion>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FileAction {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub danger: bool,
}

fn check_path(path: &str) -> Result<(), AppError> {
    if path.is_empty() || path.contains('\0') {
        return Err(invalid("Invalid file view path"));
    }
    check_text(path, "file view path")
}

fn at_most(count: usize, limit: usize, what: &str) -> Result<(), AppError> {
    if count > limit {
        return Err(invalid(format!("File view exceeds {what} limit")));
    }
    Ok(())
}

impl FileViewUpdate {
    /// Checks the frame by itself; a group whole is `FileGroup::check_whole`'s.
    pub fn validate(&self) -> Result<(), AppError> {
        check_id(&self.session_id, "session")?;
        at_most(self.groups.len(), MAX_GROUPS, "group")?;
        at_most(self.removed.len(), MAX_GROUPS, "group")?;
        if let Some(error) = &self.error {
            check_text(error, "file view error")?;
        }
        let mut ids = HashSet::new();
        for group in &self.groups {
            group.validate()?;
            if !ids.insert(group.id.as_str()) {
                return Err(invalid("File view repeats a group"));
            }
        }
        at_most(self.parts.len(), MAX_GROUPS, "group")?;
        for part in &self.parts {
            check_id(&part.id, "file group")?;
            check_contents(&part.members, &part.items)?;
        }
        self.removed
            .iter()
            .try_for_each(|id| check_id(id, "file group"))
    }
}

impl FileGroup {
    fn validate(&self) -> Result<(), AppError> {
        check_id(&self.id, "file group")?;
        check_label(&self.title, "file group title")?;
        self.path.as_deref().map_or(Ok(()), check_path)?;
        check_contents(&self.members, &self.items)
    }

    /// Checks a group with all its parts: its items name each other.
    pub fn check_whole(&self) -> Result<(), AppError> {
        at_most(self.members.len(), MAX_MEMBERS, "member")?;
        at_most(self.items.len(), MAX_ITEMS, "item")?;
        if self.open != !self.items.is_empty() {
            return Err(invalid("Only an open file group has items"));
        }
        if self.items.first().is_some_and(|cover| cover.id != self.id) {
            return Err(invalid("A file group starts with its cover"));
        }
        let ids: HashSet<&str> = self.items.iter().map(|i| i.id.as_str()).collect();
        if ids.len() != self.items.len() {
            return Err(invalid("File group repeats an item"));
        }
        for item in &self.items {
            if !item.parents.iter().all(|p| ids.contains(p.as_str())) {
                return Err(invalid("File item was made from an unknown item"));
            }
        }
        Ok(())
    }
}

fn check_contents(members: &[String], items: &[FileItem]) -> Result<(), AppError> {
    at_most(members.len(), MAX_MEMBERS, "member")?;
    at_most(items.len(), MAX_ITEMS, "item")?;
    members.iter().try_for_each(|p| check_path(p))?;
    items.iter().try_for_each(FileItem::validate)
}

impl FileItem {
    fn validate(&self) -> Result<(), AppError> {
        check_id(&self.id, "file item")?;
        check_label(&self.title, "file item title")?;
        self.path.as_deref().map_or(Ok(()), check_path)?;
        if self.available && self.path.is_none() {
            return Err(invalid("An available file item needs a path"));
        }
        at_most(self.parents.len(), MAX_PARENTS, "parent")?;
        at_most(self.references.len(), MAX_REFERENCES, "reference")?;
        at_most(self.actions.len(), MAX_ACTIONS, "action")?;
        at_most(self.details.len(), MAX_DETAILS, "detail")?;
        for text in [&self.status, &self.hint].into_iter().flatten() {
            check_label(text, "file item text")?;
        }
        if let Some(place) = &self.place {
            check_text(&place.location, "file item location")?;
        }
        if let Some(text) = &self.description {
            check_text(text, "file item description")?;
        }
        for text in &self.details {
            check_text(text, "file item detail")?;
        }
        for reference in &self.references {
            check_id(&reference.id, "file reference")?;
            check_label(&reference.title, "file reference title")?;
            check_path(&reference.path)?;
        }
        for action in &self.actions {
            check_id(&action.id, "file action")?;
            check_label(&action.label, "file action label")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn update(group: Value) -> Result<FileViewUpdate, String> {
        let update: FileViewUpdate =
            serde_json::from_value(json!({ "sessionId": "s", "groups": [group] }))
                .map_err(|e| e.to_string())?;
        update.validate().map_err(|e| e.to_string())?;
        for group in &update.groups {
            group.check_whole().map_err(|e| e.to_string())?;
        }
        Ok(update)
    }

    #[test]
    fn a_closed_and_an_open_group_are_accepted() {
        update(
            json!({ "id": "a", "title": "a.png", "path": "/p/a.png", "count": 2,
            "members": ["/p/b.png"] }),
        )
        .unwrap();
        let open = update(json!({ "id": "a", "title": "a.png", "count": 2, "open": true, "items": [
            { "id": "a", "title": "a.png", "path": "/p/a.png", "available": true, "expanded": true },
            { "id": "b", "title": "Warmer light", "parents": ["a"], "busy": true,
              "place": { "kind": "outside", "location": "/q" },
              "references": [{ "id": "r", "path": "/q/r.png", "title": "r.png", "place": "outside" }],
              "actions": [{ "id": "save", "label": "Save" }] }
        ] }))
        .unwrap();
        assert_eq!(open.groups[0].items[1].parents, ["a"]);
    }

    #[test]
    fn malformed_groups_are_refused() {
        let item = |id: &str| json!({ "id": id, "title": "t" });
        for bad in [
            json!({ "id": "", "title": "t", "count": 0 }),
            json!({ "id": "a", "title": " ", "count": 0 }),
            json!({ "id": "a", "title": "t", "count": 0, "path": "" }),
            json!({ "id": "a", "title": "t", "count": 0, "path": "/a\u{0}b" }),
            json!({ "id": "a", "title": "t", "count": 0, "open": true }),
            json!({ "id": "a", "title": "t", "count": 1, "items": [item("a")] }),
            json!({ "id": "a", "title": "t", "count": 1, "open": true, "items": [item("b")] }),
            json!({ "id": "a", "title": "t", "count": 2, "open": true, "items": [item("a"), item("a")] }),
            json!({ "id": "a", "title": "t", "count": 1, "open": true,
                "items": [{ "id": "a", "title": "t", "parents": ["gone"] }] }),
            json!({ "id": "a", "title": "t", "count": 1, "open": true,
                "items": [{ "id": "a", "title": "t", "available": true }] }),
            json!({ "id": "a", "title": "t", "count": 0, "x": 4 }),
        ] {
            assert!(update(bad.clone()).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_group_cannot_exceed_its_item_limit() {
        let items: Vec<Value> = (0..=MAX_ITEMS)
            .map(|i| json!({ "id": i.to_string(), "title": "t" }))
            .collect();
        assert!(update(
            json!({ "id": "0", "title": "t", "count": 1, "open": true, "items": items })
        )
        .is_err());
    }
}
