//! Per-folder sort preferences (`state/sort-prefs.ts`, RM-21): each folder
//! the user sorted remembers its field and direction across navigation and
//! restarts.
//!
//! The WebView keeps them in `localStorage` (`explorer-sort-prefs`), which
//! this shell cannot read, so they live in this shell's own persisted
//! store (`gpui-state.json` → `sortPrefs`) in the same shape: an object
//! from the folder's `directoryKey` to `{ "sortBy", "sortAscending" }`, at
//! most [`MAX_ENTRIES`] folders, the oldest-added dropped first. As in the
//! WebView, sorting a folder already present keeps its place (a JavaScript
//! object keeps a re-assigned key where it was).

use explorer_core::{SortDirection, SortField, SortSpec};
use serde::de::{Deserializer, MapAccess, Visitor};
use serde::ser::{SerializeMap, Serializer};
use serde::{Deserialize, Serialize};

use crate::domain::meta_sort::{MetaField, PluginSort};
use crate::domain::paths::directory_key;

/// `MAX_SORT_ENTRIES`.
pub const MAX_ENTRIES: usize = 200;

/// What a folder is sorted by: a listing field, or a value read after the
/// listing (Length, Date opened, Resolution).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortKey {
    Field(SortField),
    Meta(MetaField),
    /// When a photo was taken, which only the Images view sorts by
    /// (`model::photos`).
    Taken,
}

impl SortKey {
    /// The WebView's `SortField` spelling.
    pub fn wire(self) -> &'static str {
        match self {
            SortKey::Field(SortField::Name) => "name",
            SortKey::Field(SortField::Size) => "size",
            SortKey::Field(SortField::Modified) => "modified",
            SortKey::Field(SortField::Type) => "type",
            SortKey::Meta(MetaField::Length) => "length",
            SortKey::Meta(MetaField::Opened) => "opened",
            SortKey::Meta(MetaField::Resolution) => "resolution",
            SortKey::Meta(MetaField::Plugin(sort)) => sort.wire(),
            SortKey::Taken => "taken",
        }
    }

    /// `isSortField`, for the fields this shell sorts by. `prompt` (an AI
    /// column's sort) has no column here and reads as unset.
    pub fn from_wire(s: &str) -> Option<Self> {
        Some(match s {
            "name" => SortKey::Field(SortField::Name),
            "size" => SortKey::Field(SortField::Size),
            "modified" => SortKey::Field(SortField::Modified),
            "type" => SortKey::Field(SortField::Type),
            "length" => SortKey::Meta(MetaField::Length),
            "opened" => SortKey::Meta(MetaField::Opened),
            "resolution" => SortKey::Meta(MetaField::Resolution),
            "taken" => SortKey::Taken,
            _ => SortKey::Meta(MetaField::Plugin(PluginSort::from_wire(s)?)),
        })
    }
}

/// `SortPref`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SortPref {
    pub key: SortKey,
    pub direction: SortDirection,
}

/// Name ascending, a new pane's sort (`SortSpec::default`).
impl Default for SortPref {
    fn default() -> Self {
        Self::field(SortSpec::default())
    }
}

impl SortPref {
    pub fn field(spec: SortSpec) -> Self {
        Self {
            key: SortKey::Field(spec.field),
            direction: spec.direction,
        }
    }

