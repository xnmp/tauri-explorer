//! What the Images view knows of a folder's photos (#2467): the size and
//! date each one's header gave, and the order the view shows them in. That
//! sort is the view's own, remembered by folder apart from Details' one:
//! newest photo first until the user picks another.

use std::cmp::Ordering;
use std::collections::HashMap;

use explorer_core::{DirArena, RowRef, SortDirection, SortField};
use explorer_platform::files::photo_info::PhotoInfo;

use crate::domain::file_types::extension;
use crate::domain::image_resolution::Key;
use crate::domain::photo_rows::{self, Photo};
use crate::domain::sort_prefs::{SortKey, SortPref};

const NEWEST: SortPref = SortPref {
    key: SortKey::Taken,
    direction: SortDirection::Desc,
};

/// The most photos remembered beside the open folder's.
const KEPT: usize = 20_000;

#[derive(Debug, Clone, Default)]
pub struct Photos {
    read: HashMap<Key, PhotoInfo>,
    sorts: HashMap<String, SortPref>,
}

/// `row` at its content version.
fn key(row: RowRef<'_>) -> Key {
    Key {
        path: row.path_wire(),
        version: (row.mtime_secs(), row.mtime_subsec_nanos(), row.size()),
    }
}

/// A file's modified time on the local clock, as a camera records it.
fn modified(row: RowRef<'_>) -> Option<i64> {
    let utc = chrono::DateTime::from_timestamp(row.mtime_secs()?, 0)?;
    let local = utc.with_timezone(&chrono::Local).naive_local();
    Some(local.and_utc().timestamp())
}

/// Whether a sort by `key` puts photos under day headings.
fn by_day(key: SortKey) -> bool {
    matches!(key, SortKey::Taken | SortKey::Field(SortField::Modified))
}

impl Photos {
    /// The sort of the photos in `folder`.
    pub fn sort(&self, folder: &str) -> SortPref {
        self.sorts.get(folder).copied().unwrap_or(NEWEST)
    }

    pub fn set_sort(&mut self, folder: &str, pref: SortPref) {
        self.sorts.insert(folder.to_string(), pref);
    }

    /// Sorting by `key`: dates newest first and the rest ascending, and the
    /// same key again the other way round.
    pub fn clicked(&self, folder: &str, key: SortKey) -> SortPref {
        let direction = match by_day(key) {
            true => SortDirection::Desc,
            false => SortDirection::Asc,
        };
        let first = SortPref { key, direction };
        if self.sort(folder) != first {
            return first;
        }
        let direction = match direction {
            SortDirection::Asc => SortDirection::Desc,
            SortDirection::Desc => SortDirection::Asc,
        };
        SortPref { key, direction }
    }

    /// Keeps what was read of photos.
    pub fn insert(&mut self, read: impl IntoIterator<Item = (Key, PhotoInfo)>) {
        self.read.extend(read);
    }

    /// Another folder opened: what was read of others is kept for a return
    /// to them, until it is [`KEPT`].
    pub fn trim(&mut self) {
        if self.read.len() > KEPT {
            self.read = HashMap::new();
        }
    }

    /// The key to read `row` under, unless it was.
    pub fn unread(&self, row: RowRef<'_>) -> Option<Key> {
        Some(key(row)).filter(|key| !self.read.contains_key(key))
    }

    /// The date the photo sorts and groups by: when it was taken, or where
    /// the file does not tell (or was not read yet), when it was modified.
    fn date(&self, row: RowRef<'_>, by: SortKey) -> Option<i64> {
        (by == SortKey::Taken)
            .then(|| self.read.get(&key(row))?.taken)
            .flatten()
            .or_else(|| modified(row))
    }

    /// `row` as the layout takes it, in `folder`'s sort.
    pub fn photo(&self, row: RowRef<'_>, folder: &str) -> Photo {
        let by = self.sort(folder).key;
        let size = self.read.get(&key(row)).and_then(|info| info.size);
        Photo {
            path: row.path_wire(),
            ratio: photo_rows::ratio(size),
            size,
            day: (by_day(by).then(|| self.date(row, by)).flatten()).and_then(photo_rows::day_of),
        }
    }

    /// Whether `folder`'s photos sit under day headings.
    pub fn groups_by_day(&self, folder: &str) -> bool {
        by_day(self.sort(folder).key)
    }

    /// Puts `images`, in name order, in `folder`'s sort. Equal ones stay by
    /// `name`, and undated ones come last either way.
    pub fn order(
        &self,
        images: &mut [u32],
        arena: &DirArena,
        folder: &str,
        name: impl Fn(u32) -> String,
    ) {
        let SortPref { key: by, direction } = self.sort(folder);
        let flip = |ordering: Ordering| match direction {
            SortDirection::Asc => ordering,
            SortDirection::Desc => ordering.reverse(),
        };
        let row = |i: u32| arena.row_unchecked(i);
        match by {
            SortKey::Field(SortField::Size) => {
                images.sort_by(|&a, &b| flip(row(a).size().cmp(&row(b).size())));
            }
            SortKey::Field(SortField::Type) => {
                let mut typed: Vec<(String, u32)> =
                    (images.iter()).map(|&i| (extension(&name(i)), i)).collect();
                typed.sort_by(|a, b| flip(a.0.cmp(&b.0)));
                for (slot, (_, i)) in images.iter_mut().zip(typed) {
                    *slot = i;
                }
            }
            by if by_day(by) => {
                let mut dated: Vec<(Option<i64>, u32)> =
                    images.iter().map(|&i| (self.date(row(i), by), i)).collect();
                dated.sort_by(|a, b| match (a.0, b.0) {
                    (Some(a), Some(b)) => flip(a.cmp(&b)),
                    (a, b) => b.is_some().cmp(&a.is_some()),
                });
                for (slot, (_, i)) in images.iter_mut().zip(dated) {
                    *slot = i;
                }
            }
            _ if direction == SortDirection::Desc => images.reverse(),
            _ => {}
        }
    }
}
