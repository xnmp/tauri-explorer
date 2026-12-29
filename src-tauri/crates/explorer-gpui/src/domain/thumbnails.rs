//! Tile thumbnails: what gets one, its cache key, and the bounded cache and
//! load queue (`state/thumbnail-cache.ts`, `state/thumbnail-loads.ts`).
//!
//! The thumbnail itself is `explorer-platform`'s `thumbnails` (decode,
//! resize, its disk cache and memory LRU, shared with the WebView). This
//! cache holds the decoded bitmaps the views draw. A key carries the file's
//! content version (modified time to the nanosecond, and size:
//! `thumbnailVersion`), so an edit the listing sees gives the tile a new key
//! and a fresh load (#1937), a same-second rewrite included (#2046); no
//! separate invalidation path is needed.

use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::Hash;
use std::time::{Duration, Instant};

/// A tile size tier (`THUMBNAIL_SIZE_CONFIG`): the drawn size, and the size
/// and JPEG quality the backend generates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TileSize {
    pub display: u32,
    pub generate: u32,
    pub quality: u8,
}

impl TileSize {
    /// This size, made larger for a picture whose longer side is drawn
    /// `longer_side` px, which one of this size would be blurred to (#2592).
    /// It grows in doublings, so that few sizes are made of one picture.
    pub fn sharp_at(mut self, longer_side: f32) -> Self {
        while (self.generate as f32) * MOST_ENLARGED < longer_side && self.generate < MOST_GENERATED
        {
            self.generate *= 2;
        }
        self
    }
}

/// How far a thumbnail may be enlarged before a larger one is made. The
/// usual proportions at the usual row heights stay within it: only wide
/// pictures take more, and those have few rows of pixels.
const MOST_ENLARGED: f32 = 1.25;
const MOST_GENERATED: u32 = 2048;

/// The `small` tier, the WebView's default.
pub const SMALL: TileSize = TileSize {
    display: 48,
    generate: 96,
    quality: 75,
};

/// The Tiles size setting (`thumbnailSize`, `ThumbnailSize` in
/// `domain/tile-layout.ts`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ThumbnailSize {
    #[default]
    Small,
    Medium,
    Large,
    XLarge,
}

/// A size's name in menus and pickers (`tileSizeLabels`,
/// `ContextMenu.svelte`; `view.setTileSize`).
pub fn tile_size_label(size: ThumbnailSize) -> &'static str {
    match size {
        ThumbnailSize::Small => "Small",
        ThumbnailSize::Medium => "Medium",
        ThumbnailSize::Large => "Large",
        ThumbnailSize::XLarge => "Extra Large",
    }
}

impl ThumbnailSize {
    pub const ALL: [ThumbnailSize; 4] = [
        ThumbnailSize::Small,
        ThumbnailSize::Medium,
        ThumbnailSize::Large,
        ThumbnailSize::XLarge,
    ];

    /// The stored value (`settings.json`).
    pub fn as_str(self) -> &'static str {
        match self {
            ThumbnailSize::Small => "small",
            ThumbnailSize::Medium => "medium",
            ThumbnailSize::Large => "large",
            ThumbnailSize::XLarge => "xlarge",
        }
    }

    /// A stored value; `None` for anything else (`isThumbnailSize`).
    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.as_str() == value)
    }

    /// `THUMBNAIL_SIZE_CONFIG`: the drawn size and what the backend makes.
    pub fn tile(self) -> TileSize {
        let (display, generate, quality) = match self {
            ThumbnailSize::Small => return SMALL,
            ThumbnailSize::Medium => (64, 128, 80),
            ThumbnailSize::Large => (96, 192, 85),
            ThumbnailSize::XLarge => (128, 256, 90),
        };
        TileSize {
            display,
            generate,
            quality,
        }
    }
}

/// The reserved two-line name block (13px text at line height 1.4).
pub const TILE_NAME_BLOCK: f32 = 37.0;
/// The gap between a tile's icon and its name.
pub const TILE_ICON_GAP: f32 = 4.0;
/// The tile's uniform border width (`.tile-item { border: 1px solid
/// transparent }`, `TileSurface.svelte`, #2261).
pub const TILE_BORDER: f32 = 1.0;
/// The name's own top padding inside its block (`.name-tiles {
/// padding-top: 1px }`, `EntryNameLabel.svelte:89`).
pub const TILE_NAME_PAD_TOP: f32 = 1.0;
/// One line of a tile's name: 13px at `line-height: 1.4`
/// (`EntryNameLabel.svelte:86`).
pub const TILE_NAME_LINE: f32 = 13.0 * 1.4;