    pub fn meta(field: MetaField, direction: SortDirection) -> Self {
        Self {
            key: SortKey::Meta(field),
            direction,
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct WirePref {
    sort_by: String,
    sort_ascending: bool,
}

impl From<SortPref> for WirePref {
    fn from(p: SortPref) -> Self {
        Self {
            sort_by: p.key.wire().to_string(),
            sort_ascending: p.direction == SortDirection::Asc,
        }
    }
}

impl WirePref {
    fn read(&self) -> Option<SortPref> {
        Some(SortPref {
            key: SortKey::from_wire(&self.sort_by)?,
            direction: if self.sort_ascending {
                SortDirection::Asc
            } else {
                SortDirection::Desc
            },
        })
    }
}

/// The remembered sorts, oldest-added first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SortPrefs(Vec<(String, SortPref)>);

impl SortPrefs {
    /// `getSortPref`: the folder's remembered sort.
    pub fn get(&self, path: &str) -> Option<SortPref> {
        let key = directory_key(path);
        self.0.iter().find(|(k, _)| *k == key).map(|(_, p)| *p)
    }

    /// `saveSortPref`: remembers the folder's sort, keeping its place when
    /// it had one, and drops the oldest-added past [`MAX_ENTRIES`].
    pub fn set(&mut self, path: &str, pref: SortPref) {
        let key = directory_key(path);
        match self.0.iter_mut().find(|(k, _)| *k == key) {
            Some(slot) => slot.1 = pref,
            None => self.0.push((key, pref)),
        }
        let excess = self.0.len().saturating_sub(MAX_ENTRIES);
        self.0.drain(..excess);
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl Serialize for SortPrefs {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut map = s.serialize_map(Some(self.0.len()))?;
        for (k, p) in &self.0 {
            map.serialize_entry(k, &WirePref::from(*p))?;
        }
        map.end()
    }
}

/// Reads leniently, in document order: an entry of the wrong shape or an
/// unknown field is dropped, and only the newest [`MAX_ENTRIES`] are kept
/// (a hand edit can neither fail an entry's neighbours nor grow the map
/// without bound). A document that is not an object fails here; the store
/// reads that as empty (`model::store`).
impl<'de> Deserialize<'de> for SortPrefs {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Entries;
        impl<'de> Visitor<'de> for Entries {
            type Value = SortPrefs;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a map of folder sorts")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<SortPrefs, A::Error> {
                let mut prefs = SortPrefs::default();
                while let Some((key, value)) = map.next_entry::<String, serde_json::Value>()? {
                    let pref = serde_json::from_value::<WirePref>(value)
                        .ok()
                        .and_then(|w| w.read());
                    if let Some(pref) = pref {
                        prefs.set(&key, pref);
                    }
                }
                Ok(prefs)
            }
        }
        d.deserialize_map(Entries)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pref(key: SortKey, asc: bool) -> SortPref {
        SortPref {
            key,
            direction: if asc {
                SortDirection::Asc
            } else {
                SortDirection::Desc
            },
        }
    }

    const SIZE: SortKey = SortKey::Field(SortField::Size);
    const LENGTH: SortKey = SortKey::Meta(MetaField::Length);

    #[test]
    fn a_folder_remembers_its_sort_under_one_spelling() {
        let mut prefs = SortPrefs::default();
        prefs.set("/home/u/Docs/", pref(SIZE, false));
        assert_eq!(prefs.get("/home/u/Docs"), Some(pref(SIZE, false)));
        assert_eq!(prefs.get("/home/u/docs"), None, "POSIX keeps case");
        prefs.set("C:\\Users\\Me", pref(LENGTH, true));
        assert_eq!(prefs.get("c:/users/me/"), Some(pref(LENGTH, true)));
    }

    /// The WebView's document shape, in insertion order, and back.
    #[test]
    fn the_document_is_the_webview_shape_and_keeps_its_order() {
        let mut prefs = SortPrefs::default();
        prefs.set("/b", pref(SIZE, true));
        prefs.set("/a", pref(LENGTH, false));
        prefs.set("/b", pref(SortKey::Field(SortField::Type), true));
        let json = serde_json::to_string(&prefs).unwrap();
        assert_eq!(
            json,
            r#"{"/b":{"sortBy":"type","sortAscending":true},"/a":{"sortBy":"length","sortAscending":false}}"#
        );
        let back: SortPrefs = serde_json::from_str(&json).unwrap();
        assert_eq!(back, prefs);
    }

    /// `MAX_SORT_ENTRIES`: past 200 folders the oldest-added go first, and
    /// re-sorting a folder keeps its place (it is not refreshed).
    #[test]
    fn past_two_hundred_folders_the_oldest_added_are_dropped() {
        let mut prefs = SortPrefs::default();
        for i in 0..MAX_ENTRIES {
            prefs.set(&format!("/f{i}"), pref(SIZE, true));
        }
        prefs.set("/f0", pref(SIZE, false));
        prefs.set("/new", pref(SIZE, true));
        assert_eq!(prefs.len(), MAX_ENTRIES);
        assert_eq!(prefs.get("/f0"), None, "re-sorting kept its old place");
        assert!(prefs.get("/f1").is_some());
        assert!(prefs.get("/new").is_some());
        // A hand-grown document is cut on read too.
        let big: serde_json::Map<String, serde_json::Value> = (0..1000)
            .map(|i| {
                (
                    format!("/d{i}"),
                    serde_json::json!({"sortBy": "name", "sortAscending": true}),
                )
            })
            .collect();
        let read: SortPrefs = serde_json::from_value(serde_json::Value::Object(big)).unwrap();
        assert_eq!(read.len(), MAX_ENTRIES);
    }

    #[test]
    fn malformed_entries_and_unknown_fields_are_dropped_alone() {
        let read: SortPrefs = serde_json::from_str(
            r#"{"/ok":{"sortBy":"modified","sortAscending":false},
                "/ai":{"sortBy":"prompt","sortAscending":true},
                "/rep":{"sortBy":"plugin:test.replays:map","sortAscending":true},
                "/bad":{"sortBy":3},
                "/null":null,
                "/str":"size"}"#,
        )
        .unwrap();
        assert_eq!(read.len(), 2);
        let map = MetaField::Plugin(PluginSort::by("test.replays:map"));
        assert_eq!(read.get("/rep"), Some(pref(SortKey::Meta(map), true)));
        assert_eq!(
            read.get("/ok"),
            Some(pref(SortKey::Field(SortField::Modified), false))
        );
        assert!(serde_json::from_str::<SortPrefs>("[1,2]").is_err());
    }
}
