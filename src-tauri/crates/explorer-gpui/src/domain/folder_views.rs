//! Per-folder view overrides (`state/folder-views.svelte.ts`,
//! `state/folder-tile-size.ts`): a folder's Tiles icon size, set by the
//! context menu's Icon Size and the palette's "Tile View: Set Size", over
//! the global `thumbnailSize` setting, and the view chosen by hand in a
//! folder of photos, over the Images view it opens in (#2493), and the address
//! bar and Miller columns of the last pane closed there (#2704). Persisted as
//! `folder-views.json` in the config folder, the WebView's file and format
//! (`{ "<folder>": { "thumbnailSize": "large" } }`, keyed by the folder's
//! path as listed), so both shells share it. Fields this shell does not
//! know are kept as they are.

use explorer_core::DirArena;

use crate::domain::file_types::is_image_name;
use crate::domain::navigation::ViewMode;
use crate::domain::thumbnails::ThumbnailSize;
use crate::model::shared_config::KeyedDocument;

/// Folder → its override object.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FolderViews(serde_json::Map<String, serde_json::Value>);

const TILE_SIZE: &str = "thumbnailSize";
const VIEW: &str = "viewMode";
const ADDRESS_BAR: &str = "showAddressBar";
const MILLER: &str = "millerLayers";

/// Whether a pane shows its address bar, and how many Miller columns; `None`
/// where it follows Settings.
pub type Panels = (Option<bool>, Option<u8>);

/// Whether a folder opens in the Images view: at least 4 of its files are
/// images, and at least 9 in 10. Its folders and hidden files (`Thumbs.db`)
/// do not count.
pub fn holds_photos(folder: &DirArena) -> bool {
    let (mut files, mut images) = (0_usize, 0_usize);
    for row in (0..folder.len() as u32).map(|i| folder.row_unchecked(i)) {
        let name = row.name_wire();
        if row.is_dir() || explorer_core::is_hidden_name(name.as_bytes()) {
            continue;
        }
        files += 1;
        images += usize::from(is_image_name(&name));
    }
    images >= 4 && images * 10 >= files * 9
}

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

    /// The view chosen by hand for `folder`, if any.
    pub fn view(&self, folder: &str) -> Option<ViewMode> {
        serde_json::from_value(self.0.get(folder)?.get(VIEW)?.clone()).ok()
    }

    pub fn set_view(&mut self, folder: &str, view: ViewMode) {
        self.set(folder, VIEW, serde_json::json!(view));
    }

    pub fn set_tile_size(&mut self, folder: &str, size: ThumbnailSize) {
        self.set(folder, TILE_SIZE, size.as_str().into());
    }

    pub fn panels(&self, folder: &str) -> Panels {
        let field = |name| self.0.get(folder).and_then(|o| o.get(name));
        (
            field(ADDRESS_BAR).and_then(|v| v.as_bool()),
            field(MILLER).and_then(|v| v.as_u64()?.try_into().ok()),
        )
    }

    pub fn set_panels(&mut self, folder: &str, (address_bar, miller): Panels) {
        self.set(folder, ADDRESS_BAR, address_bar.into());
        self.set(folder, MILLER, miller.into());
        // `null` is no choice: nothing of it stays in the file.
        if let Some(serde_json::Value::Object(o)) = self.0.get_mut(folder) {
            o.retain(|_, v| !v.is_null());
            if o.is_empty() {
                self.0.remove(folder);
            }
        }
    }

    /// Sets one field of `folder`, keeping its others
    /// (`folderViewsStore.set` merges).
    fn set(&mut self, folder: &str, field: &str, value: serde_json::Value) {
        let entry = self
            .0
            .entry(folder.to_string())
            .or_insert_with(|| serde_json::Value::Object(Default::default()));
        if let serde_json::Value::Object(o) = entry {
            o.insert(field.into(), value);
        }
    }
}

impl KeyedDocument for FolderViews {
    fn parse(text: &str) -> Self {
        Self::parse(text)
    }

    fn object(&self) -> serde_json::Map<String, serde_json::Value> {
        self.0.clone()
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

    /// #2093, #2130: setting one folder's size sends only that folder, so
    /// another writer's folder added since this shell read the file is
    /// kept, and the folder's own fields this shell does not know stay.
    #[test]
    fn a_size_change_is_a_per_folder_merge() {
        use crate::model::shared_config::{changed_keys, changes_for_keys};
        let before = FolderViews::parse(r#"{"/a":{"thumbnailSize":"large","future":1}}"#);
        let mut views = before.clone();
        views.set_tile_size("/a", Small);
        let changed = changed_keys(&before.0, &views.0);
        let changes = changes_for_keys(&views, &changed, &[]);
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
        assert_eq!(changes.seed, None, "deleting the file is a reset");
    }

    #[test]
    fn a_folder_of_four_images_and_little_else_holds_photos() {
        let holds = |images: usize, others: &[&str], folders: usize| {
            let mut b = explorer_core::DirArenaBuilder::with_capacity("/p".into(), 8);
            let mut add = |name: &str, dir| {
                let name = name.as_bytes();
                b.push(name, dir, false, false, true, None, 1, None, 0, None);
            };
            (0..images).for_each(|i| add(&format!("{i}.JPG"), false));
            others.iter().for_each(|n| add(n, false));
            (0..folders).for_each(|i| add(&format!("d{i}.jpg"), true));
            holds_photos(&b.build())
        };
        assert!(holds(4, &[], 0));
        assert!(!holds(3, &[], 0), "too few");
        assert!(!holds(0, &[], 0), "empty");
        assert!(!holds(0, &[], 9), "folders named like images");
        assert!(holds(9, &["a.txt"], 0), "9 in 10");
        assert!(!holds(8, &["a.txt"], 0));
        assert!(holds(4, &[], 50), "folders do not count");
        assert!(holds(4, &["Thumbs.db", ".DS_Store", "desktop.ini"], 0));
    }

    #[test]
    fn a_view_is_kept_beside_the_tile_size() {
        let mut views = FolderViews::default();
        views.set_tile_size("/a", Large);
        views.set_view("/a", ViewMode::Tiles);
        let views = FolderViews::parse(&views.to_json());
        assert_eq!(views.view("/a"), Some(ViewMode::Tiles));
        assert_eq!(views.tile_size("/a", Small), Large);
        assert_eq!(views.view("/b"), None);
        for odd in [r#"{"/a":{"viewMode":"grid"}}"#, r#"{"/a":{"viewMode":3}}"#] {
            assert_eq!(FolderViews::parse(odd).view("/a"), None, "{odd}");
        }
    }

    #[test]
    fn panels_are_kept_beside_the_rest_and_leave_nothing_behind() {
        let mut views = FolderViews::default();
        views.set_tile_size("/a", Large);
        views.set_panels("/a", (Some(false), None));
        views.set_panels("/b", (None, Some(2)));
        let mut views = FolderViews::parse(&views.to_json());
        assert_eq!(views.panels("/a"), (Some(false), None));
        assert_eq!(views.panels("/b"), (None, Some(2)));
        assert_eq!(views.panels("/c"), (None, None));
        views.set_panels("/a", (None, None));
        views.set_panels("/b", (None, None));
        let only_size = r#"{"/a":{"thumbnailSize":"large"}}"#;
        assert_eq!(views, FolderViews::parse(only_size));
        let odd = r#"{"/a":{"showAddressBar":"no","millerLayers":-1}}"#;
        assert_eq!(FolderViews::parse(odd).panels("/a"), (None, None));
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
