//! Which optional Details columns show (`columnVisibility` in
//! `settings.svelte.ts`, the header's column menu in `DetailsView.svelte`).
//!
//! Name always shows. The others are toggled from the menu a right-click on
//! the header opens; the choice is a setting shared by every pane.

use serde::{Deserialize, Serialize};

/// A Details column the user can hide.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OptionalColumn {
    Date,
    Type,
    Size,
    Length,
    Resolution,
    Opened,
    Prompt,
}

impl OptionalColumn {
    /// Menu order (the WebView's, without its AI Prompt column).
    pub const ALL: [OptionalColumn; 6] = [
        OptionalColumn::Date,
        OptionalColumn::Type,
        OptionalColumn::Size,
        OptionalColumn::Length,
        OptionalColumn::Resolution,
        OptionalColumn::Opened,
    ];

    /// The menu item's label.
    pub fn label(self) -> &'static str {
        match self {
            OptionalColumn::Date => "Date modified",
            OptionalColumn::Type => "Type",
            OptionalColumn::Size => "Size",
            OptionalColumn::Length => "Length",
            OptionalColumn::Resolution => "Resolution",
            OptionalColumn::Opened => "Date opened",
            OptionalColumn::Prompt => "Prompt",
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
    pub fn shows(&self, column: OptionalColumn) -> bool {
        *self.slot(column)
    }

    /// A copy with `column` flipped (`toggleColumn`).
    pub fn toggled(mut self, column: OptionalColumn) -> Self {
        let slot = self.slot_mut(column);
        *slot = !*slot;
        self
    }

    fn slot(&self, column: OptionalColumn) -> &bool {
        match column {
            OptionalColumn::Date => &self.date,
            OptionalColumn::Type => &self.kind,
            OptionalColumn::Size => &self.size,
            OptionalColumn::Length => &self.length,
            OptionalColumn::Resolution => &self.resolution,
            OptionalColumn::Opened => &self.opened,
            OptionalColumn::Prompt => &self.prompt,
        }
    }

    fn slot_mut(&mut self, column: OptionalColumn) -> &mut bool {
        match column {
            OptionalColumn::Date => &mut self.date,
            OptionalColumn::Type => &mut self.kind,
            OptionalColumn::Size => &mut self.size,
            OptionalColumn::Length => &mut self.length,
            OptionalColumn::Resolution => &mut self.resolution,
            OptionalColumn::Opened => &mut self.opened,
            OptionalColumn::Prompt => &mut self.prompt,
        }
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
        for c in OptionalColumn::ALL {
            assert_eq!(v.shows(c), c != OptionalColumn::Opened, "{c:?}");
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
        let v = ColumnVisibility::default().toggled(OptionalColumn::Size);
        assert!(!v.shows(OptionalColumn::Size));
        assert!(v.shows(OptionalColumn::Date) && v.shows(OptionalColumn::Length));
        assert_eq!(v.toggled(OptionalColumn::Size), ColumnVisibility::default());
    }

    #[test]
    fn a_saved_object_missing_keys_keeps_their_defaults() {
        // Saved before Length, Resolution and Date opened existed.
        let v: ColumnVisibility =
            serde_json::from_str(r#"{"date": false, "type": true, "size": true}"#).unwrap();
        assert!(!v.shows(OptionalColumn::Date));
        assert!(v.shows(OptionalColumn::Length) && v.shows(OptionalColumn::Resolution));
        assert!(!v.shows(OptionalColumn::Opened));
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
