//! The Details columns, and which optional ones show (`columnVisibility` in
//! `settings.svelte.ts`, the header's column menu in `DetailsView.svelte`).
//!
//! Name always shows. The others are toggled from the menu a right-click on
//! the header opens; the choice is a setting shared by every pane.

use explorer_core::SortField;
use serde::{Deserialize, Serialize};

use crate::domain::meta_sort::MetaField;

/// Details columns (`detail-columns.ts`), in the WebView's default set and
/// order. Length, Resolution and Date opened read their values lazily as
/// rows draw (`ui::resolutions`, `ui::opened`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Column {
    Name,
    Date,
    Type,
    Size,
    Length,
    Resolution,
    Opened,
    Prompt,
    /// A plugin's column (`#1523`): the pane's offered plugin column at
    /// this index (`ui::pane::PluginColumn`), drawn after the built-ins.
    Plugin(usize),
}

pub const COLUMN_COUNT: usize = 8;

/// `PLUGIN_COLUMN_SIZE.min`.
pub const PLUGIN_COLUMN_MIN: f32 = 60.;

impl Column {
    pub const ALL: [Column; COLUMN_COUNT] = [
        Column::Name,
        Column::Date,
        Column::Type,
        Column::Size,
        Column::Length,
        Column::Resolution,
        Column::Opened,
        Column::Prompt,
    ];

    /// The ones the header's menu toggles, in its order (the WebView's,
    /// without its AI Prompt column).
    pub const OPTIONAL: [Column; 6] = [
        Column::Date,
        Column::Type,
        Column::Size,
        Column::Length,
        Column::Resolution,
        Column::Opened,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Column::Name => "Name",
            Column::Date => "Date modified",
            Column::Type => "Type",
            Column::Size => "Size",
            Column::Length => "Length",
            Column::Resolution => "Resolution",
            Column::Opened => "Date opened",
            Column::Prompt => "Prompt",
            Column::Plugin(_) => "",
        }
    }

    pub fn sort_field(self) -> Option<SortField> {
        match self {
            Column::Name => Some(SortField::Name),
            Column::Date => Some(SortField::Modified),
            Column::Size => Some(SortField::Size),
            // The Type header is not a sort button in the WebView shell;
            // Length, Resolution and Date opened sort through
            // [`Column::meta_sort`].
            Column::Type
            | Column::Length
            | Column::Resolution
            | Column::Opened
            | Column::Prompt
            | Column::Plugin(_) => None,
        }
    }

    /// Length, Resolution and Date opened sort by values read after listing
    /// (`domain::meta_sort`).
    pub fn meta_sort(self) -> Option<MetaField> {
        match self {
            Column::Length => Some(MetaField::Length),
            Column::Opened => Some(MetaField::Opened),
            Column::Resolution => Some(MetaField::Resolution),
            _ => None,
        }
    }

    /// Size and Length are right-aligned (`.size-cell, .length-cell`).
    pub fn right_aligned(self) -> bool {
        matches!(self, Column::Size | Column::Length)
    }

    pub fn default_width(self) -> f32 {
        match self {
            Column::Name => 300.0,
            Column::Date => 180.0,
            Column::Type => 140.0,
            Column::Size => 100.0,
            Column::Length => 90.0,
            Column::Resolution => 160.0,
            Column::Opened => 180.0,
            Column::Prompt => 220.0,
            Column::Plugin(_) => 120.0,
        }
    }

    pub fn min_width(self) -> f32 {
        match self {
            Column::Name => 150.0,
            Column::Length | Column::Plugin(_) => PLUGIN_COLUMN_MIN,
            _ => 80.0,
        }
    }
}

/// `columnVisibility`. A key missing from a saved file takes its default,
/// so a column added later shows for settings saved before it existed.
/// Keys this shell does not know (the AI `prompt` column) stay in the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ColumnVisibility {
    pub date: bool,
    #[serde(rename = "type")]
    pub kind: bool,
    pub size: bool,
    pub length: bool,
    pub resolution: bool,
    pub opened: bool,
    pub prompt: bool,
}

impl Default for ColumnVisibility {
    fn default() -> Self {
        Self {
            date: true,
            kind: true,
            size: true,
            length: true,
            resolution: true,
            opened: false,
            prompt: true,
        }
    }
}

impl ColumnVisibility {
    /// Whether the settings show `column`. Name, and a plugin's column
    /// (which has its own setting), have no entry here to hide them.
    pub fn shows(mut self, column: Column) -> bool {
        self.slot(column).is_none_or(|shown| *shown)
    }

