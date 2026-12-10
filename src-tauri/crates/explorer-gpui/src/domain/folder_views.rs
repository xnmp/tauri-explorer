//! Per-folder view overrides (`state/folder-views.svelte.ts`,
//! `state/folder-tile-size.ts`): today a folder's Tiles icon size, set by
//! the context menu's Icon Size and the palette's "Tile View: Set Size",
//! over the global `thumbnailSize` setting. Persisted as `folder-views.json`
//! in the config folder, the WebView's file and format
//! (`{ "<folder>": { "thumbnailSize": "large" } }`, keyed by the folder's
//! path as listed), so both shells share it. Fields this shell does not
//! know are kept as they are.

use crate::domain::thumbnails::ThumbnailSize;

/// Folder → its override object.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FolderViews(serde_json::Map<String, serde_json::Value>);

const TILE_SIZE: &str = "thumbnailSize";

impl FolderViews {
    /// Parses the file. Anything but an object reads as empty, and a
    /// folder whose value is not an object is dropped (the store's reload
    /// gate).
    pub fn parse(json: &str) -> Self {
        let Ok(serde_json::Value::Object(map)) = serde_json::from_str(json) else {
            return Self::default();
        };
        Self(map.into_iter().filter(|(_, v)| v.is_object()).collect())
    }

    /// The file's text: pretty-printed, as `JSON.stringify(raw, null, 2)`.
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(&self.0).unwrap_or_else(|_| "{}".into())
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