/// One tile size's geometry (`tileLayout`), as the Tiles grid lays it out.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TileLayout {
    pub size: ThumbnailSize,
    /// The icon or thumbnail square and the thumbnail made for it.
    pub tile: TileSize,
    /// A grid column's width (`gridMinWidth`).
    pub min_width: f32,
    /// The gap between tiles, both axes.
    pub gap: f32,
    /// The tile's top padding: the icon's offset inside it.
    pub pad_top: f32,
    /// The tile's bottom padding, under its name block.
    pub pad_bottom: f32,
    /// The tile's side inset: its padding plus the 1px transparent side
    /// border (`.tile-item { padding: 12px 8px 10px; border: 1px solid
    /// transparent }`). The name wraps within what is left, so
    /// `photo-01.png` breaks to two lines in a narrow track and
    /// neighbouring names never touch.
    pub inset_x: f32,
    /// A tile's height: the WebView's `rowHeight` less the row gap
    /// (paddings, icon, the icon-to-name gap, the name block and the
    /// selection border).
    pub height: f32,
    /// Tiles show their names (#2226); off, a tile is its icon block alone.
    pub show_names: bool,
    /// Folders show a preview of their images (large and extra large only,
    /// like Windows Explorer).
    pub show_folder_thumbnails: bool,
}

impl TileLayout {
    /// The icon square in px.
    pub fn icon(&self) -> f32 {
        self.tile.display as f32
    }

    /// The icon-to-name gap and the name block; nothing without names.
    pub fn name_row(&self) -> f32 {
        if self.show_names {
            TILE_ICON_GAP + TILE_NAME_BLOCK
        } else {
            0.0
        }
    }

    /// The tile's own box (#2261): its 1px top and bottom borders, paddings,
    /// icon, gap and name block, matching [`TileLayout::height`].
    pub fn box_height(&self) -> f32 {
        self.pad_top + self.icon() + self.name_row() + self.pad_bottom + 2.0 * TILE_BORDER
    }

    /// The side inset in device px at `scale`, as WebKit lays it out: the
    /// padding unrounded, the 1px side border floored to the device grid
    /// (one device pixel at least, `domain::dialog::webkit_hairline`).
    pub fn inset_x_device(&self, scale: f32) -> f32 {
        let border = crate::domain::dialog::webkit_hairline(scale) * scale;
        (self.inset_x - 1.0) * scale + border
    }

    /// The row pitch: `rowHeight` (the tile's reserved height and the gap).
    pub fn row_pitch(&self) -> f32 {
        self.height + self.gap
    }
}

/// `tileLayout(size)` at the default density.
pub fn tile_layout(size: ThumbnailSize) -> TileLayout {
    tile_layout_with_density(size, false)
}

/// `tileLayout(size, compact)` (`domain/tile-layout.ts`): Compact density
/// (#1878) keeps three quarters of a tile's spacing (gap and padding), in
/// whole px; the icon, name and column widths keep their size.
pub fn tile_layout_with_density(size: ThumbnailSize, compact: bool) -> TileLayout {
    tile_layout_with(size, compact, true)
}

/// Whether a folder's tiles show their names (`showsTileNames`, #2226, #2262).
/// Hiding names is for browsing pictures: a folder without any image or video
/// keeps its names, since icons alone tell nothing apart.
/// `has_media` reads the whole listing, so it is asked only when it decides.
pub fn shows_tile_names(tile_names: bool, has_media: impl FnOnce() -> bool) -> bool {
    tile_names || !has_media()
}

/// [`tile_layout_with_density`] with the names option (#2226): without
/// names a tile has no name row, and its column is as wide as the icon plus
/// its padding and 12px of air.
pub fn tile_layout_with(size: ThumbnailSize, compact: bool, show_names: bool) -> TileLayout {
    let tile = size.tile();
    let small = size == ThumbnailSize::Small;
    let space = |px: f32| if compact { (px * 0.75).round() } else { px };
    let pad_top = space(if small { 6.0 } else { 12.0 });
    let pad_bottom = space(if small { 6.0 } else { 10.0 });
    let pad_x = space(if small { 4.0 } else { 8.0 });
    let layout = TileLayout {
        size,
        tile,
        min_width: if show_names {
            match size {
                ThumbnailSize::Small => 84.0,
                ThumbnailSize::Medium => 108.0,
                ThumbnailSize::Large => 140.0,
                ThumbnailSize::XLarge => 172.0,
            }
        } else {
            tile.display as f32 + 2.0 * pad_x + 12.0
        },
        gap: space(if small { 2.0 } else { 6.0 }),
        pad_top,
        pad_bottom,
        inset_x: pad_x + 1.0,
        height: 0.0,
        show_names,
        show_folder_thumbnails: matches!(size, ThumbnailSize::Large | ThumbnailSize::XLarge),
    };
    // `paddingY + displaySize + 4 + TILE_NAME_HEIGHT + 2`: the WebView
    // reserves 2px of selection border in the row, though the underline
    // draws 3px; the overlap falls in the bottom padding.
    TileLayout {
        height: pad_top + tile.display as f32 + layout.name_row() + pad_bottom + 2.0,
        ..layout
    }
}