    /// A copy with `column` flipped (`toggleColumn`).
    pub fn toggled(mut self, column: Column) -> Self {
        if let Some(shown) = self.slot(column) {
            *shown = !*shown;
        }
        self
    }

    fn slot(&mut self, column: Column) -> Option<&mut bool> {
        Some(match column {
            Column::Date => &mut self.date,
            Column::Type => &mut self.kind,
            Column::Size => &mut self.size,
            Column::Length => &mut self.length,
            Column::Resolution => &mut self.resolution,
            Column::Opened => &mut self.opened,
            Column::Prompt => &mut self.prompt,
            Column::Name | Column::Plugin(_) => return None,
        })
    }
}

/// Whether plugin column `id` shows (`pluginColumnShown`): shown until
/// the user hides it.
pub fn plugin_column_shown(
    visibility: &std::collections::BTreeMap<String, bool>,
    id: &str,
) -> bool {
    visibility.get(id) != Some(&false)
}

/// `togglePluginColumn`: the visibility with `id` flipped.
pub fn toggle_plugin_column(
    visibility: &std::collections::BTreeMap<String, bool>,
    id: &str,
) -> std::collections::BTreeMap<String, bool> {
    let mut next = visibility.clone();
    next.insert(id.to_string(), !plugin_column_shown(visibility, id));
    next
}

/// The widest a Details column grows (`DETAIL_COLUMNS[*].max`).
pub const COLUMN_MAX_WIDTH: f32 = 4096.0;

/// A column separator's key (`resizeSizeFromKey`): Left/Right step 10px,
/// Home goes to the column's minimum and End to its maximum, within
/// `[min, max]`; any other key is not the separator's.
pub fn width_from_key(width: f32, key: &str, min: f32, max: f32) -> Option<f32> {
    let bound = |w: f32| w.clamp(min, max);
    match key {
        "home" => Some(min),
        "end" => Some(max),
        "right" => Some(bound(width + 10.0)),
        "left" => Some(bound(width - 10.0)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_show_every_column_but_date_opened() {
        let v = ColumnVisibility::default();
        for c in Column::OPTIONAL {
            assert_eq!(v.shows(c), c != Column::Opened, "{c:?}");
        }
    }

    #[test]
    fn a_plugin_column_shows_until_hidden() {
        let none = std::collections::BTreeMap::new();
        assert!(plugin_column_shown(&none, "p:a"));
        let hidden = toggle_plugin_column(&none, "p:a");
        assert!(!plugin_column_shown(&hidden, "p:a"));
        assert!(plugin_column_shown(&hidden, "p:b"));
        assert!(plugin_column_shown(
            &toggle_plugin_column(&hidden, "p:a"),
            "p:a"
        ));
    }

    #[test]
    fn toggling_flips_only_that_column() {
        let v = ColumnVisibility::default().toggled(Column::Size);
        assert!(!v.shows(Column::Size));
        assert!(v.shows(Column::Date) && v.shows(Column::Length));
        assert_eq!(v.toggled(Column::Size), ColumnVisibility::default());
    }

    #[test]
    fn a_saved_object_missing_keys_keeps_their_defaults() {
        // Saved before Length, Resolution and Date opened existed.
        let v: ColumnVisibility =
            serde_json::from_str(r#"{"date": false, "type": true, "size": true}"#).unwrap();
        assert!(!v.shows(Column::Date));
        assert!(v.shows(Column::Length) && v.shows(Column::Resolution));
        assert!(!v.shows(Column::Opened));
        let json = serde_json::to_value(v).unwrap();
        assert_eq!(json["type"], serde_json::Value::Bool(true), "WebView key");
    }

    /// `resize-size.ts` `resizeSizeFromKey` (`details-resize-contract.spec`
    /// "column separators resize through keyboard").
    #[test]
    fn separator_keys_step_and_jump_within_the_bounds() {
        assert_eq!(width_from_key(300.0, "right", 150.0, 4096.0), Some(310.0));
        assert_eq!(width_from_key(300.0, "left", 150.0, 4096.0), Some(290.0));
        assert_eq!(width_from_key(155.0, "left", 150.0, 4096.0), Some(150.0));
        assert_eq!(width_from_key(4090.0, "right", 150.0, 4096.0), Some(4096.0));
        assert_eq!(width_from_key(300.0, "home", 150.0, 4096.0), Some(150.0));
        assert_eq!(width_from_key(300.0, "end", 80.0, 4096.0), Some(4096.0));
        assert_eq!(width_from_key(300.0, "up", 150.0, 4096.0), None);
        assert_eq!(width_from_key(300.0, "a", 150.0, 4096.0), None);
    }
}
