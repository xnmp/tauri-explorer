//! SDK v4 declarative plugin UI & contribution protocol.
//!
//! Strict dependency inversion: the host defines these abstract contribution,
//! session, UI-node, and side-effect contracts; external plugin backends
//! implement them over the existing JSON-RPC stdio broker without the host
//! knowing any plugin's identity, domain model, or internal RPC methods.
//!
//! Pure data and validation only — no UI toolkit types live here.

use crate::error::AppError;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Current host-rendered declarative UI protocol version. Version 2 added
/// fixed view heights, header actions, composer toolbars, compact fields,
/// grouped and searchable selects, menus and thumbnail drop zones. Version 3
/// added file views (`file_view`), choosing where to save a file, reorderable
/// drop zones, an image editor tool's own form and right-click menus on
/// compact selects. Version 4 added opening a folder and a method run once at
/// startup. Version 5 added Details columns and file icons. Version 6 let those
/// columns be sorted by and fill in Length. Every addition is optional, so
/// older packages still run.
pub const UI_PROTOCOL_VERSION: u32 = 6;

/// Whether this host renders a package written for UI protocol `version`.
pub fn supports_ui_protocol(version: u32) -> bool {
    (1..=UI_PROTOCOL_VERSION).contains(&version)
}

/// Structural bounds enforced on every plugin-supplied UI tree so a buggy or
/// hostile backend cannot exhaust host memory or stack depth.
pub const MAX_TREE_DEPTH: usize = 16;
pub const MAX_TREE_NODES: usize = 512;
pub const MAX_EFFECTS: usize = 16;
pub const MAX_JOB_STARTS: usize = 10;
pub const MAX_BANNERS: usize = 8;
pub const MAX_OPTIONS: usize = 1_024;
pub const MAX_LIST_ITEMS: usize = 256;
pub const MAX_KEY_VALUES: usize = 64;
pub const MAX_PREVIEW_PARAGRAPHS: usize = 16;
pub const MAX_PREVIEW_ROWS: usize = 64;
pub const MAX_PREVIEW_ACTIONS: usize = 8;
pub const MAX_PREVIEW_FILES: usize = 16;
pub const MAX_TEXT_BYTES: usize = 16 * 1024;
pub const MAX_LABEL_BYTES: usize = 256;
pub const MAX_ID_BYTES: usize = 128;
pub const MAX_ICON_SVG_BYTES: usize = 16 * 1024;

// ---------------------------------------------------------------------------
// Manifest contribution declarations (static, zero cold-start spawning)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Contributes {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub commands: Vec<CommandDecl>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub context_menu: Vec<ContextMenuDecl>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub settings_sections: Vec<SettingsSectionDecl>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dialogs: Vec<DialogDecl>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub preview_info: Vec<PreviewInfoDecl>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub image_editor_tools: Vec<ImageEditorToolDecl>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub file_views: Vec<FileViewDecl>,
    /// Version 5.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub detail_columns: Vec<DetailColumnDecl>,
    /// Version 5.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub file_icons: Vec<FileIconDecl>,
    /// A method the host calls once, when the app starts, for work the user
    /// asked to have done then. Its reply's effects are not carried out: no
    /// window asked for them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub startup_method: Option<String>,
}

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

/// Artwork for files with some extensions, over any icon pack's, and the
/// text of their Type column.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FileIconDecl {
    pub id: String,
    /// Lower case, without the dot.
    pub extensions: Vec<String>,
    /// One `<svg>` element, at most 16 KiB.
    pub svg: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub type_name: Option<String>,
}

#[derive(Clone, Debug, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EntryKind {
    File,
    Directory,
}

/// Host-evaluated predicate on the active file selection.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SelectionPredicate {
    #[serde(default)]
    pub min_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_count: Option<usize>,
    /// Empty means either files or directories qualify.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kinds: Vec<EntryKind>,
    /// Lowercase file extensions without leading dot; empty means any file.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extensions: Vec<String>,
    /// When true, virtual paths containing `"://"` are rejected.
    #[serde(default)]
    pub local_only: bool,
}

impl SelectionPredicate {
    /// Evaluates the predicate against `(path, is_dir)` entries.
    pub fn matches(&self, selection: &[(String, bool)]) -> bool {
        if selection.len() < self.min_count {
            return false;
        }
        if let Some(max) = self.max_count {
            if selection.len() > max {
                return false;
            }
        }
        for (path, is_dir) in selection {
            if self.local_only && path.contains("://") {
                return false;
            }
            if !self.kinds.is_empty() {
                let kind = if *is_dir {
                    EntryKind::Directory
                } else {
                    EntryKind::File
                };
                if !self.kinds.contains(&kind) {
                    return false;
                }
            }
            if !self.extensions.is_empty() {
                if *is_dir {
                    return false;
                }
                let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
                let Some((_, ext)) = name.rsplit_once('.') else {
                    return false;
                };
                if !self
                    .extensions
                    .iter()
                    .any(|allowed| allowed.eq_ignore_ascii_case(ext))
                {
                    return false;
                }
            }
        }
        true
    }
}

#[derive(Clone, Debug, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MenuGroupDecl {
    Ai,
    #[default]
    Plugin,
}

#[derive(Clone, Debug, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DialogScope {
    #[default]
    Window,
    Pane,
}