/// The Images view at an Icon Size (#2442): the height its rows of photos
/// stay near (`domain::photo_rows`), without names. A thumbnail's longer
/// side is what is generated, for a landscape photo to stay sharp.
pub fn image_layout(size: ThumbnailSize) -> TileLayout {
    let (display, generate) = match size {
        ThumbnailSize::Small => (120, 288),
        ThumbnailSize::Medium => (160, 384),
        ThumbnailSize::Large => (210, 512),
        ThumbnailSize::XLarge => (280, 640),
    };
    // The rest is the tile a new entry is named in.
    const PAD: f32 = 4.0;
    TileLayout {
        size,
        tile: TileSize {
            display,
            generate,
            quality: 85,
        },
        min_width: display as f32 + 2.0 * (PAD + 1.0),
        gap: 2.0,
        pad_top: PAD,
        pad_bottom: PAD,
        inset_x: PAD + 1.0,
        height: display as f32 + 2.0 * PAD + 2.0,
        show_names: false,
        show_folder_thumbnails: false,
    }
}

impl Default for TileLayout {
    fn default() -> Self {
        tile_layout(ThumbnailSize::default())
    }
}

/// Decoded thumbnails kept (the platform's own LRU holds 512 data URIs).
pub const CAPACITY: usize = 512;
/// Full (and turned) loads in flight at once; more wait in the queue.
pub const CONCURRENT_LOADS: usize = 4;
/// Micro loads in flight at once, a pool of their own
/// (`thumbnail-loads.ts`: micro 8, full 4), so a cold folder's full loads
/// do not wait behind its micros, nor its micros behind full loads.
pub const CONCURRENT_MICRO_LOADS: usize = 8;
/// Queued loads kept. The newest requests (tiles drawn last) win: a fast
/// scroll through a big folder must not queue a load for every tile it
/// passed (`thumbnail-loads.ts` drops work for tiles that left the view).
pub const QUEUE_LIMIT: usize = 64;

/// One thumbnail: the file, its content version and the tier.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ThumbKey {
    /// Wire path.
    pub path: String,
    /// Modified time (whole seconds, then the nanoseconds past them) and
    /// size: an edit changes the key, even within one second (#2046).
    pub version: (Option<i64>, u32, u64),
    pub size: TileSize,
    pub form: ThumbForm,
}

/// Which bitmap of the file a key loads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ThumbForm {
    /// The thumbnail at the tier's size.
    #[default]
    Full,
    /// `ThumbnailImage.svelte`'s micro thumbnail: 16px, drawn pixelated
    /// while the full one loads, its load warming the full one's cache.
    Micro,
    /// A folder preview's back photo, drawn turned
    /// (`domain::folder_preview::Tilt`).
    Tilted(crate::domain::folder_preview::Tilt),
    /// The micro thumbnail of a back photo, pixelated and then turned the
    /// same way.
    TiltedMicro(crate::domain::folder_preview::Tilt),
    /// Not of a file: the tile of the folder at the key's path, whose
    /// version tells its pictures' (`FolderImages::version`).
    Folder(crate::domain::folder_tile::Art),
}

impl ThumbForm {
    /// Loaded from the micro thumbnail, in the micro pool.
    pub fn is_micro(self) -> bool {
        matches!(self, Self::Micro | Self::TiltedMicro(_))
    }
}

impl ThumbKey {
    /// The same file's micro thumbnail, turned as this one is.
    pub fn micro(&self) -> Self {
        let form = match self.form {
            ThumbForm::Tilted(t) | ThumbForm::TiltedMicro(t) => ThumbForm::TiltedMicro(t),
            _ => ThumbForm::Micro,
        };
        Self {
            form,
            ..self.clone()
        }
    }
}

/// Image extensions the backend makes thumbnails for (its
/// `SUPPORTED_EXTENSIONS`; AVIF and ICNS included).
pub fn is_thumbnailable(name: &str) -> bool {
    explorer_platform::thumbnails::is_supported_image(std::path::Path::new(name))
}

/// Videos and audio files, whose thumbnail is a frame or the cover art,
/// made by ffmpeg (`isVideoFile`, the backend's video and audio
/// extensions; `get_video_thumbnail_data`, #823).
pub fn is_media(name: &str) -> bool {
    let path = std::path::Path::new(name);
    explorer_platform::thumbnails::is_supported_video(path)
        || explorer_platform::thumbnails::is_supported_audio(path)
}

/// `isVideoMediaFile`: a video (not audio cover art) carries the video badge.
pub fn is_video(name: &str) -> bool {
    explorer_platform::thumbnails::is_supported_video(std::path::Path::new(name))
}

