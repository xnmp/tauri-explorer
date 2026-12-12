//! Per-folder view overrides (`state/folder-views.svelte.ts`,
//! `state/folder-tile-size.ts`): today a folder's Tiles icon size, set by
//! the context menu's Icon Size and the palette's "Tile View: Set Size",
//! over the global `thumbnailSize` setting. Persisted as `folder-views.json`
//! in the config folder, the WebView's file and format
//! (`{ "<folder>": { "thumbnailSize": "large" } }`, keyed by the folder's
//! path as listed), so both shells share it. Fields this shell does not
//! know are kept as they are.

use crate::domain::thumbnails::ThumbnailSize;
use explorer_platform::config_merge::ConfigChanges;

/// Folder → its override object.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FolderViews(serde_json::Map<String, serde_json::Value>);

const TILE_SIZE: &str = "thumbnailSize";

impl FolderViews {
    /// Parses the file. Anything but an object reads as empty, and a
    /// folder whose value is not an object is dropped (the store's reload
    /// gate).
    pub fn parse(json: &str) -> Self {
        let json = crate::model::shared_config::strip_bom(json);
        let Ok(serde_json::Value::Object(map)) = serde_json::from_str(json) else {
            return Self::default();
        };
        Self(map.into_iter().filter(|(_, v)| v.is_object()).collect())
    }

    /// The file's text: pretty-printed, as `JSON.stringify(raw, null, 2)`.
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(&self.0).unwrap_or_else(|_| "{}".into())
    }

    /// The per-key write of `folder`'s entry as it is here (#2093): only
    /// that folder's key, so the other folders, and any another writer set
    /// meanwhile, are kept. The whole document seeds a missing or blank file.
    pub fn changes_for(&self, folder: &str) -> ConfigChanges {
        let mut changes = ConfigChanges {
            seed: Some(self.0.clone()),
            ..ConfigChanges::default()
        };
        match self.0.get(folder) {
            Some(entry) => {
                changes.set.insert(folder.to_string(), entry.clone());
            }
            None => changes.remove.push(folder.to_string()),
        }
        changes
    }

    /// The size `folder`'s tiles show at (`folderTileSize`): its override,
    /// or `global` when it has none or a malformed one.
    pub fn tile_size(&self, folder: &str, global: ThumbnailSize) -> ThumbnailSize {
        self.0
            .get(folder)
            .and_then(|o| o.get(TILE_SIZE))
            .and_then(|v| v.as_str())
            .and_then(ThumbnailSize::parse)
            .unwrap_or(global)
    }

    /// Sets `folder`'s tile size, keeping its other fields
    /// (`folderViewsStore.set` merges).
    pub fn set_tile_size(&mut self, folder: &str, size: ThumbnailSize) {
        let entry = self
            .0
            .entry(folder.to_string())
            .or_insert_with(|| serde_json::Value::Object(Default::default()));
        if let serde_json::Value::Object(o) = entry {
            o.insert(TILE_SIZE.into(), size.as_str().into());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ThumbnailSize::*;

    #[test]
    fn a_folder_override_wins_over_the_global_size() {
        let mut views = FolderViews::default();
        assert_eq!(views.tile_size("/a", Medium), Medium);
        views.set_tile_size("/a", XLarge);
        assert_eq!(views.tile_size("/a", Medium), XLarge);
        assert_eq!(
            views.tile_size("/b", Small),
            Small,
            "other folders keep the global"
        );
    }

    #[test]
    fn the_file_round_trips_in_the_webviews_format_and_keeps_unknown_fields() {
        let views = FolderViews::parse(r#"{"/a":{"thumbnailSize":"large","future":1}}"#);
        assert_eq!(views.tile_size("/a", Small), Large);
        let mut next = views.clone();
        next.set_tile_size("/a", Medium);
        let json: serde_json::Value = serde_json::from_str(&next.to_json()).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"/a": {"thumbnailSize": "medium", "future": 1}})
        );
    }

    /// #2093: setting one folder's size sends only that folder, so another
    /// writer's folder added since this shell read the file is kept, and
    /// the folder's own fields this shell does not know stay.
    #[test]
    fn a_size_change_is_a_per_folder_merge() {
        let mut views = FolderViews::parse(r#"{"/a":{"thumbnailSize":"large","future":1}}"#);
        views.set_tile_size("/a", Small);
        let changes = views.changes_for("/a");
        let mut file = serde_json::json!({
            "/a": {"thumbnailSize": "large", "future": 1},
            "/other": {"thumbnailSize": "medium"}
        })
        .as_object()
        .unwrap()
        .clone();
        changes.apply_to(&mut file);
        assert_eq!(
            serde_json::Value::Object(file),
            serde_json::json!({
                "/a": {"thumbnailSize": "small", "future": 1},
                "/other": {"thumbnailSize": "medium"}
            })
        );
        assert_eq!(
            changes.seed.map(serde_json::Value::Object),
            Some(serde_json::json!({"/a": {"thumbnailSize": "small", "future": 1}})),
            "a missing file is recreated whole"
        );
    }

    #[test]
    fn malformed_files_and_values_fall_back_to_the_global_size() {
        for bad in ["", "[]", "null", "{\"/a\":\"large\"}", "not json"] {
            assert_eq!(
                FolderViews::parse(bad).tile_size("/a", Medium),
                Medium,
                "{bad}"
            );
        }
        let odd = FolderViews::parse(r#"{"/a":{"thumbnailSize":"huge"},"/b":{"thumbnailSize":3}}"#);
        assert_eq!(odd.tile_size("/a", Small), Small);
        assert_eq!(odd.tile_size("/b", Small), Small);
    }
}