/// Declarative action executed by the host when a command, context-menu item,
/// or settings action is triggered.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum CommandAction {
    /// Open a declared dialog by its globally unique `dialog_id` (may be owned
    /// by another enabled SDK v4 package for cross-plugin delegation).
    OpenDialog {
        #[serde(rename = "dialogId")]
        dialog_id: String,
        #[serde(default)]
        params: Value,
    },
    /// Call a JSON-RPC method on this package's backend with the current host
    /// context; the reply may contain [`UiEffect`]s.
    Invoke {
        method: String,
        #[serde(default)]
        params: Value,
    },
    /// Toggle a contributed file view in the active pane.
    ToggleFileView {
        #[serde(rename = "viewId")]
        view_id: String,
    },
    /// Show or hide a contributed lineage in the active pane.
    ToggleEntryLineage {
        #[serde(rename = "lineageId")]
        lineage_id: String,
    },
    /// Open the host Settings dialog, optionally focusing a section id.
    OpenSettings {
        #[serde(default)]
        section: Option<String>,
    },
    /// Open the host's native Image Editor with a contributed tool.
    OpenImageEditor {
        #[serde(rename = "toolId")]
        tool_id: String,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CommandDecl {
    pub id: String,
    pub label: String,
    #[serde(default = "default_category")]
    pub category: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keywords: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shortcut: Option<String>,
    #[serde(default)]
    pub hidden: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<SelectionPredicate>,
    pub action: CommandAction,
}

fn default_category() -> String {
    "Plugins".into()
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ContextMenuDecl {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub group: MenuGroupDecl,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon_svg: Option<String>,
    #[serde(default)]
    pub when: SelectionPredicate,
    /// The command that does the same: its shortcut shows on the item.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    pub action: CommandAction,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SettingsSectionDecl {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<SettingsActionDecl>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SettingsActionDecl {
    pub id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub action: CommandAction,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DialogDecl {
    pub id: String,
    pub title: String,
    pub surface_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f32>,
    #[serde(default)]
    pub scope: DialogScope,
}

#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PreviewPredicate {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kinds: Vec<EntryKind>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extensions: Vec<String>,
}

impl PreviewPredicate {
    pub fn matches(&self, path: &str, is_dir: bool) -> bool {
        if !self.kinds.is_empty() {
            let kind = if is_dir {
                EntryKind::Directory
            } else {
                EntryKind::File
            };
            if !self.kinds.contains(&kind) {
                return false;
            }
        }
        if !self.extensions.is_empty() {
            if is_dir {
                return false;
            }
            let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
            let Some((_, ext)) = name.rsplit_once('.') else {
                return false;
            };
            if !self
                .extensions
                .iter()
                .any(|allowed| allowed.eq_ignore_ascii_case(ext))
            {
                return false;
            }
        }
        true
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PreviewInfoDecl {
    pub id: String,
    #[serde(default)]
    pub when: PreviewPredicate,
    pub method: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ImageEditorToolDecl {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub formats: Vec<String>,
    pub surface_id: String,
}

impl ImageEditorToolDecl {
    /// Returns true when the tool supports `format` (case-insensitive, e.g. `"PNG"`, `"JPEG"`, `"WebP"`).
    /// An empty `formats` list matches any image format.
    pub fn matches_format(&self, format: &str) -> bool {
        self.formats.is_empty()
            || self
                .formats
                .iter()
                .any(|allowed| allowed.eq_ignore_ascii_case(format))
    }
}

/// Dynamic preview-info section returned by a package's declared
/// `contributes.previewInfo[].method`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PreviewInfoRow {
    pub label: String,
    pub value: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PreviewInfoAction {
    pub id: String,
    pub label: String,
    pub action: CommandAction,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PreviewInfoReply {
    pub heading: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paragraphs: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rows: Vec<PreviewInfoRow>,
    /// Heading of `files`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files_label: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<PreviewInfoFile>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<PreviewInfoAction>,
}

/// A file the section is about: drawn with its picture, and shown in its
/// folder when clicked. One without a path is not there any more.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PreviewInfoFile {
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Shown while the pointer rests on it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

impl PreviewInfoReply {
    pub fn validate(&self) -> Result<(), AppError> {
        check_label(&self.heading, "preview info heading")?;
        if self.paragraphs.len() > MAX_PREVIEW_PARAGRAPHS {
            return Err(invalid("Preview info exceeds paragraph limit"));
        }
        for p in &self.paragraphs {
            check_text(p, "preview info paragraph")?;
        }
        if self.rows.len() > MAX_PREVIEW_ROWS {
            return Err(invalid("Preview info exceeds row limit"));
        }
        for row in &self.rows {
            check_label(&row.label, "preview info row label")?;
            check_text(&row.value, "preview info row value")?;
        }
        if let Some(label) = &self.files_label {
            check_label(label, "preview info files label")?;
        }
        if self.files.len() > MAX_PREVIEW_FILES {
            return Err(invalid("Preview info exceeds file limit"));
        }
        for file in &self.files {
            check_label(&file.label, "preview info file label")?;
            for text in [&file.path, &file.detail, &file.description]
                .into_iter()
                .flatten()
            {
                check_text(text, "preview info file")?;
            }
        }
        if self.actions.len() > MAX_PREVIEW_ACTIONS {
            return Err(invalid("Preview info exceeds action limit"));
        }
        for act in &self.actions {
            check_id(&act.id, "preview info action")?;
            check_label(&act.label, "preview info action label")?;
            check_action(&act.action)?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FileViewDecl {
    pub id: String,
    pub title: String,
    pub surface_id: String,
}

// ---------------------------------------------------------------------------
// Interactive UI session protocol (Host <-> Plugin Backend over JSON-RPC)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SelectedEntry {
    pub path: String,
    pub name: String,
    pub kind: EntryKind,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ImageEditorContext {
    pub source_path: String,
    pub format: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UiContext {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub directory: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub selection: Vec<SelectedEntry>,
    /// The entries picked in every pane of the tab, in the order they were
    /// picked, the selection's among them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub picks: Vec<SelectedEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_editor: Option<ImageEditorContext>,
    #[serde(default)]
    pub params: Value,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UiOpenRequest {
    pub surface_id: String,
    pub session_id: String,
    #[serde(default)]
    pub context: UiContext,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum UiEvent {
    Action {
        id: String,
        #[serde(default)]
        value: Value,
    },
    Change {
        id: String,
        value: Value,
    },
    Submit {
        id: String,
        value: Value,
    },
    Select {
        id: String,
        #[serde(rename = "itemId")]
        item_id: String,
    },
    DropFiles {
        id: String,
        paths: Vec<String>,
    },
    RemoveFile {
        id: String,
        path: String,
    },
    /// The files of a `reorderable` drop zone in their new order.
    ReorderFiles {
        id: String,
        paths: Vec<String>,
    },
    CloseRequest,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UiEventRequest {
    pub session_id: String,
    pub event: UiEvent,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UiCloseRequest {
    pub session_id: String,
}

/// Reply returned by `ui.open` and `ui.event`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UiReply {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<UiView>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<UiEffect>,
}

/// Async push notification emitted by a backend as `"plugin:ui-update"`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UiPushUpdate {
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<UiView>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<UiEffect>,
}

#[derive(Clone, Debug, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Tone {
    #[default]
    Default,
    Secondary,
    Muted,
    Accent,
    Info,
    Caution,
    Critical,
}

#[derive(Clone, Debug, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ButtonVariant {
    #[default]
    Secondary,
    Primary,
    Ghost,
    Danger,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Badge {
    pub label: String,
    #[serde(default)]
    pub tone: Tone,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ButtonNode {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub variant: ButtonVariant,
    #[serde(default)]
    pub busy: bool,
    #[serde(default)]
    pub disabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BannerNode {
    pub tone: Tone,
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<ButtonNode>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KeyValueRow {
    pub label: String,
    pub value: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ListItem {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub badge: Option<Badge>,
    #[serde(default)]
    pub selected: bool,
    #[serde(default)]
    pub disabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SelectOption {
    pub value: String,
    pub label: String,
    /// Heading the option is listed under; options of one group are adjacent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// Secondary text at the option's right.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FooterNode {
    /// Fields drawn before the status text.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub leading: Vec<UiNode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(default)]
    pub dirty: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<ButtonNode>,
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UiView {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f32>,
    /// A fixed card height: the body scrolls inside it, so the dialog keeps
    /// its size whatever the body holds. `None` fits the body.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f32>,
    /// Quiet buttons beside the close button.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub header_actions: Vec<ButtonNode>,
    #[serde(default)]
    pub busy: bool,
    #[serde(default = "default_true")]
    pub can_close: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub banners: Vec<BannerNode>,
    pub body: UiNode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub footer: Option<FooterNode>,
}

/// Host-rendered declarative UI node tree (Layer 1: forms, lists, split panes,
/// inspectors, drop zones).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum UiNode {
    Column {
        #[serde(default)]
        gap: Option<f32>,
        #[serde(default)]
        children: Vec<UiNode>,
    },
    Row {
        #[serde(default)]
        gap: Option<f32>,
        #[serde(default)]
        wrap: bool,
        #[serde(default, rename = "justifyBetween")]
        justify_between: bool,
        #[serde(default)]
        children: Vec<UiNode>,
    },
    SplitPane {
        #[serde(default, rename = "leftWidth")]
        left_width: Option<f32>,
        left: Box<UiNode>,
        /// Kept at the left pane's bottom edge while the rest scrolls.
        #[serde(default, rename = "leftFooter")]
        left_footer: Option<Box<UiNode>>,
        right: Box<UiNode>,
    },
    Card {
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        description: Option<String>,
        #[serde(default)]
        children: Vec<UiNode>,
    },
    Divider,
    EmptyState {
        title: String,
        #[serde(default)]
        body: Option<String>,
    },
    Heading {
        text: String,
        #[serde(default)]
        subtitle: Option<String>,
        #[serde(default)]
        badge: Option<Badge>,
        #[serde(default)]
        trailing: Vec<UiNode>,
    },
    Text {
        text: String,
        #[serde(default)]
        tone: Tone,
    },
    Badge(Badge),
    Banner(BannerNode),
    KeyValueList {
        rows: Vec<KeyValueRow>,
    },
    Spinner {
        #[serde(default)]
        label: Option<String>,
    },
    List {
        id: String,
        items: Vec<ListItem>,
        #[serde(default, rename = "emptyText")]
        empty_text: Option<String>,
    },
    TextInput {
        id: String,
        label: String,
        #[serde(default)]
        value: String,
        #[serde(default)]
        placeholder: Option<String>,
        #[serde(default)]
        help: Option<String>,
        #[serde(default)]
        error: Option<String>,
        #[serde(default)]
        masked: bool,
        /// Write-only secret input: host clears the field immediately after
        /// submitting `UiEvent::Submit` and never expects `value` echoed back.
        #[serde(default, rename = "writeOnly")]
        write_only: bool,
        #[serde(default, rename = "submitLabel")]
        submit_label: Option<String>,
        #[serde(default, rename = "secondaryAction")]
        secondary_action: Option<ButtonNode>,
        #[serde(default)]
        disabled: bool,
        #[serde(default)]
        multiline: bool,
        /// One line: the label sits beside a short field. Several lines: the
        /// label is not drawn.
        #[serde(default)]
        compact: bool,
        /// Takes the keyboard when the dialog first shows this field.
        #[serde(default)]
        autofocus: bool,
        /// Controls inside a multi-line field's frame, under the text.
        #[serde(default)]
        toolbar: Vec<UiNode>,
    },
    Select {
        id: String,
        label: String,
        value: String,
        options: Vec<SelectOption>,
        #[serde(default)]
        help: Option<String>,
        #[serde(default)]
        disabled: bool,
        /// A chip as wide as its text, with no label drawn.
        #[serde(default)]
        compact: bool,
        /// Offers a field that filters the options.
        #[serde(default)]
        searchable: bool,
        /// A last row that sends an action instead of choosing an option.
        #[serde(default)]
        action: Option<ButtonNode>,
        /// What a right-click on a compact select offers; choosing sends
        /// `UiEvent::Action` with this id and the option's value.
        #[serde(default, rename = "contextMenu")]
        context_menu: Vec<SelectOption>,
    },
    /// A button that lists options; choosing one sends `UiEvent::Action` with
    /// this id and the option's value.
    Menu {
        id: String,
        label: String,
        options: Vec<SelectOption>,
        #[serde(default)]
        disabled: bool,
    },
    Toggle {
        id: String,
        label: String,
        checked: bool,
        #[serde(default)]
        description: Option<String>,
        #[serde(default)]
        disabled: bool,
    },
    NumberInput {
        id: String,
        label: String,
        value: f64,
        min: f64,
        max: f64,
        step: f64,
        #[serde(default)]
        help: Option<String>,
        #[serde(default)]
        disabled: bool,
    },
    Button(ButtonNode),
    FileDropZone {
        id: String,
        label: String,
        #[serde(default)]
        hint: Option<String>,
        #[serde(default)]
        paths: Vec<String>,
        #[serde(default, rename = "acceptExtensions")]
        accept_extensions: Vec<String>,
        #[serde(default, rename = "maxFiles")]
        max_files: Option<usize>,
        #[serde(default)]
        disabled: bool,
        /// Shows the files as image tiles.
        #[serde(default)]
        thumbnails: bool,
        /// The files can be dragged into another order.
        #[serde(default)]
        reorderable: bool,
    },
}

/// Host-executed side effects requested by a plugin backend.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum UiEffect {
    Close,
    Toast {
        #[serde(default)]
        tone: Tone,
        message: String,
    },
    OpenDialog {
        #[serde(rename = "dialogId")]
        dialog_id: String,
        #[serde(default)]
        params: Value,
    },
    OpenSettings {
        #[serde(default)]
        section: Option<String>,
    },
    RevealFile {
        path: String,
    },
    /// Open the folder at `path` in the active pane (version 4). A path that
    /// is not a folder is reported and leaves the pane where it was.
    OpenFolder {
        path: String,
    },
    OpenImageEditor {
        path: String,
        #[serde(rename = "toolId")]
        tool_id: String,
    },
    RefreshDirectories {
        paths: Vec<String>,
    },
    /// Ask the user where to save a file view's item, then send the choice as
    /// the `target` of `action` on that item. Only in replies to
    /// `fileView.event`.
    PickSaveFile {
        group: String,
        item: String,
        action: String,
        directory: String,
        filename: String,
    },
    RefreshJobs,
    /// Start this package's jobs through the host, one after another, so the
    /// Jobs panel owns them. The dialog keeps its state and takes no further
    /// action meanwhile; `then` runs once the backend has accepted a job. A
    /// refusal shows in the dialog, or as a toast if a job already started.
    StartJobs {
        #[serde(rename = "jobKind")]
        job_kind: String,
        requests: Vec<Value>,
        #[serde(default)]
        then: Vec<UiEffect>,
    },
}

// ---------------------------------------------------------------------------
// Validation
// ---------------------------------------------------------------------------

pub(super) fn invalid(msg: impl Into<String>) -> AppError {
    AppError::Other(msg.into())
}

pub(super) fn check_id(id: &str, what: &str) -> Result<(), AppError> {
    if id.is_empty() || id.len() > MAX_ID_BYTES {
        return Err(invalid(format!("Invalid {what} id")));
    }
    Ok(())
}

pub(super) fn check_label(text: &str, what: &str) -> Result<(), AppError> {
    if text.trim().is_empty() || text.len() > MAX_LABEL_BYTES {
        return Err(invalid(format!("Invalid {what}")));
    }
    Ok(())
}

pub(super) fn check_text(text: &str, what: &str) -> Result<(), AppError> {
    if text.len() > MAX_TEXT_BYTES {
        return Err(invalid(format!("{what} exceeds length limit")));
    }
    Ok(())
}

fn check_extensions(extensions: &[String]) -> Result<(), AppError> {
    let valid = |e: &String| {
        (1..=16).contains(&e.len())
            && e.bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"_+-".contains(&c))
    };
    if !(1..=32).contains(&extensions.len()) || !extensions.iter().all(valid) {
        return Err(invalid("Invalid file extensions"));
    }
    Ok(())
}

fn check_action(action: &CommandAction) -> Result<(), AppError> {
    match action {
        CommandAction::OpenDialog { dialog_id, .. } => check_id(dialog_id, "dialog"),
        CommandAction::Invoke { method, .. } => {
            if !super::package::rpc_method(method) {
                return Err(invalid("Invalid RPC method in command action"));
            }
            Ok(())
        }
        CommandAction::ToggleFileView { view_id } => check_id(view_id, "file view"),
        CommandAction::ToggleEntryLineage { lineage_id } => check_id(lineage_id, "lineage"),
        CommandAction::OpenSettings { section } => {
            if let Some(s) = section {
                check_id(s, "settings section")?;
            }
            Ok(())
        }
        CommandAction::OpenImageEditor { tool_id } => check_id(tool_id, "image editor tool"),
    }
}

impl Contributes {
    pub fn validate(&self) -> Result<(), AppError> {
        if self.commands.len() > 32
            || self.context_menu.len() > 32
            || self.settings_sections.len() > 8
            || self.dialogs.len() > 16
            || self.preview_info.len() > 8
            || self.image_editor_tools.len() > 8
            || self.file_views.len() > 8
            || self.detail_columns.len() > 16
            || self.file_icons.len() > 32
        {
            return Err(invalid("Plugin contributes declaration exceeds limits"));
        }
        for cmd in &self.commands {
            check_id(&cmd.id, "command")?;
            check_label(&cmd.label, "command label")?;
            check_label(&cmd.category, "command category")?;
            check_action(&cmd.action)?;
        }
        for item in &self.context_menu {
            check_id(&item.id, "context menu")?;
            check_label(&item.label, "context menu label")?;
            if let Some(command) = &item.command {
                check_id(command, "context menu command")?;
            }
            check_action(&item.action)?;
        }
        for section in &self.settings_sections {
            check_id(&section.id, "settings section")?;
            check_label(&section.title, "settings section title")?;
            if section.actions.len() > 16 {
                return Err(invalid("Too many settings section actions"));
            }
            for act in &section.actions {
                check_id(&act.id, "settings action")?;
                check_label(&act.label, "settings action label")?;
                check_action(&act.action)?;
            }
        }
        for dialog in &self.dialogs {
            check_id(&dialog.id, "dialog")?;
            check_label(&dialog.title, "dialog title")?;
            check_id(&dialog.surface_id, "surface")?;
            if let Some(w) = dialog.width {
                if !w.is_finite() || !(240.0..=1600.0).contains(&w) {
                    return Err(invalid("Invalid dialog width"));
                }
            }
        }
        for info in &self.preview_info {
            check_id(&info.id, "preview info")?;
            if !super::package::rpc_method(&info.method) {
                return Err(invalid("Invalid preview info RPC method"));
            }
        }
        for tool in &self.image_editor_tools {
            check_id(&tool.id, "image editor tool")?;
            check_label(&tool.title, "image editor tool title")?;
            check_id(&tool.surface_id, "surface")?;
        }
        for view in &self.file_views {
            check_id(&view.id, "file view")?;
            check_label(&view.title, "file view title")?;
            check_id(&view.surface_id, "surface")?;
        }
        for (at, column) in self.detail_columns.iter().enumerate() {
            check_id(&column.id, "details column")?;
            check_label(&column.label, "details column label")?;
            check_extensions(&column.extensions)?;
            let earlier = &self.detail_columns[..at];
            if earlier.iter().any(|c| c.id == column.id) {
                return Err(invalid("Duplicate details column id"));
            }
            if (column.width).is_some_and(|w| !w.is_finite() || !(60.0..=4096.0).contains(&w)) {
                return Err(invalid("Invalid details column width"));
            }
            if !super::package::rpc_method(&column.method) {
                return Err(invalid("Invalid details column RPC method"));
            }
        }
        for (at, icon) in self.file_icons.iter().enumerate() {
            check_id(&icon.id, "file icon")?;
            check_extensions(&icon.extensions)?;
            if self.file_icons[..at].iter().any(|i| i.id == icon.id) {
                return Err(invalid("Duplicate file icon id"));
            }
            if icon.svg.len() > MAX_ICON_SVG_BYTES || !icon.svg.trim_start().starts_with("<svg") {
                return Err(invalid("Invalid file icon SVG"));
            }
            if let Some(name) = &icon.type_name {
                check_label(name, "file icon type name")?;
            }
        }
        if let Some(method) = &self.startup_method {
            if !super::package::rpc_method(method) {
                return Err(invalid("Invalid startup RPC method"));
            }
        }
        Ok(())
    }
}

impl UiReply {
    pub fn validate(&self) -> Result<(), AppError> {
        if let Some(view) = &self.view {
            view.validate()?;
        }
        validate_effects(&self.effects)
    }
}

impl UiPushUpdate {
    pub fn validate(&self) -> Result<(), AppError> {
        check_id(&self.session_id, "session")?;
        if let Some(view) = &self.view {
            view.validate()?;
        }
        validate_effects(&self.effects)
    }
}

pub(super) fn validate_effects(effects: &[UiEffect]) -> Result<(), AppError> {
    if effects.len() > MAX_EFFECTS {
        return Err(invalid("Plugin UI reply exceeds effect limit"));
    }
    let starts = effects
        .iter()
        .filter(|e| matches!(e, UiEffect::StartJobs { .. }))
        .count();
    if starts > 1 {
        return Err(invalid("Plugin UI reply starts jobs more than once"));
    }
    for effect in effects {
        match effect {
            UiEffect::Close | UiEffect::RefreshJobs => {}
            UiEffect::Toast { message, .. } => check_text(message, "toast message")?,
            UiEffect::OpenDialog { dialog_id, .. } => check_id(dialog_id, "dialog")?,
            UiEffect::OpenSettings { section } => {
                if let Some(s) = section {
                    check_id(s, "settings section")?;
                }
            }
            UiEffect::RevealFile { path } => check_text(path, "reveal path")?,
            UiEffect::OpenFolder { path } => check_text(path, "folder path")?,
            UiEffect::OpenImageEditor { path, tool_id } => {
                check_text(path, "editor path")?;
                check_id(tool_id, "image editor tool")?;
            }
            UiEffect::PickSaveFile {
                group,
                item,
                action,
                directory,
                filename,
            } => {
                check_id(group, "file group")?;
                check_id(item, "file item")?;
                check_id(action, "file action")?;
                check_text(directory, "save directory")?;
                check_label(filename, "save filename")?;
            }
            UiEffect::StartJobs {
                job_kind,
                requests,
                then,
            } => {
                check_id(job_kind, "job kind")?;
                if requests.is_empty() || requests.len() > MAX_JOB_STARTS {
                    return Err(invalid("Invalid number of jobs to start"));
                }
                if !requests.iter().all(Value::is_object) {
                    return Err(invalid("A job request must be an object"));
                }
                if then.iter().any(|e| matches!(e, UiEffect::StartJobs { .. })) {
                    return Err(invalid("A job cannot start another job"));
                }
                validate_effects(then)?;
            }
            UiEffect::RefreshDirectories { paths } => {
                if paths.len() > 64 {
                    return Err(invalid("Too many directories to refresh"));
                }
                for path in paths {
                    check_text(path, "directory path")?;
                }
            }
        }
    }
    Ok(())
}

impl UiView {
    pub fn validate(&self) -> Result<(), AppError> {
        check_label(&self.title, "view title")?;
        if let Some(sub) = &self.subtitle {
            check_text(sub, "view subtitle")?;
        }
        if let Some(w) = self.width {
            if !w.is_finite() || !(240.0..=1600.0).contains(&w) {
                return Err(invalid("Invalid view width"));
            }
        }
        if let Some(h) = self.height {
            if !h.is_finite() || !(160.0..=1600.0).contains(&h) {
                return Err(invalid("Invalid view height"));
            }
        }
        if self.header_actions.len() > 4 {
            return Err(invalid("Too many header actions"));
        }
        for btn in &self.header_actions {
            validate_button(btn)?;
        }
        if self.banners.len() > MAX_BANNERS {
            return Err(invalid("Too many banners"));
        }
        for banner in &self.banners {
            validate_banner(banner)?;
        }
        let mut count = 0usize;
        validate_node(&self.body, 0, &mut count)?;
        if let Some(footer) = &self.footer {
            if let Some(s) = &footer.status {
                check_text(s, "footer status")?;
            }
            if footer.actions.len() > 8 {
                return Err(invalid("Too many footer actions"));
            }
            for btn in &footer.actions {
                validate_button(btn)?;
            }
            for node in &footer.leading {
                validate_node(node, 1, &mut count)?;
            }
        }
        Ok(())
    }
}

fn validate_button(btn: &ButtonNode) -> Result<(), AppError> {
    check_id(&btn.id, "button")?;
    check_label(&btn.label, "button label")
}

fn validate_options(options: &[SelectOption]) -> Result<(), AppError> {
    if options.len() > MAX_OPTIONS {
        return Err(invalid("Select exceeds option limit"));
    }
    for opt in options {
        check_label(&opt.label, "select option label")?;
        for text in [&opt.group, &opt.note].into_iter().flatten() {
            check_label(text, "select option detail")?;
        }
    }
    Ok(())
}

fn validate_banner(banner: &BannerNode) -> Result<(), AppError> {
    check_text(&banner.text, "banner text")?;
    if banner.actions.len() > 4 {
        return Err(invalid("Too many banner actions"));
    }
    for btn in &banner.actions {
        validate_button(btn)?;
    }
    Ok(())
}

fn validate_node(node: &UiNode, depth: usize, count: &mut usize) -> Result<(), AppError> {
    if depth > MAX_TREE_DEPTH {
        return Err(invalid("Plugin UI tree exceeds depth limit"));
    }
    *count += 1;
    if *count > MAX_TREE_NODES {
        return Err(invalid("Plugin UI tree exceeds node limit"));
    }
    match node {
        UiNode::Column { children, .. } | UiNode::Row { children, .. } => {
            for child in children {
                validate_node(child, depth + 1, count)?;
            }
        }
        UiNode::SplitPane {
            left,
            left_footer,
            right,
            ..
        } => {
            validate_node(left, depth + 1, count)?;
            if let Some(node) = left_footer {
                validate_node(node, depth + 1, count)?;
            }
            validate_node(right, depth + 1, count)?;
        }
        UiNode::Card {
            title,
            description,
            children,
        } => {
            if let Some(t) = title {
                check_label(t, "card title")?;
            }
            if let Some(d) = description {
                check_text(d, "card description")?;
            }
            for child in children {
                validate_node(child, depth + 1, count)?;
            }
        }
        UiNode::Divider => {}
        UiNode::EmptyState { title, body } => {
            check_label(title, "empty state title")?;
            if let Some(b) = body {
                check_text(b, "empty state body")?;
            }
        }
        UiNode::Heading {
            text,
            subtitle,
            badge,
            trailing,
        } => {
            check_label(text, "heading text")?;
            if let Some(s) = subtitle {
                check_text(s, "heading subtitle")?;
            }
            if let Some(b) = badge {
                check_label(&b.label, "badge label")?;
            }
            for child in trailing {
                validate_node(child, depth + 1, count)?;
            }
        }
        UiNode::Text { text, .. } => check_text(text, "text node")?,
        UiNode::Badge(b) => check_label(&b.label, "badge label")?,
        UiNode::Banner(b) => validate_banner(b)?,
        UiNode::KeyValueList { rows } => {
            if rows.len() > MAX_KEY_VALUES {
                return Err(invalid("Key-value list exceeds row limit"));
            }
            for row in rows {
                check_label(&row.label, "row label")?;
                check_text(&row.value, "row value")?;
            }
        }
        UiNode::Spinner { label } => {
            if let Some(l) = label {
                check_text(l, "spinner label")?;
            }
        }
        UiNode::List {
            id,
            items,
            empty_text,
        } => {
            check_id(id, "list")?;
            if items.len() > MAX_LIST_ITEMS {
                return Err(invalid("List exceeds item limit"));
            }
            for item in items {
                check_id(&item.id, "list item")?;
                check_label(&item.title, "list item title")?;
                if let Some(sub) = &item.subtitle {
                    check_text(sub, "list item subtitle")?;
                }
                if let Some(b) = &item.badge {
                    check_label(&b.label, "badge label")?;
                }
            }
            if let Some(e) = empty_text {
                check_text(e, "empty text")?;
            }
        }
        UiNode::TextInput {
            id,
            label,
            value,
            placeholder,
            help,
            error,
            write_only,
            secondary_action,
            multiline,
            toolbar,
            ..
        } => {
            check_id(id, "text input")?;
            check_label(label, "text input label")?;
            if *write_only && !value.is_empty() {
                return Err(invalid("Write-only input must never echo a value"));
            }
            check_text(value, "text input value")?;
            if let Some(p) = placeholder {
                check_text(p, "placeholder")?;
            }
            if let Some(h) = help {
                check_text(h, "help text")?;
            }
            if let Some(e) = error {
                check_text(e, "error text")?;
            }
            if let Some(btn) = secondary_action {
                validate_button(btn)?;
            }
            if !multiline && !toolbar.is_empty() {
                return Err(invalid("Only a multi-line input has a toolbar"));
            }
            for node in toolbar {
                validate_node(node, depth + 1, count)?;
            }
        }
        UiNode::Select {
            id,
            label,
            options,
            help,
            action,
            context_menu,
            ..
        } => {
            check_id(id, "select")?;
            check_label(label, "select label")?;
            validate_options(options)?;
            validate_options(context_menu)?;
            if let Some(btn) = action {
                validate_button(btn)?;
            }
            if let Some(h) = help {
                check_text(h, "help text")?;
            }
        }
        UiNode::Toggle {
            id,
            label,
            description,
            ..
        } => {
            check_id(id, "toggle")?;
            check_label(label, "toggle label")?;
            if let Some(d) = description {
                check_text(d, "toggle description")?;
            }
        }
        UiNode::NumberInput {
            id,
            label,
            value,
            min,
            max,
            step,
            help,
            ..
        } => {
            check_id(id, "number input")?;
            check_label(label, "number input label")?;
            if !value.is_finite()
                || !min.is_finite()
                || !max.is_finite()
                || !step.is_finite()
                || *min > *max
                || *step <= 0.0
            {
                return Err(invalid("Invalid number input range"));
            }
            if let Some(h) = help {
                check_text(h, "help text")?;
            }
        }
        UiNode::Button(btn) => validate_button(btn)?,
        UiNode::Menu {
            id, label, options, ..
        } => {
            check_id(id, "menu")?;
            check_label(label, "menu label")?;
            validate_options(options)?;
        }
        UiNode::FileDropZone {
            id,
            label,
            hint,
            paths,
            ..
        } => {
            check_id(id, "file drop zone")?;
            check_label(label, "file drop zone label")?;
            if let Some(h) = hint {
                check_text(h, "file drop zone hint")?;
            }
            if paths.len() > 64 {
                return Err(invalid("File drop zone exceeds path limit"));
            }
            for p in paths {
                check_text(p, "file path")?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn selection_predicate_matches_counts_kinds_extensions_and_local_only() {
        let pred = SelectionPredicate {
            min_count: 1,
            max_count: Some(2),
            kinds: vec![EntryKind::File],
            extensions: vec!["png".into(), "jpg".into()],
            local_only: true,
        };
        assert!(!pred.matches(&[]));
        assert!(pred.matches(&[("/a/photo.PNG".into(), false)]));
        assert!(pred.matches(&[("/a/1.png".into(), false), ("/a/2.jpg".into(), false)]));
        assert!(!pred.matches(&[
            ("/a/1.png".into(), false),
            ("/a/2.jpg".into(), false),
            ("/a/3.png".into(), false),
        ]));
        assert!(!pred.matches(&[("/a/dir.png".into(), true)]));
        assert!(!pred.matches(&[("/a/note.txt".into(), false)]));
        assert!(!pred.matches(&[("trash://1.png".into(), false)]));
    }

    #[test]
    fn write_only_text_input_rejects_echoed_secret_value() {
        let view = UiView {
            title: "Connections".into(),
            subtitle: None,
            width: Some(760.0),
            height: None,
            header_actions: vec![],
            busy: false,
            can_close: true,
            banners: vec![],
            body: UiNode::TextInput {
                id: "api-key".into(),
                label: "API Key".into(),
                value: "sk-leaked".into(),
                placeholder: None,
                help: None,
                error: None,
                masked: true,
                write_only: true,
                submit_label: Some("Save key".into()),
                secondary_action: None,
                disabled: false,
                multiline: false,
                compact: false,
                autofocus: false,
                toolbar: vec![],
            },
            footer: None,
        };
        assert!(view.validate().is_err());
    }

    #[test]
    fn deep_ui_tree_is_rejected() {
        let mut node = UiNode::Divider;
        for _ in 0..=MAX_TREE_DEPTH + 1 {
            node = UiNode::Column {
                gap: None,
                children: vec![node],
            };
        }
        let view = UiView {
            title: "Deep".into(),
            subtitle: None,
            width: None,
            height: None,
            header_actions: vec![],
            busy: false,
            can_close: true,
            banners: vec![],
            body: node,
            footer: None,
        };
        assert!(view.validate().is_err());
    }

    #[test]
    fn contributes_json_round_trips_and_validates() {
        let raw = json!({
            "commands": [{
                "id": "plugin.image-generation.connections",
                "label": "Image Generation: Configure connections",
                "category": "Plugins",
                "action": { "kind": "openDialog", "dialogId": "image-generation.connections" }
            }],
            "settingsSections": [{
                "id": "image-generation",
                "title": "AI / Image Generation",
                "actions": [{
                    "id": "configure",
                    "label": "Configure connections",
                    "description": "Manage saved image connections.",
                    "action": { "kind": "openDialog", "dialogId": "image-generation.connections" }
                }]
            }],
            "dialogs": [{
                "id": "image-generation.connections",
                "title": "Image connections",
                "surfaceId": "connections",
                "width": 768.0
            }]
        });
        let parsed: Contributes = serde_json::from_value(raw).unwrap();
        parsed.validate().unwrap();
        assert_eq!(parsed.dialogs.len(), 1);
        assert_eq!(parsed.commands.len(), 1);
    }

    #[test]
    fn ui_reply_validates_split_pane_and_optional_external_fixture() {
        let sample = json!({
            "view": {
                "title": "Sample",
                "width": 780.0,
                "busy": false,
                "canClose": true,
                "banners": [],
                "body": {
                    "kind": "splitPane",
                    "leftWidth": 220.0,
                    "left": { "kind": "button", "id": "add", "label": "+ Add", "variant": "ghost" },
                    "right": { "kind": "emptyState", "title": "Empty" }
                },
                "footer": {
                    "status": "",
                    "dirty": false,
                    "actions": [{ "id": "close", "label": "Close", "variant": "secondary" }]
                }
            },
            "effects": []
        });
        let reply: UiReply = serde_json::from_value(sample).unwrap();
        reply.validate().unwrap();
        if let Ok(path) = std::env::var("UI_PROTOCOL_VALIDATE_FILE") {
            let text = std::fs::read_to_string(&path).unwrap();
            let list: Vec<Value> = serde_json::from_str(&text).unwrap();
            for (i, item) in list.into_iter().enumerate() {
                let parsed: UiReply = serde_json::from_value(item)
                    .unwrap_or_else(|e| panic!("reply {i} failed to parse: {e}"));
                parsed
                    .validate()
                    .unwrap_or_else(|e| panic!("reply {i} failed validation: {e}"));
            }
        }
    }

    #[test]
    fn preview_info_reply_and_image_editor_tool_validate() {
        let tool = ImageEditorToolDecl {
            id: "edit.ai".into(),
            title: "AI edit".into(),
            formats: vec!["PNG".into(), "JPEG".into(), "WebP".into()],
            surface_id: "editor-tool".into(),
        };
        assert!(tool.matches_format("png"));
        assert!(tool.matches_format("WebP"));
        assert!(!tool.matches_format("AVIF"));

        let reply: PreviewInfoReply = serde_json::from_value(json!({
            "heading": "Trace",
            "paragraphs": ["A sunlit cedar cabin"],
            "rows": [
                { "label": "Model", "value": "gpt-image-1.5" },
                { "label": "Size", "value": "1024x1024" }
            ],
            "actions": [{
                "id": "reopen",
                "label": "Reopen settings…",
                "action": { "kind": "openDialog", "dialogId": "sample.create", "params": { "reopen": true } }
            }]
        }))
        .unwrap();
        reply.validate().unwrap();
        assert_eq!(reply.rows.len(), 2);
        assert_eq!(reply.actions.len(), 1);
    }

    #[test]
    fn version_2_controls_parse_validate_and_reject_misuse() {
        let view = |body: Value| -> Result<UiView, String> {
            let view: UiView = serde_json::from_value(json!({
                "title": "Edit image", "height": 520,
                "headerActions": [{ "id": "history", "label": "History" }],
                "body": body,
                "footer": { "leading": [{ "kind": "textInput", "id": "name", "label": "Save as", "compact": true }] }
            }))
            .map_err(|e| e.to_string())?;
            view.validate().map_err(|e| e.to_string())?;
            Ok(view)
        };
        let model = json!({ "kind": "select", "id": "model", "label": "Model", "value": "a", "compact": true,
            "searchable": true, "action": { "id": "manage", "label": "Manage" },
            "options": [{ "value": "a", "label": "A", "group": "One", "note": "Default" }] });
        view(
            json!({ "kind": "textInput", "id": "prompt", "label": "Prompt", "multiline": true,
            "compact": true, "toolbar": [model] }),
        )
        .unwrap();
        view(json!({ "kind": "menu", "id": "add", "label": "Add", "options": [{ "value": "x", "label": "X" }] }))
            .unwrap();
        // Bounds reach nodes nested in the new places.
        assert!(view(
            json!({ "kind": "textInput", "id": "p", "label": "P", "multiline": true,
            "toolbar": [{ "kind": "button", "id": "", "label": "x" }] })
        )
        .is_err());
        assert!(view(json!({ "kind": "textInput", "id": "p", "label": "P", "toolbar": [{ "kind": "divider" }] })).is_err());
        assert!(!supports_ui_protocol(0));
        assert!(supports_ui_protocol(1) && supports_ui_protocol(UI_PROTOCOL_VERSION));
        assert!(!supports_ui_protocol(UI_PROTOCOL_VERSION + 1));
    }

    #[test]
    fn a_reply_starts_jobs_once_with_a_bounded_number_of_requests() {
        let start = |requests: usize| {
            json!({ "kind": "startJobs", "jobKind": "k",
                "requests": vec![json!({}); requests], "then": [] })
        };
        let valid = |effects: Vec<serde_json::Value>| {
            serde_json::from_value::<UiReply>(json!({ "effects": effects }))
                .unwrap()
                .validate()
                .is_ok()
        };
        assert!(valid(vec![start(1)]) && valid(vec![start(MAX_JOB_STARTS)]));
        assert!(!valid(vec![start(0)]) && !valid(vec![start(MAX_JOB_STARTS + 1)]));
        assert!(!valid(vec![start(1), start(1)]));
    }
}