/// Whether a file asks for a thumbnail: images, video frames and audio
/// cover art; folders and other files keep their icon.
pub fn wants_thumbnail(name: &str, is_dir: bool) -> bool {
    !is_dir && (is_thumbnailable(name) || is_media(name))
}

/// Where one key stands.
#[derive(Debug, Clone, PartialEq)]
pub enum Slot<T> {
    Queued,
    Loading,
    Ready(T),
    /// Undecodable or gone: the tile keeps its file icon.
    Failed,
}

/// How long a drawn bitmap is safe from eviction. A view redraws every
/// visible tile each frame, so a bitmap touched this recently is on screen;
/// evicting it would only queue it again and evict the next one, forever,
/// when more than [`CAPACITY`] tiles are visible (the WebView's `<img>`
/// keeps its drawn URL whatever its cache does). The cache runs over its
/// capacity while they stay visible and shrinks back once they leave.
pub const DRAWN_GRACE: Duration = Duration::from_secs(2);

/// A finished load: the bitmaps evicted to stay within [`CAPACITY`] (their
/// GPU copies must be released too) and the viewers that asked for it.
#[derive(Debug, PartialEq)]
pub struct Finished<T, V> {
    pub evicted: Vec<T>,
    pub waiters: Vec<V>,
}

impl<T, V> Default for Finished<T, V> {
    fn default() -> Self {
        Self {
            evicted: Vec::new(),
            waiters: Vec::new(),
        }
    }
}

/// The decoded-thumbnail cache, its load queue and who waits for each load:
/// pure bookkeeping, so the eviction, scheduling and waiter rules are tested
/// here. `V` names a viewer to notify when its thumbnail lands.
#[derive(Debug)]
pub struct ThumbCache<T, V = ()> {
    slots: HashMap<ThumbKey, Slot<T>>,
    /// Settled keys and when each was last drawn, least recent first.
    order: VecDeque<(ThumbKey, Instant)>,
    /// Waiting loads, newest last.
    queue: VecDeque<ThumbKey>,
    /// In flight, full loads and micro loads ([`ThumbCache::pool`]).
    loading: [usize; 2],
    /// Viewers of queued and loading keys only: a key that leaves the queue
    /// unloaded, fails or lands takes its waiters with it.
    waiters: HashMap<ThumbKey, HashSet<V>>,
}

impl<T: Clone, V> Default for ThumbCache<T, V> {
    fn default() -> Self {
        Self {
            slots: HashMap::new(),
            order: VecDeque::new(),
            queue: VecDeque::new(),
            loading: [0; 2],
            waiters: HashMap::new(),
        }
    }
}

impl<T: Clone, V: Eq + Hash> ThumbCache<T, V> {
    /// The bitmap for `key` if it is ready (drawn at `now`); otherwise queues
    /// its load (once) and records `viewer` to notify when it lands. `None`
    /// means "draw the file icon for now".
    pub fn request(&mut self, key: &ThumbKey, viewer: V, now: Instant) -> Option<T> {
        match self.slots.get(key) {
            Some(Slot::Ready(value)) => {
                let value = value.clone();
                self.touch(key, now);
                return Some(value);
            }
            Some(Slot::Failed) => return None,
            Some(Slot::Loading) => {}
            Some(Slot::Queued) => {
                // Drawn again: move it to the front of the line.
                if let Some(i) = self.queue.iter().position(|k| k == key) {
                    let k = self.queue.remove(i).expect("queued");
                    self.queue.push_back(k);
                }
            }
            None => {
                self.slots.insert(key.clone(), Slot::Queued);
                self.queue.push_back(key.clone());
                if self.queue.len() > QUEUE_LIMIT {
                    if let Some(dropped) = self.queue.pop_front() {
                        self.slots.remove(&dropped);
                        self.waiters.remove(&dropped);
                    }
                }
            }
        }
        self.waiters.entry(key.clone()).or_default().insert(viewer);
        None
    }

    /// `key`'s pool and its limit: micro loads, or the rest.
    fn pool(key: &ThumbKey) -> (usize, usize) {
        if key.form.is_micro() {
            (1, CONCURRENT_MICRO_LOADS)
        } else {
            (0, CONCURRENT_LOADS)
        }
    }

    /// The next loads to start, newest request first, each pool up to its
    /// limit.
    pub fn start_loads(&mut self) -> Vec<ThumbKey> {
        let mut started = Vec::new();
        let mut at = self.queue.len();
        while at > 0 {
            at -= 1;
            let (pool, limit) = Self::pool(&self.queue[at]);
            if self.loading[pool] < limit {
                let key = self.queue.remove(at).expect("in the queue");
                self.slots.insert(key.clone(), Slot::Loading);
                self.loading[pool] += 1;
                started.push(key);
            }
        }
        started
    }

    /// A load ended at `now`: keep its bitmap, or remember the failure.
    /// Evicts least recently drawn bitmaps past [`CAPACITY`], but none drawn
    /// within [`DRAWN_GRACE`].
    pub fn finish(&mut self, key: ThumbKey, value: Option<T>, now: Instant) -> Finished<T, V> {
        if !matches!(self.slots.get(&key), Some(Slot::Loading)) {
            return Finished::default();
        }
        let (pool, _) = Self::pool(&key);
        self.loading[pool] = self.loading[pool].saturating_sub(1);
        self.slots.insert(
            key.clone(),
            match value {
                Some(value) => Slot::Ready(value),
                None => Slot::Failed,
            },
        );
        let waiters = self
            .waiters
            .remove(&key)
            .map(|w| w.into_iter().collect())
            .unwrap_or_default();
        self.order.push_back((key, now));
        let mut evicted = Vec::new();
        while self.order.len() > CAPACITY {
            let Some((_, drawn)) = self.order.front() else {
                break;
            };
            if now.saturating_duration_since(*drawn) < DRAWN_GRACE {
                // Least recent first: everything after it is on screen too.
                break;
            }
            if let Some(Slot::Ready(old)) = self
                .order
                .pop_front()
                .and_then(|(old, _)| self.slots.remove(&old))
            {
                evicted.push(old);
            }
        }
        Finished { evicted, waiters }
    }

    fn touch(&mut self, key: &ThumbKey, now: Instant) {
        if let Some(i) = self.order.iter().position(|(k, _)| k == key) {
            let (k, _) = self.order.remove(i).expect("present");
            self.order.push_back((k, now));
        }
    }

    /// Keys with a viewer waiting (tests, diagnostics).
    pub fn waiting(&self) -> usize {
        self.waiters.len()
    }

    /// Settled keys held, ready or failed.
    pub fn settled(&self) -> usize {
        self.order.len()
    }

    pub fn slot(&self, key: &ThumbKey) -> Option<&Slot<T>> {
        self.slots.get(key)
    }

    /// The ready bitmaps for `path` at any version, micro thumbnails
    /// aside (tests, diagnostics).
    pub fn ready_for_path(&self, path: &str) -> Vec<(&ThumbKey, &T)> {
        self.slots
            .iter()
            .filter_map(|(k, s)| match s {
                Slot::Ready(v) if k.path == path && !k.form.is_micro() => Some((k, v)),
                _ => None,
            })
            .collect()
    }

    pub fn loading(&self) -> usize {
        self.loading.iter().sum()
    }

    pub fn queued(&self) -> usize {
        self.queue.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> Instant {
        Instant::now()
    }

    fn key(name: &str, mtime: i64) -> ThumbKey {
        ThumbKey {
            path: format!("/p/{name}"),
            version: (Some(mtime), 0, 10),
            size: SMALL,
            form: ThumbForm::Full,
        }
    }

    /// Requests `k` and, if a load starts, finishes every started load with
    /// `value` at `at`, collecting what was evicted.
    fn load(cache: &mut ThumbCache<usize>, k: &ThumbKey, value: usize, at: Instant) -> Vec<usize> {
        cache.request(k, (), at);
        cache
            .start_loads()
            .into_iter()
            .flat_map(|started| cache.finish(started, Some(value), at).evicted)
            .collect()
    }

    #[test]
    fn each_size_has_its_webview_geometry_and_only_big_tiles_preview_folders() {
        let rows: Vec<(&str, u32, u32, u8, f32, f32, bool)> = ThumbnailSize::ALL
            .into_iter()
            .map(|s| {
                let l = tile_layout(s);
                (
                    s.as_str(),
                    l.tile.display,
                    l.tile.generate,
                    l.tile.quality,
                    l.min_width,
                    l.gap,
                    l.show_folder_thumbnails,
                )
            })
            .collect();
        assert_eq!(
            rows,
            [
                ("small", 48, 96, 75, 84.0, 2.0, false),
                ("medium", 64, 128, 80, 108.0, 6.0, false),
                ("large", 96, 192, 85, 140.0, 6.0, true),
                ("xlarge", 128, 256, 90, 172.0, 6.0, true),
            ]
        );
        // The backend makes twice the drawn size: a sharp HiDPI picture
        // that still fits the square it is drawn in (`2cfaa5671`).
        for s in ThumbnailSize::ALL {
            assert_eq!(s.tile().generate, 2 * s.tile().display);
            assert_eq!(ThumbnailSize::parse(s.as_str()), Some(s));
        }
        assert_eq!(ThumbnailSize::parse("huge"), None);
        assert_eq!(ThumbnailSize::parse(""), None);
        assert_eq!(
            ThumbnailSize::parse("Small"),
            None,
            "stored values are lowercase"
        );
        // `rowHeight - gap` (`tile-layout.ts`): paddingY + icon + 4 +
        // the two-line name + 2. The parity report measured a row pitch of
        // 105 design px in the WebView and 100 here before the bottom
        // padding was counted.
        let small = tile_layout(ThumbnailSize::Small);
        assert_eq!(small.height, (6.0 + 6.0) + 48.0 + 4.0 + 37.0 + 2.0);
        assert_eq!(small.height + small.gap, 105.0);
        let large = tile_layout(ThumbnailSize::Large);
        assert_eq!(large.height, (12.0 + 10.0) + 96.0 + 4.0 + 37.0 + 2.0);
        // Padding 4px (small) or 8px a side, plus the 1px side border.
        assert_eq!(small.inset_x, 5.0);
        assert_eq!(large.inset_x, 9.0);
        assert_eq!(TileLayout::default().size, ThumbnailSize::Small);
    }

    /// #2226 (`tile-layout.test.ts`): without names a tile is its icon
    /// block alone: no name row or icon-to-name gap in its height, and
    /// columns only as wide as the icon, its padding and 12px of air. The
    /// icon, paddings and gap are the shown layout's.
    #[test]
    fn hidden_names_drop_the_name_row_and_narrow_the_columns() {
        let small = tile_layout_with(ThumbnailSize::Small, false, false);
        assert!(!small.show_names);
        assert_eq!((small.height, small.min_width), (12.0 + 48.0 + 2.0, 68.0));
        let medium = tile_layout_with(ThumbnailSize::Medium, false, false);
        assert_eq!((medium.height, medium.min_width), (22.0 + 64.0 + 2.0, 92.0));
        let compact = tile_layout_with(ThumbnailSize::Medium, true, false);
        assert_eq!(
            (compact.height, compact.min_width, compact.gap),
            (17.0 + 64.0 + 2.0, 88.0, 5.0)
        );
        for size in ThumbnailSize::ALL {
            let (shown, hidden) = (
                tile_layout_with(size, false, true),
                tile_layout_with(size, false, false),
            );
            assert_eq!(shown, tile_layout(size), "names show by default");
            assert!(hidden.min_width < shown.min_width && hidden.height < shown.height);
            assert_eq!(
                (hidden.tile, hidden.gap, hidden.pad_top, hidden.inset_x),
                (shown.tile, shown.gap, shown.pad_top, shown.inset_x)
            );
            // The box matches the reserved height (`border: 1px solid transparent`).
            assert_eq!(hidden.box_height(), hidden.height);
            assert_eq!(shown.box_height(), shown.height);
        }
        // #2262: names hide only when the setting is off and the folder has media.
        assert!(shows_tile_names(true, || true));
        assert!(shows_tile_names(true, || false));
        assert!(shows_tile_names(false, || false));
        assert!(!shows_tile_names(false, || true));
    }

    /// PIX-2(s), PIX-3(s): WebKit lays a tile's side inset out as its
    /// padding unrounded and its 1px border floored to the device grid, so
    /// a Large tile's label at 140% starts 11.2 + 1 = 12.2 device px in
    /// where a rounded 9 * 1.4 = 13 made every label 1.6px narrower, and
    /// `photo-11.png` wrapped (preview-tiles-image, images-tiles-narrow).
    #[test]
    fn a_tiles_side_inset_is_its_padding_plus_a_device_pixel_border() {
        let large = tile_layout(ThumbnailSize::Large);
        let small = tile_layout(ThumbnailSize::Small);
        for (layout, scale, want) in [
            (&large, 1.0, 9.0),
            (&large, 1.4, 8.0 * 1.4 + 1.0),
            (&large, 2.0, 8.0 * 2.0 + 2.0),
            (&small, 1.25, 4.0 * 1.25 + 1.0),
            (&small, 0.8, 4.0 * 0.8 + 1.0),
        ] {
            let got = layout.inset_x_device(scale);
            assert!((got - want).abs() < 1e-4, "{scale}: {got} vs {want}");
        }
    }

    /// #2261: a tile's box is `border 1px + padding + icon + 4 + 37 +
    /// padding + border 1px` (`TileSurface.svelte`), matching `height`.
    #[test]
    fn a_tiles_box_counts_its_top_and_bottom_border() {
        let small = tile_layout(ThumbnailSize::Small);
        assert_eq!(
            small.box_height(),
            1.0 + 6.0 + 48.0 + 4.0 + 37.0 + 6.0 + 1.0
        );
        assert_eq!(small.box_height(), 103.0);
        assert_eq!(small.row_pitch(), 105.0);
        let medium = tile_layout(ThumbnailSize::Medium);
        assert_eq!(medium.box_height(), 129.0);
        assert_eq!(medium.row_pitch(), 135.0);
    }

    #[test]
    fn another_size_is_another_key_so_a_resize_loads_anew() {
        let mut cache = ThumbCache::<u8>::default();
        let small = key("a.png", 1);
        cache.request(&small, (), now());
        let k = cache.start_loads().remove(0);
        cache.finish(k, Some(1), now());
        let large = ThumbKey {
            size: ThumbnailSize::Large.tile(),
            ..small.clone()
        };
        assert_eq!(
            cache.request(&large, (), now()),
            None,
            "made again at 192px"
        );
        assert_eq!(cache.request(&small, (), now()), Some(1));
    }

    #[test]
    fn videos_and_audio_get_frames_and_only_videos_a_badge() {
        assert!(wants_thumbnail("clip.MP4", false));
        assert!(wants_thumbnail("song.mp3", false), "cover art");
        assert!(wants_thumbnail("photo.png", false));
        assert!(
            !wants_thumbnail("clip.mp4", true),
            "a folder named like a video"
        );
        assert!(!wants_thumbnail("notes.txt", false));
        assert!(is_media("clip.webm") && is_media("song.flac"));
        assert!(!is_media("photo.png"));
        assert!(is_video("clip.mkv") && !is_video("song.mp3") && !is_video("photo.png"));
    }

    #[test]
    fn images_get_thumbnails_and_other_files_do_not() {
        for name in [
            "a.png", "B.JPG", "c.jpeg", "d.webp", "e.gif", "f.bmp", "g.avif", "h.icns",
        ] {
            assert!(is_thumbnailable(name), "{name}");
        }
        for name in ["a.txt", "b.svg", "c", ".png.txt", "movie.mp4"] {
            assert!(!is_thumbnailable(name), "{name}");
        }
    }

    #[test]
    fn a_request_queues_once_and_loads_start_newest_first_within_the_limit() {
        let mut cache = ThumbCache::<u8>::default();
        for i in 0..6 {
            assert_eq!(cache.request(&key(&format!("{i}.png"), 1), (), now()), None);
        }
        assert_eq!(
            cache.request(&key("0.png", 1), (), now()),
            None,
            "drawn again: front of the line"
        );
        let started = cache.start_loads();
        assert_eq!(started.len(), CONCURRENT_LOADS);
        assert_eq!(started[0], key("0.png", 1));
        assert_eq!(started[1], key("5.png", 1));
        assert!(cache.start_loads().is_empty(), "at the limit");
        cache.finish(started[0].clone(), Some(7), now());
        assert_eq!(cache.request(&key("0.png", 1), (), now()), Some(7));
        assert_eq!(cache.start_loads().len(), 1, "a freed slot starts the next");
    }

    /// A cold folder asks for many micro thumbnails and, as they settle,
    /// the full ones: each kind loads in its own pool, so neither waits
    /// for the other's slots.
    #[test]
    fn micro_and_full_loads_fill_pools_of_their_own() {
        let mut cache = ThumbCache::<u8>::default();
        for i in 0..12 {
            let k = key(&format!("{i}.png"), 1);
            cache.request(&k, (), now());
            cache.request(&k.micro(), (), now());
        }
        let started = cache.start_loads();
        let micros = started
            .iter()
            .filter(|k| k.form == ThumbForm::Micro)
            .count();
        assert_eq!(micros, CONCURRENT_MICRO_LOADS);
        assert_eq!(started.len() - micros, CONCURRENT_LOADS);
        assert!(cache.start_loads().is_empty(), "both pools full");
        let micro = started.iter().find(|k| k.form == ThumbForm::Micro).unwrap();
        cache.finish(micro.clone(), Some(1), now());
        let next = cache.start_loads();
        assert_eq!(next.len(), 1, "a freed micro slot starts a micro");
        assert_eq!(next[0].form, ThumbForm::Micro);
        assert_eq!(cache.loading(), CONCURRENT_LOADS + CONCURRENT_MICRO_LOADS);
    }

    #[test]
    fn an_edit_gives_a_new_key_so_the_old_bitmap_is_never_shown_for_it() {
        let mut cache = ThumbCache::<u8>::default();
        cache.request(&key("a.png", 1), (), now());
        let k = cache.start_loads().remove(0);
        cache.finish(k, Some(1), now());
        assert_eq!(cache.request(&key("a.png", 1), (), now()), Some(1));
        assert_eq!(
            cache.request(&key("a.png", 2), (), now()),
            None,
            "the edited file loads again"
        );
    }

    #[test]
    fn failures_stick_and_are_not_retried() {
        let mut cache = ThumbCache::<u8>::default();
        cache.request(&key("bad.png", 1), (), now());
        let k = cache.start_loads().remove(0);
        cache.finish(k.clone(), None, now());
        assert_eq!(cache.request(&k, (), now()), None);
        assert!(cache.start_loads().is_empty());
        assert_eq!(cache.slot(&k), Some(&Slot::Failed));
    }

    #[test]
    fn the_queue_drops_the_oldest_requests_past_its_limit() {
        let mut cache = ThumbCache::<u8>::default();
        for i in 0..QUEUE_LIMIT + 10 {
            cache.request(&key(&format!("{i}.png"), 1), (), now());
        }
        assert_eq!(cache.queued(), QUEUE_LIMIT);
        assert_eq!(
            cache.slot(&key("0.png", 1)),
            None,
            "dropped, so it can queue again"
        );
    }

    #[test]
    fn settled_entries_are_bounded_least_recently_drawn_first() {
        let mut cache = ThumbCache::<usize>::default();
        let long_ago = now();
        let mut evicted = Vec::new();
        for i in 0..CAPACITY {
            evicted.extend(load(&mut cache, &key(&format!("{i}.png"), 1), i, long_ago));
        }
        let later = long_ago + DRAWN_GRACE;
        // Drawn again: no longer the least recent.
        assert_eq!(cache.request(&key("0.png", 1), (), later), Some(0));
        for i in CAPACITY..CAPACITY + 5 {
            evicted.extend(load(&mut cache, &key(&format!("{i}.png"), 1), i, later));
        }
        assert_eq!(evicted, [1, 2, 3, 4, 5], "evicted bitmaps are handed back");
        assert_eq!(cache.slot(&key("1.png", 1)), None);
        assert_eq!(cache.settled(), CAPACITY);
        assert!(matches!(cache.slot(&key("0.png", 1)), Some(Slot::Ready(0))));
    }

    #[test]
    fn bitmaps_on_screen_are_never_evicted_even_past_capacity() {
        // More tiles visible than the cache holds: each frame draws them all.
        // Evicting a drawn one queues it again, which evicts the next, and
        // the view reloads forever (review of a29970c79..53805a947).
        let visible: Vec<ThumbKey> = (0..CAPACITY + 40)
            .map(|i| key(&format!("{i}.png"), 1))
            .collect();
        let mut cache = ThumbCache::<usize>::default();
        let mut t = now();
        let mut loads = 0;
        for _frame in 0..200 {
            for k in &visible {
                cache.request(k, (), t);
            }
            for started in cache.start_loads() {
                loads += 1;
                assert!(
                    cache.finish(started, Some(0), t).evicted.is_empty(),
                    "a drawn bitmap was evicted"
                );
            }
            t += Duration::from_millis(16);
        }
        assert_eq!(loads, visible.len(), "each visible tile loads once");
        assert!(visible
            .iter()
            .all(|k| matches!(cache.slot(k), Some(Slot::Ready(_)))));

        // Scrolled away: the next load trims back to capacity.
        let later = t + DRAWN_GRACE;
        let evicted = load(&mut cache, &key("next.png", 1), 1, later);
        assert_eq!(evicted.len(), visible.len() + 1 - CAPACITY);
        assert_eq!(cache.settled(), CAPACITY);
    }

    #[test]
    fn waiters_are_notified_once_and_never_kept_for_keys_that_will_not_land() {
        let mut cache = ThumbCache::<u8, &str>::default();
        let k = key("a.png", 1);
        cache.request(&k, "left", now());
        cache.request(&k, "right", now());
        cache.request(&k, "left", now());
        let started = cache.start_loads().remove(0);
        cache.request(&k, "late", now());
        let mut waiters = cache.finish(started, Some(1), now()).waiters;
        waiters.sort();
        assert_eq!(waiters, ["late", "left", "right"]);
        assert_eq!(cache.waiting(), 0);

        // A failed key never lands, so nobody waits on it.
        let bad = key("bad.png", 1);
        cache.request(&bad, "v", now());
        let started = cache.start_loads().remove(0);
        cache.finish(started, None, now());
        cache.request(&bad, "v", now());
        assert_eq!(cache.waiting(), 0, "no waiter on a failed key");

        // A key pushed out of the queue (or superseded by an edit, which
        // leaves the old key to age out) takes its waiters with it.
        let mut cache = ThumbCache::<u8, usize>::default();
        for i in 0..QUEUE_LIMIT * 3 {
            cache.request(&key(&format!("{i}.png"), 1), i, now());
        }
        assert_eq!(cache.waiting(), QUEUE_LIMIT);
    }

    #[test]
    fn a_stale_finish_is_ignored() {
        let mut cache = ThumbCache::<u8>::default();
        assert_eq!(
            cache.finish(key("never.png", 1), Some(1), now()),
            Finished::default()
        );
        assert_eq!(cache.slot(&key("never.png", 1)), None);
        assert_eq!(cache.loading(), 0);
    }
}
