//! Preview pane rules. Ports of `src/lib/domain/preview-kind.ts`
//! (classification), `csv-preview.ts`, `preview-pane-position.ts`,
//! `preview-size.ts`, the text bounds in `state/preview-content.ts`, the
//! info rows in `components/PreviewPane.svelte`, the fullscreen keys in
//! `image-viewer-zoom.ts::fullscreenKeyAction` and
//! `file-list-navigation.ts::siblingFileIndex`.

use crate::domain::file_types::{self, extension, IconCategory};
use crate::domain::format::format_size;
use crate::domain::marquee::Rect;
use crate::domain::pane_tree::Side;

// ── Classification ────────────────────────────────────────────────────────

/// What the preview shows for a file, by precedence (`classifyPreview`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewKind {
    Directory,
    Zip,
    Pdf,
    Video,
    Image,
    /// Audio with embedded cover art (the WebView extracts a frame).
    AudioCover,
    Csv,
    Html,
    Markdown,
    Code,
    Text,
    Unsupported,
}

impl PreviewKind {
    /// Shows a picture with pixel dimensions in the info rows.
    pub fn is_image(self) -> bool {
        matches!(self, PreviewKind::Image | PreviewKind::AudioCover)
    }

    /// Reflowing text: fullscreen scrolls it with Up/Down.
    pub fn is_text(self) -> bool {
        matches!(
            self,
            PreviewKind::Markdown | PreviewKind::Code | PreviewKind::Text
        )
    }

    /// Double-clicking the pane may enter fullscreen: a folder or archive
    /// listing gains nothing from it (`paneFullscreenable`, #2197).
    pub fn pane_fullscreenable(self) -> bool {
        !matches!(self, PreviewKind::Directory | PreviewKind::Zip)
    }

    /// Read through the bounded text reader.
    pub fn reads_text(self) -> bool {
        self.is_text() || matches!(self, PreviewKind::Csv | PreviewKind::Html)
    }
}

pub fn classify(name: &str, is_dir: bool) -> PreviewKind {
    if is_dir {
        return PreviewKind::Directory;
    }
    let ext = extension(name);
    match ext.as_str() {
        "zip" => return PreviewKind::Zip,
        "pdf" => return PreviewKind::Pdf,
        _ => {}
    }
    if file_types::is_video(&ext) {
        return PreviewKind::Video;
    }
    if file_types::is_thumbnail_image(&ext) || ext == "svg" {
        return PreviewKind::Image;
    }
    if file_types::is_audio(&ext) {
        return PreviewKind::AudioCover;
    }
    if file_types::is_text_file(name, false) {
        return match ext.as_str() {
            "html" | "htm" => PreviewKind::Html,
            "csv" => PreviewKind::Csv,
            "md" | "markdown" => PreviewKind::Markdown,
            _ if file_types::icon_category(name, false) == IconCategory::Code => PreviewKind::Code,
            _ => PreviewKind::Text,
        };
    }
    PreviewKind::Unsupported
}

// ── Dock position and size ────────────────────────────────────────────────

/// The edge the preview docks to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DockPosition {
    Right,
    Bottom,
    Top,
}

impl DockPosition {
    /// The sides of the panes it can stand on.
    pub const SIDES: [Side; 3] = [Side::Right, Side::Down, Side::Up];

    /// The dock on `side` of the panes; there is none on the left.
    pub fn on(side: Side) -> Option<DockPosition> {
        match side {
            Side::Left => None,
            Side::Right => Some(DockPosition::Right),
            Side::Up => Some(DockPosition::Top),
            Side::Down => Some(DockPosition::Bottom),
        }
    }

    pub fn is_vertical(self) -> bool {
        self != DockPosition::Right
    }
}

/// The persisted dock setting: an edge, or Auto (picked from window shape).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DockMode {
    Right,
    Bottom,
    Top,
    Auto,
}

impl From<DockPosition> for DockMode {
    fn from(position: DockPosition) -> DockMode {
        match position {
            DockPosition::Right => DockMode::Right,
            DockPosition::Bottom => DockMode::Bottom,
            DockPosition::Top => DockMode::Top,
        }
    }
}

impl DockMode {
    pub fn label(self) -> &'static str {
        match self {
            DockMode::Right => "Right",
            DockMode::Bottom => "Bottom",
            DockMode::Top => "Top",
            DockMode::Auto => "Auto",
        }
    }

    /// Malformed values fall back to Right (`normalizePreviewPanePositionMode`).
    pub fn parse(value: &str) -> DockMode {
        match value {
            "bottom" => DockMode::Bottom,
            "top" => DockMode::Top,
            "auto" => DockMode::Auto,
            _ => DockMode::Right,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            DockMode::Right => "right",
            DockMode::Bottom => "bottom",
            DockMode::Top => "top",
            DockMode::Auto => "auto",
        }
    }

    /// right → bottom → top → auto → right.
    pub fn cycle(self) -> DockMode {
        match self {
            DockMode::Right => DockMode::Bottom,
            DockMode::Bottom => DockMode::Top,
            DockMode::Top => DockMode::Auto,
            DockMode::Auto => DockMode::Right,
        }
    }

    /// The concrete edge for a window of this size.
    pub fn resolve(self, window_width: f32, window_height: f32) -> DockPosition {
        match self {
            DockMode::Right => DockPosition::Right,
            DockMode::Bottom => DockPosition::Bottom,
            DockMode::Top => DockPosition::Top,
            DockMode::Auto => auto_dock(window_width, window_height),
        }
    }
}

/// Auto dock: wide → right, tall and narrow → top, otherwise bottom.
/// Unlaid-out (non-positive or non-finite) sizes give Right.
pub fn auto_dock(width: f32, height: f32) -> DockPosition {
    if !(width > 0.0 && height > 0.0 && width.is_finite() && height.is_finite()) {
        return DockPosition::Right;
    }
    let aspect = width / height;
    if aspect >= 1.3 {
        DockPosition::Right
    } else if aspect <= 0.6 {
        DockPosition::Top
    } else {
        DockPosition::Bottom
    }
}

/// The file area a top or bottom dock always leaves (#699), and the least
/// height it takes itself, in design px.
pub const DOCK_FILE_FLOOR: f32 = 120.0;
pub const DOCK_LEAST: f32 = 4.0;

/// The box a dock at `position` takes of `area`, `gap` from the panes it
/// shares it with. `size`, its width or height, is what it asks for.
pub fn dock_box(area: &Rect, position: DockPosition, size: f32, gap: f32, scale: f32) -> Rect {
    let left = area.height() - gap - DOCK_FILE_FLOOR * scale;
    let height = size.min(left.max(DOCK_LEAST * scale));
    match position {
        DockPosition::Right => Rect {
            left: area.right - size,
            ..*area
        },
        DockPosition::Bottom => Rect {
            top: area.bottom - height,
            ..*area
        },
        DockPosition::Top => Rect {
            bottom: area.top + height,
            ..*area
        },
    }
}

pub const DEFAULT_DOCK_WIDTH: f32 = 280.0;
pub const DEFAULT_DOCK_HEIGHT: f32 = 240.0;
const WIDTH_RANGE: (f32, f32) = (160.0, 600.0);
const HEIGHT_RANGE: (f32, f32) = (120.0, 600.0);

/// Clamps a size for the dimension `position` resizes (width at the right,
/// height at top/bottom). Non-finite input gives the default.
pub fn clamp_dock_size(position: DockPosition, value: f32) -> f32 {
    let ((min, max), default) = if position.is_vertical() {
        (HEIGHT_RANGE, DEFAULT_DOCK_HEIGHT)
    } else {
        (WIDTH_RANGE, DEFAULT_DOCK_WIDTH)
    };
    if !value.is_finite() {
        return default;
    }
    value.clamp(min, max)
}

/// The displayed size of an image in `area` (`max-width/max-height: 100%;
/// object-fit: contain`): scaled down to fit, never up. Degenerate input
/// gives zero.
pub fn fit_image(image: (f32, f32), area: (f32, f32)) -> (f32, f32) {
    let (iw, ih) = image;
    let (aw, ah) = (area.0.max(0.0), area.1.max(0.0));
    if !(iw > 0.0 && ih > 0.0 && iw.is_finite() && ih.is_finite()) {
        return (0.0, 0.0);
    }
    let scale = (aw / iw).min(ah / ih).min(1.0);
    (iw * scale, ih * scale)
}

// ── The large card (#2435, #2479) ───────────────────────────────────────────

/// The least a large preview card is: room for its close button and zoom
/// readout, and no jumping about between small files.
pub const CARD_MIN: (f32, f32) = (480.0, 320.0);
/// Beside a picture on each side: the close button's column.
pub const CARD_PICTURE_MARGIN: f32 = 52.0;
/// The most characters a Markdown page is wide.
pub const CARD_PAGE_COLUMNS: usize = 96;

/// The large card's size for what it shows (`None`: something that takes
/// whatever room there is), never past `room`.
pub fn card_size(content: Option<(f32, f32)>, room: (f32, f32)) -> (f32, f32) {
    let (w, h) = content.unwrap_or(room);
    (w.max(CARD_MIN.0).min(room.0), h.max(CARD_MIN.1).min(room.1))
}

/// A picture of `natural` size fitted in `room`, zoomed, with its margins.
pub fn card_picture(natural: (f32, f32), zoom: f32, room: (f32, f32)) -> (f32, f32) {
    let (w, h) = fit_image(natural, room);
    let margins = 2.0 * CARD_PICTURE_MARGIN;
    (w * zoom + margins, h * zoom + margins)
}

/// The columns a monospace `line` takes: a tab up to eight, wide scripts
/// and emoji two each.
fn columns(line: &str) -> usize {
    line.chars()
        .map(|c| match c {
            '\t' => 8,
            '\u{1100}'.. => 2,
            _ => 1,
        })
        .sum()
}

/// The columns and rows of `text` wrapped at `max` columns.
pub fn text_extent(text: &str, max: usize) -> (usize, usize) {
    let max = max.max(1);
    text.split('\n')
        .map(columns)
        .fold((0, 0), |(wide, rows), n| {
            (wide.max(n.min(max)), rows + n.div_ceil(max).max(1))
        })
}

/// About how many lines of body text a Markdown page `max` columns wide is
/// tall, rather over than under. `None` with a picture in it, whose size
/// only its layout knows.
pub fn markdown_lines(source: &str, max: usize) -> Option<f32> {
    if source.contains("![") || source.contains("<img") {
        return None;
    }
    let max = max.max(1);
    let lines = source.lines().map(|line| {
        let rows = columns(line).div_ceil(max).max(1) as f32;
        match line.trim_start().chars().next() {
            None => 0.6,
            Some('#') => rows * 1.5 + 1.0,
            Some('|') => rows + 0.9,
            Some(_) => rows + 0.2,
        }
    });
    Some(lines.sum())
}

// ── Image renditions (#1054, `domain/preview-rendition.ts`) ─────────────────

/// Rendition edges the pane requests, smallest first (the backend clamps to
/// 256–4096). Quantised so resizing the pane does not keep making new ones.
pub const RENDITION_EDGE_BUCKETS: [u32; 3] = [1024, 2048, 3072];
/// Used before the surface has been laid out (or reports nonsense).
pub const DEFAULT_RENDITION_EDGE: u32 = 2048;

/// The longest rendition edge, in device pixels, worth requesting for a
/// `width`×`height` surface (logical pixels) at `scale` device pixels per
/// logical pixel: the smallest bucket covering its longest edge, capped at
/// the largest bucket (`renditionMaxEdge`).
pub fn rendition_max_edge(width: f32, height: f32, scale: f32) -> u32 {
    let positive = |v: f32| if v.is_finite() && v > 0.0 { v } else { 0.0 };
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let needed = positive(width).max(positive(height)) * scale;
    if needed <= 0.0 {
        return DEFAULT_RENDITION_EDGE;
    }
    let largest = RENDITION_EDGE_BUCKETS[RENDITION_EDGE_BUCKETS.len() - 1];
    RENDITION_EDGE_BUCKETS
        .into_iter()
        .find(|&edge| edge as f32 >= needed)
        .unwrap_or(largest)
}

/// Whether the backend can ever make a rendition of `path` (its
/// `RENDITION_EXTENSIONS`; `mayHaveRendition`). GIF, SVG, AVIF and the rest
/// are always their own original, and virtual paths have no file.
pub fn may_have_rendition(path: &str) -> bool {
    if path.contains("://") {
        return false;
    }
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    match name.rfind('.') {
        Some(dot) if dot > 0 => matches!(
            name[dot + 1..].to_ascii_lowercase().as_str(),
            "jpg" | "jpeg" | "png" | "webp" | "bmp"
        ),
        _ => false,
    }
}

/// Whether asking for a rendition can pay off: a supported format whose
/// header (when known) is larger than `max_edge`. A smaller image is its own
/// original, so the request is skipped rather than queued behind a decode.
pub fn wants_rendition(path: &str, pixels: Option<(u32, u32)>, max_edge: u32) -> bool {
    may_have_rendition(path) && pixels.is_none_or(|(w, h)| w.max(h) > max_edge)
}

// ── Text bounds ───────────────────────────────────────────────────────────

/// Bytes the preview reads from a text file (512 KB).
pub const TEXT_READ_LIMIT: u64 = 524_288;
/// Lines shown for text/code/markdown.
pub const LINE_LIMIT: usize = 200;
/// CSV data rows shown.
pub const CSV_ROW_LIMIT: usize = 200;
/// Markdown at or above this many characters shows as plain text.
pub const MARKDOWN_RENDER_LIMIT: usize = 200_000;

/// A preview that shows only the first part of its file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Truncated {
    /// Lines or rows in what was read; 0 when the preview shows all of it.
    pub total: usize,
    pub unit: &'static str,
    /// The file was larger than the read limit, so only its start was read
    /// and `total` counts that start alone (#2231).
    pub cut: bool,
}

impl Truncated {
    /// "Showing first 200 of 1,234 lines", or for a cut file with nothing
    /// more to count, "Showing the first 512 KB of this file".
    pub fn note(&self) -> String {
        if self.total == 0 {
            return format!(
                "Showing the first {} KB of this file",
                TEXT_READ_LIMIT / 1024
            );
        }
        format!(
            "Showing first {LINE_LIMIT} of {}{} {}",
            if self.cut { "more than " } else { "" },
            group_thousands(self.total),
            self.unit
        )
    }
}

/// "1234567" → "1,234,567" (`toLocaleString` in en-US).
pub fn group_thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// The first [`LINE_LIMIT`] lines of `text`, and the total when it had more.
/// `cut`: `text` is only the start of a larger file.
pub fn preview_lines(text: &str, cut: bool) -> (String, Option<Truncated>) {
    let total = text.split('\n').count();
    if total <= LINE_LIMIT {
        return (
            text.to_string(),
            cut.then_some(Truncated {
                total: 0,
                unit: "lines",
                cut,
            }),
        );
    }
    let shown: Vec<&str> = text.split('\n').take(LINE_LIMIT).collect();
    (
        shown.join("\n"),
        Some(Truncated {
            total,
            unit: "lines",
            cut,
        }),
    )
}

/// The cut-off start of a file: drop a UTF-8 sequence split by the cut, then
/// the partial last line when the head holds a line break. Invalid UTF-8
/// before the cut stays invalid, so a binary file is still refused.
pub fn whole_lines_head(mut bytes: Vec<u8>) -> Vec<u8> {
    if let Err(error) = std::str::from_utf8(&bytes) {
        if error.error_len().is_none() {
            bytes.truncate(error.valid_up_to());
        }
    }
    if let Some(end) = bytes.iter().rposition(|&b| b == b'\n') {
        bytes.truncate(end + 1);
    }
    bytes
}

/// The text of a file read for preview, or the WebView's error for bytes
/// that are not UTF-8.
pub fn decode_text(bytes: Vec<u8>) -> Result<String, String> {
    String::from_utf8(bytes).map_err(|_| "File contains invalid UTF-8 (likely binary)".to_string())
}

// ── CSV ───────────────────────────────────────────────────────────────────

/// A CSV table ready for display.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CsvPreview {
    pub header: Vec<String>,
    pub rows: Vec<Vec<String>>,
    /// Data rows in the file (rows beyond `max_rows` are not kept).
    pub total_rows: usize,
    /// The table is the start of a file larger than the read limit (#2231).
    pub cut: bool,
}

impl CsvPreview {
    pub fn truncated(&self) -> Option<Truncated> {
        let more = self.total_rows > self.rows.len();
        (more || self.cut).then_some(Truncated {
            total: if more { self.total_rows } else { 0 },
            unit: "rows",
            cut: self.cut,
        })
    }

    /// One width per column, shared by the header and every row: the
    /// longest cell at 8px per character plus padding, at least 128px.
    pub fn column_widths(&self) -> Vec<f32> {
        (0..self.header.len())
            .map(|col| {
                let longest = self
                    .rows
                    .iter()
                    .map(|r| r.get(col).map_or(0, |c| c.chars().count()))
                    .chain(std::iter::once(self.header[col].chars().count()))
                    .max()
                    .unwrap_or(0);
                (longest as f32 * 8.0 + 20.0).max(128.0)
            })
            .collect()
    }
}

/// `.preview-image-container`'s checkerboard: `repeating-conic-gradient(
/// white 3% 0 25%, transparent 0 50%) 50% / 12px 12px`. Each 12px tile
/// fills its top-right and bottom-left quarters, and the tiles are centred
/// in the area (`50%`). WebKit snaps the tile to whole device pixels (17px
/// at 140%, its quarters 9 and 8), so a tile does not drift against the
/// WebView's across the stage. Returns the filled squares as `[x, y, w, h]`
/// within a `width` x `height` area in device px at page `scale` (squares
/// cut at the edges are included and clipped by the caller).
pub const CHECKER_TILE: f32 = 12.0;

pub fn checker_squares(width: f32, height: f32, scale: f32) -> Vec<[f32; 4]> {
    if !(width > 0.0 && height > 0.0) || !width.is_finite() || !height.is_finite() {
        return Vec::new();
    }
    let tile = (CHECKER_TILE * scale).round().max(2.0);
    let near = (tile / 2.0).round();
    let far = tile - near;
    // The tile grid's origin: one tile centred, then repeated outward.
    let start = |len: f32| {
        let origin = ((len - tile) / 2.0).round();
        origin - (origin / tile).ceil() * tile
    };
    let (x0, y0) = (start(width), start(height));
    let mut out = Vec::new();
    let mut y = y0;
    while y < height {
        let mut x = x0;
        while x < width {
            for sq in [[x + near, y, far, near], [x, y + near, near, far]] {
                if sq[0] < width && sq[0] + sq[2] > 0.0 && sq[1] < height && sq[1] + sq[3] > 0.0 {
                    out.push(sq);
                }
            }
            x += tile;
        }
        y += tile;
    }
    out
}

/// `csvRowHeight`: a 28px single-line floor, then 16px per line of the
/// row's tallest cell plus its 12px vertical padding.
pub fn csv_row_height(cells: &[String]) -> f32 {
    let lines = cells
        .iter()
        .map(|c| c.split('\n').count())
        .max()
        .unwrap_or(1);
    (12.0 + 16.0 * lines as f32).max(28.0)
}

/// Parses quoted CSV. `None` means the preview keeps the plain-text view
/// (unterminated quote, stray text after a closing quote, ragged rows).
pub fn parse_csv(source: &str, max_rows: usize) -> Option<CsvPreview> {
    let chars: Vec<char> = source
        .strip_prefix('\u{FEFF}')
        .unwrap_or(source)
        .chars()
        .collect();
    let mut records: Vec<Vec<String>> = Vec::new();
    let mut record: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut quote_closed = false;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        if quoted {
            if c == '"' {
                if next == Some('"') {
                    field.push('"');
                    i += 1;
                } else {
                    quoted = false;
                    quote_closed = true;
                }
            } else if c == '\r' && next == Some('\n') {
                field.push('\n');
                i += 1;
            } else {
                field.push(c);
            }
            i += 1;
            continue;
        }
        if quote_closed && !matches!(c, ',' | '\n' | '\r') {
            return None;
        }
        match c {
            '"' => {
                if !field.is_empty() {
                    return None;
                }
                quoted = true;
                quote_closed = false;
            }
            ',' => {
                record.push(std::mem::take(&mut field));
                quote_closed = false;
            }
            '\n' | '\r' => {
                if c == '\r' && next == Some('\n') {
                    i += 1;
                }
                record.push(std::mem::take(&mut field));
                records.push(std::mem::take(&mut record));
                quote_closed = false;
            }
            _ => field.push(c),
        }
        i += 1;
    }
    if quoted {
        return None;
    }
    let ends_with_newline = matches!(chars.last(), Some('\n' | '\r'));
    if !field.is_empty() || !record.is_empty() || (!chars.is_empty() && !ends_with_newline) {
        record.push(field);
        records.push(record);
    }
    let mut records = records.into_iter();
    let header = records.next()?;
    let data: Vec<Vec<String>> = records.collect();
    if data.iter().any(|row| row.len() != header.len()) {
        return None;
    }
    let total_rows = data.len();
    Some(CsvPreview {
        header,
        rows: data.into_iter().take(max_rows).collect(),
        total_rows,
        cut: false,
    })
}

// ── Folder and archive listings ───────────────────────────────────────────

/// One child shown in a folder or ZIP preview.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderChild {
    /// Wire name (ADR 0031).
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
}

/// Folders first, then in the listing's Name order (the WebView's
/// `Intl.Collator`, `explorer_core::collation`, #2073).
pub fn sort_children(children: &mut [FolderChild]) {
    children.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| explorer_core::collation::cmp_wire_names(&a.name, &b.name))
    });
}

/// Children the preview lists under the hidden-files setting.
pub fn visible_children(children: &[FolderChild], show_hidden: bool) -> Vec<&FolderChild> {
    children
        .iter()
        .filter(|c| show_hidden || !explorer_core::dir_arena::is_hidden_name(c.name.as_bytes()))
        .collect()
}

/// The note beside a folder preview that descended through `depth` single
/// subfolders.
pub fn folder_chain_note(depth: usize) -> Option<&'static str> {
    match depth {
        0 => None,
        1 => Some("single subfolder"),
        _ => Some("single-folder chain"),
    }
}

pub const ARCHIVE_ROOT_NOTE: &str = "single top-level folder";

/// The deepest single folder chain the folder preview descends (symlink
/// cycles included).
pub const MAX_FOLDER_DESCENT: usize = 40;

/// How long a burst of changes in a previewed folder settles before the
/// preview lists it again.
pub const FOLDER_RELOAD_DEBOUNCE: std::time::Duration = std::time::Duration::from_millis(200);

// ── Info rows ─────────────────────────────────────────────────────────────

/// Pixel dimensions as the info row shows them ("1920 × 1080"); empty for
/// a non-positive size.
pub fn format_resolution(width: u32, height: u32) -> String {
    if width == 0 || height == 0 {
        return String::new();
    }
    format!("{width} \u{d7} {height}")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InfoRow {
    pub label: &'static str,
    pub value: String,
}

/// The header column's limit in a top or bottom dock, for a pane `width`
/// CSS px wide: `fit-content(max(65%, 100% - 16rem))`.
pub fn vertical_header_limit(width: f32) -> f32 {
    let width = if width.is_finite() {
        width.max(0.0)
    } else {
        0.0
    };
    (0.65 * width).max(width - 256.0)
}

/// The content row's floor in a top or bottom dock, for a pane `height`
/// CSS px tall: `minmax(min(96px, 40%), 1fr)`, so the chrome yields first
/// (#792).
pub fn vertical_content_floor(height: f32) -> f32 {
    let height = if height.is_finite() {
        height.max(0.0)
    } else {
        0.0
    };
    96f32.min(0.4 * height)
}

/// A face's ascent and descent per em, both positive.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EmMetrics {
    pub ascent: f32,
    pub descent: f32,
}

/// The height of a line whose strut is in `strut`'s face and whose text is
/// in `text`'s, both `size` px with a `line_height` factor (CSS 2.1 §10.8):
/// each inline box is the line height centred on its face's ascent plus
/// descent, the boxes share a baseline, and the line box spans both. A
/// Markdown code block is such a line: the UA's `pre { font-family:
/// monospace }` sets the strut, its `code` draws in the code stack
/// (`PreviewTextDocument.svelte`), so a pair of faces whose ascent and
/// descent split differently make every line taller than `line_height`.
pub fn mixed_line_box(size: f32, line_height: f32, strut: EmMetrics, text: EmMetrics) -> f32 {
    let line = size * line_height;
    let half_leading = |m: EmMetrics| (line - (m.ascent + m.descent) * size) / 2.0;
    let above = |m: EmMetrics| m.ascent * size + half_leading(m);
    let below = |m: EmMetrics| m.descent * size + half_leading(m);
    above(strut).max(above(text)) + below(strut).max(below(text))
}

/// What the preview does with a document's link (`markdown.ts` `safeUrl`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkTarget {
    /// A web or mail link: a click opens it.
    External,
    /// No scheme (a relative path or an anchor): drawn as a link. In the
    /// WebView it resolves against the app's own origin, so it opens no
    /// file; here a click opens nothing.
    Relative,
    /// Any other scheme (`javascript:`, `data:`, `file:` and the rest):
    /// drawn as its text, never opened.
    Refused,
}

pub fn link_target(url: &str) -> LinkTarget {
    let url = url.trim();
    let scheme = url.split_once(':').map(|(scheme, _)| scheme).filter(|s| {
        let mut chars = s.chars();
        chars.next().is_some_and(|c| c.is_ascii_alphabetic())
            && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
    });
    match scheme.map(str::to_ascii_lowercase).as_deref() {
        None => LinkTarget::Relative,
        Some("http" | "https" | "mailto") => LinkTarget::External,
        Some(_) => LinkTarget::Refused,
    }
}

/// What the Markdown preview draws for an image (`markdown.ts`'s image
/// renderer, which never emits `<img>`): a web image is a link reading
/// "alt (image)" (its URL when it has no alt text), anything else its alt
/// text, or its URL without one. Both are drawn as `.md-image-placeholder`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImagePlaceholder {
    pub text: String,
    /// The URL a click opens: web images only.
    pub link: Option<String>,
}

pub fn image_placeholder(url: &str, alt: &str) -> ImagePlaceholder {
    let trimmed = url.trim();
    let web = trimmed
        .get(..5)
        .is_some_and(|p| p.eq_ignore_ascii_case("http:"))
        || trimmed
            .get(..6)
            .is_some_and(|p| p.eq_ignore_ascii_case("https:"));
    if web {
        let label = match alt.trim() {
            "" => trimmed,
            label => label,
        };
        return ImagePlaceholder {
            text: format!("{label} (image)"),
            link: Some(trimmed.to_string()),
        };
    }
    ImagePlaceholder {
        text: if alt.is_empty() { url } else { alt }.to_string(),
        link: None,
    }
}

/// How long a load runs before the preview shows its spinner
/// (`PreviewPane.svelte` `showPreviewSpinner`): a quicker load never
/// flashes one.
pub const SPINNER_DELAY: std::time::Duration = std::time::Duration::from_millis(150);

/// The metadata rows under the preview: Size (files), Pixels (images; "—"
/// while unknown), Modified. `picture` says whether an image is loading or
/// shown (`showResolutionRow`): an image that cannot be read has no Pixels
/// row, and a loading one never borrows the held image's size.
pub fn info_rows(
    kind: PreviewKind,
    size: u64,
    pixels: Option<(u32, u32)>,
    picture: bool,
    modified: String,
) -> Vec<InfoRow> {
    let mut rows = Vec::with_capacity(3);
    if kind != PreviewKind::Directory {
        rows.push(InfoRow {
            label: "Size",
            value: format_size(size),
        });
    }
    if kind.is_image() && picture {
        let value = pixels
            .map(|(w, h)| format_resolution(w, h))
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| "\u{2014}".into());
        rows.push(InfoRow {
            label: "Pixels",
            value,
        });
    }
    rows.push(InfoRow {
        label: "Modified",
        value: modified,
    });
    rows
}

// ── Fullscreen ────────────────────────────────────────────────────────────

/// Pixels one Up/Down press scrolls fullscreen text (`KEY_PAN_STEP`).
pub const KEY_SCROLL_STEP: f32 = 60.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FullscreenKey {
    Exit,
    /// Previous (-1) / next (+1) sibling file.
    Step(i32),
    /// Scroll text by this many pixels.
    Scroll(f32),
}

/// What a key does in fullscreen (`fullscreenKeyAction` at base zoom).
pub fn fullscreen_key(key: &str, kind: PreviewKind) -> Option<FullscreenKey> {
    match key {
        "escape" => Some(FullscreenKey::Exit),
        "left" => Some(FullscreenKey::Step(-1)),
        "right" => Some(FullscreenKey::Step(1)),
        "up" if kind.is_text() => Some(FullscreenKey::Scroll(-KEY_SCROLL_STEP)),
        "down" if kind.is_text() => Some(FullscreenKey::Scroll(KEY_SCROLL_STEP)),
        _ => None,
    }
}

/// The previous/next file (never a folder) from `from`, wrapping around.
/// `is_dir` lists the rows in display order.
pub fn sibling_file_index(is_dir: &[bool], from: usize, delta: i32) -> Option<usize> {
    let files: Vec<usize> = (0..is_dir.len()).filter(|&i| !is_dir[i]).collect();
    let at = files.iter().position(|&i| i == from)? as i64;
    let n = files.len() as i64;
    Some(files[(at + delta as i64).rem_euclid(n) as usize])
}

/// Whether `url` is a `data:` URL (without decoding it).
pub fn is_data_url(url: &str) -> bool {
    url.trim_start()
        .get(..5)
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("data:"))
}

/// The bytes a `data:` URL carries (base64, or percent-encoded text);
/// `None` for any other URL or a malformed one. Its media type is not
/// trusted: the picture's format is sniffed from the bytes.
pub fn data_url_bytes(url: &str) -> Option<Vec<u8>> {
    use base64::Engine as _;
    if !is_data_url(url) {
        return None;
    }
    let rest = &url.trim()[5..];
    let (meta, data) = rest.split_once(',')?;
    // A fragment is not data (a literal `#` in the data is `%23`).
    let data = data.split('#').next().unwrap_or_default();
    if meta.to_ascii_lowercase().ends_with(";base64") {
        let compact: Vec<u8> = data.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
        let compact = String::from_utf8(compact).ok()?;
        let compact = percent_decode(compact.as_bytes())?;
        base64::engine::general_purpose::STANDARD
            .decode(compact.trim_ascii_end())
            .ok()
    } else {
        percent_decode(data.as_bytes())
    }
}

fn percent_decode(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            let hex = std::str::from_utf8(bytes.get(at + 1..at + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    /// PR2-PR1-1 (`markdown.ts` image renderer).
    #[test]
    fn markdown_images_become_the_webviews_placeholders() {
        use super::{image_placeholder, ImagePlaceholder};
        let web = |text: &str, link: &str| ImagePlaceholder {
            text: text.into(),
            link: Some(link.into()),
        };
        let plain = |text: &str| ImagePlaceholder {
            text: text.into(),
            link: None,
        };
        assert_eq!(
            image_placeholder("https://x.org/cat.png", "a cat"),
            web("a cat (image)", "https://x.org/cat.png")
        );
        assert_eq!(
            image_placeholder(" HTTP://x.org/a.png ", "  "),
            web("HTTP://x.org/a.png (image)", "HTTP://x.org/a.png"),
            "no alt: the trimmed URL, any case of the scheme"
        );
        assert_eq!(image_placeholder("dog.png", "a dog"), plain("a dog"));
        assert_eq!(image_placeholder("/abs/dog.png", ""), plain("/abs/dog.png"));
        assert_eq!(
            image_placeholder("data:image/png;base64,AA", ""),
            plain("data:image/png;base64,AA")
        );
        assert_eq!(image_placeholder("httpx://a", "x"), plain("x"));
        assert_eq!(image_placeholder("file:///a.png", "f"), plain("f"));
        assert_eq!(image_placeholder("", ""), plain(""));
    }

    use super::*;

    /// PIX-2(f), preview-markdown of parity run 2026-12-13-143452: the
    /// WebView's code block lines step ~32.2px at 140% (block 170px tall:
    /// 2px border, 2 x 14px padding, a 11.2px bar, 4 lines), not the 27.7px
    /// of a plain 1.65 line. Its `pre` strut is fontconfig's `monospace`
    /// (Nimbus Mono PS: hhea 0.603 / 0.397) under Cascadia Code text
    /// (0.928 / 0.234), whose baselines split the leading differently.
    #[test]
    fn a_code_line_spans_the_strut_and_the_code_face() {
        let nimbus = EmMetrics {
            ascent: 0.603,
            descent: 0.397,
        };
        let cascadia = EmMetrics {
            ascent: 0.927_734,
            descent: 0.234_375,
        };
        let pitch = mixed_line_box(16.8, 1.65, nimbus, cascadia);
        assert!((pitch - 32.2).abs() <= 0.5, "{pitch}");
        // Either order, and one face alone is the plain line height.
        assert_eq!(pitch, mixed_line_box(16.8, 1.65, cascadia, nimbus));
        assert!((mixed_line_box(12.0, 1.65, cascadia, cascadia) - 19.8).abs() < 1e-4);
        // Edge: no size, no line.
        assert_eq!(mixed_line_box(0.0, 1.65, nimbus, cascadia), 0.0);
    }

    #[test]
    fn rendition_edges_take_the_smallest_covering_bucket() {
        assert_eq!(rendition_max_edge(400.0, 300.0, 1.0), 1024);
        assert_eq!(rendition_max_edge(400.0, 600.0, 2.0), 2048, "device pixels");
        assert_eq!(rendition_max_edge(1024.0, 10.0, 1.0), 1024, "an exact fit");
        assert_eq!(rendition_max_edge(2000.0, 10.0, 2.0), 3072, "capped");
        assert_eq!(rendition_max_edge(0.0, 0.0, 1.0), DEFAULT_RENDITION_EDGE);
        assert_eq!(
            rendition_max_edge(f32::NAN, -5.0, 1.0),
            DEFAULT_RENDITION_EDGE
        );
        assert_eq!(
            rendition_max_edge(500.0, 0.0, f32::NAN),
            1024,
            "bad scale is 1"
        );
        assert_eq!(rendition_max_edge(f32::MAX, 1.0, 4.0), 3072, "overflow");
    }

    #[test]
    fn only_large_raster_files_ask_for_a_rendition() {
        for path in [
            "/a/b.jpg",
            "/a/B.JPEG",
            "C:\\x\\y.png",
            "/a.webp",
            "/p/q.bmp",
        ] {
            assert!(may_have_rendition(path), "{path}");
        }
        for path in [
            "/a/b.gif",
            "/a/b.svg",
            "/a/b.avif",
            "/a/.png",
            "/a/png",
            "trash://x.png",
            "",
        ] {
            assert!(!may_have_rendition(path), "{path}");
        }
        assert!(wants_rendition("/a.png", Some((4000, 10)), 2048));
        assert!(
            !wants_rendition("/a.png", Some((2048, 2048)), 2048),
            "fits already"
        );
        assert!(wants_rendition("/a.png", None, 2048), "unknown size: ask");
        assert!(!wants_rendition("/a.gif", Some((9000, 9000)), 1024));
    }

    #[test]
    fn classification_follows_the_webview_precedence() {
        let cases = [
            ("docs", true, PreviewKind::Directory),
            ("a.zip", false, PreviewKind::Zip),
            ("a.pdf", false, PreviewKind::Pdf),
            ("a.mkv", false, PreviewKind::Video),
            ("a.PNG", false, PreviewKind::Image),
            ("a.svg", false, PreviewKind::Image),
            ("a.mp3", false, PreviewKind::AudioCover),
            ("a.csv", false, PreviewKind::Csv),
            ("a.htm", false, PreviewKind::Html),
            ("a.md", false, PreviewKind::Markdown),
            ("a.rs", false, PreviewKind::Code),
            ("a.txt", false, PreviewKind::Text),
            ("Makefile", false, PreviewKind::Text),
            ("a.docx", false, PreviewKind::Unsupported),
            ("a.bin", false, PreviewKind::Unsupported),
        ];
        for (name, is_dir, kind) in cases {
            assert_eq!(classify(name, is_dir), kind, "{name}");
        }
    }

    #[test]
    fn a_dock_takes_its_edge_and_yields_height_to_the_files() {
        let area = Rect::new(100.0, 50.0, 1100.0, 650.0);
        let at = |position, size| dock_box(&area, position, size, 8.0, 1.0);
        let (right, bottom, top) = (DockPosition::Right, DockPosition::Bottom, DockPosition::Top);
        assert_eq!(at(right, 240.0), Rect::new(860.0, 50.0, 1100.0, 650.0));
        assert_eq!(at(bottom, 240.0), Rect::new(100.0, 410.0, 1100.0, 650.0));
        assert_eq!(at(top, 240.0), Rect::new(100.0, 50.0, 1100.0, 290.0));
        assert_eq!(at(bottom, 600.0).height(), 472.0, "the files keep 120");
        assert_eq!(at(right, 600.0).height(), 600.0);
        let zoomed = dock_box(&area, bottom, 600.0, 8.0, 1.5);
        assert_eq!(zoomed.height(), 412.0, "by the zoom");
        let short = Rect::new(0.0, 0.0, 400.0, 60.0);
        assert_eq!(
            dock_box(&short, top, 240.0, 8.0, 1.0).height(),
            4.0,
            "never nothing"
        );
    }

    #[test]
    fn each_dock_edge_is_a_side_of_the_panes() {
        let docks = DockPosition::SIDES.map(DockPosition::on);
        let all = [DockPosition::Right, DockPosition::Bottom, DockPosition::Top];
        assert_eq!(docks, all.map(Some));
        assert_eq!(DockPosition::on(Side::Left), None);
        for position in all {
            assert_eq!(DockMode::from(position).resolve(900.0, 900.0), position);
        }
    }

    #[test]
    fn dock_modes_parse_cycle_and_resolve() {
        assert_eq!(DockMode::parse("garbage"), DockMode::Right);
        assert_eq!(DockMode::parse(""), DockMode::Right);
        let mut mode = DockMode::Right;
        let mut seen = vec![];
        for _ in 0..4 {
            mode = mode.cycle();
            seen.push(mode.as_str());
        }
        assert_eq!(seen, ["bottom", "top", "auto", "right"]);
        assert_eq!(DockMode::Auto.resolve(1600., 900.), DockPosition::Right);
        assert_eq!(DockMode::Auto.resolve(900., 900.), DockPosition::Bottom);
        assert_eq!(DockMode::Auto.resolve(500., 1000.), DockPosition::Top);
        assert_eq!(DockMode::Auto.resolve(0., 900.), DockPosition::Right);
        assert_eq!(DockMode::Auto.resolve(f32::NAN, 900.), DockPosition::Right);
        assert_eq!(DockMode::Top.resolve(1600., 900.), DockPosition::Top);
    }

    #[test]
    fn dock_size_clamps_per_axis() {
        assert_eq!(clamp_dock_size(DockPosition::Right, 9999.0), 600.0);
        assert_eq!(clamp_dock_size(DockPosition::Top, 50.0), 120.0);
        assert_eq!(clamp_dock_size(DockPosition::Right, 10.0), 160.0);
        assert_eq!(clamp_dock_size(DockPosition::Right, f32::INFINITY), 280.0);
    }

    #[test]
    fn images_scale_down_to_fit_and_never_up() {
        assert_eq!(
            fit_image((320., 200.), (1600., 180.)),
            (288., 180.),
            "short dock"
        );
        assert_eq!(
            fit_image((200., 1000.), (260., 500.)),
            (100., 500.),
            "tall image"
        );
        assert_eq!(
            fit_image((16., 16.), (260., 500.)),
            (16., 16.),
            "no upscaling"
        );
        assert_eq!(fit_image((0., 10.), (260., 500.)), (0., 0.));
        assert_eq!(fit_image((10., 10.), (-5., 500.)), (0., 0.));
    }

    #[test]
    fn text_is_cut_at_200_lines_with_a_grouped_total() {
        let short = "a\nb";
        assert_eq!(preview_lines(short, false), (short.to_string(), None));
        let long: String = (0..1500).map(|i| format!("line {i}\n")).collect();
        let (shown, truncated) = preview_lines(&long, false);
        assert_eq!(shown.lines().count(), 200);
        assert!(shown.starts_with("line 0\n") && shown.ends_with("line 199"));
        assert_eq!(
            truncated.unwrap().note(),
            "Showing first 200 of 1,501 lines"
        );
        assert_eq!(group_thousands(0), "0");
        assert_eq!(group_thousands(1_234_567), "1,234,567");
    }

    #[test]
    fn a_cut_head_ends_at_its_last_whole_line() {
        assert_eq!(whole_lines_head(b"a,b\n1,2\n3".to_vec()), b"a,b\n1,2\n");
        assert_eq!(
            whole_lines_head(b"abcd".to_vec()),
            b"abcd",
            "no break to cut to"
        );
        // A multi-byte character split by the cut is dropped, not an error.
        let mut split = "ab\n\u{e9}".as_bytes().to_vec();
        split.pop();
        assert_eq!(whole_lines_head(split), b"ab\n");
        assert_eq!(whole_lines_head(Vec::new()), b"");
    }

    #[test]
    fn invalid_utf8_is_reported_not_mangled() {
        assert_eq!(decode_text(b"ok".to_vec()).as_deref(), Ok("ok"));
        assert_eq!(
            decode_text(vec![0xff, 0xfe, 0x00]),
            Err("File contains invalid UTF-8 (likely binary)".into())
        );
    }

    #[test]
    fn the_checkerboard_fills_alternate_quarters_centred_in_the_area() {
        // A 12x12 area: one tile exactly, its top-right and bottom-left.
        assert_eq!(
            checker_squares(12.0, 12.0, 1.0),
            [[6.0, 0.0, 6.0, 6.0], [0.0, 6.0, 6.0, 6.0]]
        );
        // `50%`: in a 24px-wide area the tile is centred at 6..18, with a
        // half tile either side; squares wholly outside are dropped.
        let sq = checker_squares(24.0, 12.0, 1.0);
        assert_eq!(
            sq,
            [
                [0.0, 0.0, 6.0, 6.0],
                [12.0, 0.0, 6.0, 6.0],
                [6.0, 6.0, 6.0, 6.0],
                [18.0, 6.0, 6.0, 6.0]
            ]
        );
        assert!(checker_squares(0.0, 10.0, 1.0).is_empty());
        assert!(checker_squares(f32::NAN, 10.0, 1.0).is_empty());
    }

    #[test]
    fn the_checkerboard_tile_snaps_to_whole_device_pixels() {
        // 12px at 140% is 16.8 device px; WebKit paints 17, its quarters 9
        // and 8, so the pattern repeats every 17px rather than 16.8.
        let sq = checker_squares(400.0, 100.0, 1.4);
        assert!(
            sq.iter().all(|s| s.iter().all(|v| v.fract() == 0.0)),
            "{sq:?}"
        );
        assert!(sq
            .iter()
            .all(|s| matches!(s[2], 8.0 | 9.0) && matches!(s[3], 8.0 | 9.0)));
        let row: Vec<f32> = sq
            .iter()
            .filter(|s| s[1] == sq[0][1])
            .map(|s| s[0])
            .collect();
        assert!(row.windows(2).all(|w| w[1] - w[0] == 17.0), "{row:?}");
    }

    #[test]
    fn csv_rows_are_28px_or_16px_a_line_plus_padding() {
        let row = |cells: &[&str]| cells.iter().map(|c| c.to_string()).collect::<Vec<_>>();
        assert_eq!(csv_row_height(&row(&["a", "b"])), 28.0);
        assert_eq!(csv_row_height(&row(&["one\ntwo\nthree", "b"])), 60.0);
        assert_eq!(csv_row_height(&[]), 28.0);
    }

    #[test]
    fn csv_parses_quotes_newlines_and_bom() {
        let csv = parse_csv(
            "\u{FEFF}name,note\r\nAda,\"says \"\"hi\"\"\"\nBob,\"two\r\nlines\"\n",
            200,
        )
        .unwrap();
        assert_eq!(csv.header, ["name", "note"]);
        assert_eq!(
            csv.rows,
            [
                vec!["Ada".to_string(), "says \"hi\"".into()],
                vec!["Bob".into(), "two\nlines".into()]
            ]
        );
        assert_eq!(csv.truncated(), None);
    }

    #[test]
    fn malformed_csv_keeps_the_text_view() {
        assert_eq!(parse_csv("a,b\n1,2,3\n", 200), None, "ragged row");
        assert_eq!(
            parse_csv("a,b\n\"open,2\n", 200),
            None,
            "unterminated quote"
        );
        assert_eq!(parse_csv("a,b\n\"x\"y,2\n", 200), None, "text after quote");
        assert_eq!(parse_csv("a,b\nx\"y\",2\n", 200), None, "quote mid-field");
        assert_eq!(parse_csv("", 200), None, "empty");
    }

    #[test]
    fn csv_rows_are_capped_and_the_total_is_reported() {
        let source: String = std::iter::once("n\n".to_string())
            .chain((0..450).map(|i| format!("{i}\n")))
            .collect();
        let csv = parse_csv(&source, 200).unwrap();
        assert_eq!(csv.rows.len(), 200);
        assert_eq!(csv.total_rows, 450);
        assert_eq!(
            csv.truncated().unwrap().note(),
            "Showing first 200 of 450 rows"
        );
    }

    #[test]
    fn csv_columns_fit_their_longest_cell() {
        let csv = parse_csv(&format!("a,b\nx,{}\n", "w".repeat(35)), 200).unwrap();
        let widths = csv.column_widths();
        assert_eq!(widths[0], 128.0);
        assert_eq!(widths[1], 35.0 * 8.0 + 20.0);
    }

    #[test]
    fn hidden_children_follow_the_setting() {
        let mut children = vec![
            FolderChild {
                name: "z.txt".into(),
                is_dir: false,
                size: 1,
            },
            FolderChild {
                name: ".git".into(),
                is_dir: true,
                size: 0,
            },
            FolderChild {
                name: "B".into(),
                is_dir: true,
                size: 0,
            },
        ];
        sort_children(&mut children);
        let names = |show| {
            visible_children(&children, show)
                .iter()
                .map(|c| c.name.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(false), ["B", "z.txt"]);
        assert_eq!(names(true), [".git", "B", "z.txt"]);
        assert_eq!(folder_chain_note(0), None);
        assert_eq!(folder_chain_note(1), Some("single subfolder"));
        assert_eq!(folder_chain_note(3), Some("single-folder chain"));
    }

    #[test]
    fn children_follow_the_listings_collation_not_code_points() {
        let child = |name: &str| FolderChild {
            name: name.into(),
            is_dir: false,
            size: 0,
        };
        let mut children = vec![child("zed"), child("Éclair"), child("apple")];
        sort_children(&mut children);
        let names: Vec<_> = children.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["apple", "Éclair", "zed"]);
    }

    #[test]
    fn only_web_and_mail_links_open_and_other_schemes_are_refused() {
        use LinkTarget::*;
        for (url, want) in [
            ("https://example.com", External),
            ("HTTP://example.com", External),
            (" mailto:a@b.c ", External),
            ("other.md", Relative),
            ("#section", Relative),
            ("../a/b.md", Relative),
            ("a/b:c", Relative),
            ("", Relative),
            ("file:///etc/passwd", Refused),
            ("javascript:alert(1)", Refused),
            ("JavaScript:alert(1)", Refused),
            ("data:text/html,x", Refused),
            ("vbscript:x", Refused),
            ("smb://host/share", Refused),
        ] {
            assert_eq!(link_target(url), want, "{url:?}");
        }
    }

    #[test]
    fn vertical_docks_size_their_header_column_and_content_floor() {
        // 65% wins in a narrow pane, all but 16rem in a wide one.
        assert_eq!(vertical_header_limit(400.), 260.);
        assert_eq!(vertical_header_limit(1000.), 744.);
        assert_eq!(vertical_header_limit(-5.), 0.);
        assert_eq!(vertical_header_limit(f32::NAN), 0.);
        // 40% of a short dock, 96px once the dock passes 240px.
        assert_eq!(vertical_content_floor(120.), 48.);
        assert_eq!(vertical_content_floor(240.), 96.);
        assert_eq!(vertical_content_floor(600.), 96.);
        assert_eq!(vertical_content_floor(f32::INFINITY), 0.);
    }

    #[test]
    fn info_rows_match_the_webview_labels() {
        let labels = |rows: Vec<InfoRow>| {
            rows.into_iter()
                .map(|r| (r.label, r.value))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            labels(info_rows(
                PreviewKind::Image,
                2048,
                Some((1920, 1080)),
                true,
                "3h".into()
            )),
            [
                ("Size", "2 KB".into()),
                ("Pixels", "1920 \u{d7} 1080".into()),
                ("Modified", "3h".into())
            ]
        );
        assert_eq!(
            labels(info_rows(PreviewKind::Image, 1, None, true, "now".into()))[1],
            ("Pixels", "\u{2014}".to_string())
        );
        assert_eq!(
            labels(info_rows(PreviewKind::Image, 1, None, false, "now".into())),
            [
                ("Size", "1 byte".to_string()),
                ("Modified", "now".to_string())
            ],
            "an unreadable image has no Pixels row"
        );
        assert_eq!(
            labels(info_rows(
                PreviewKind::Directory,
                0,
                None,
                false,
                "2d".into()
            )),
            [("Modified", "2d".to_string())]
        );
        assert_eq!(
            info_rows(PreviewKind::Text, 5, Some((1, 1)), true, "".into()).len(),
            2
        );
    }

    #[test]
    fn fullscreen_keys_step_files_and_scroll_text() {
        assert_eq!(
            fullscreen_key("escape", PreviewKind::Image),
            Some(FullscreenKey::Exit)
        );
        assert_eq!(
            fullscreen_key("right", PreviewKind::Image),
            Some(FullscreenKey::Step(1))
        );
        assert_eq!(
            fullscreen_key("left", PreviewKind::Text),
            Some(FullscreenKey::Step(-1))
        );
        assert_eq!(fullscreen_key("down", PreviewKind::Image), None);
        assert_eq!(
            fullscreen_key("down", PreviewKind::Markdown),
            Some(FullscreenKey::Scroll(KEY_SCROLL_STEP))
        );
        assert_eq!(fullscreen_key("a", PreviewKind::Text), None);
    }

    #[test]
    fn the_large_card_is_as_large_as_its_content_and_no_larger_than_the_room() {
        let room = (1000.0, 700.0);
        assert_eq!(card_size(None, room), room);
        assert_eq!(card_size(Some((600.0, 400.0)), room), (600.0, 400.0));
        assert_eq!(card_size(Some((10.0, 0.0)), room), CARD_MIN);
        assert_eq!(card_size(Some((5000.0, 400.0)), room), (1000.0, 400.0));
        assert_eq!(
            card_size(None, (300.0, 200.0)),
            (300.0, 200.0),
            "a tiny window"
        );
        // Pictures: their own size, a tall one no wider than it is drawn.
        let picture = |natural, zoom| card_size(Some(card_picture(natural, zoom, room)), room);
        assert_eq!(picture((600.0, 400.0), 1.0), (704.0, 504.0));
        assert_eq!(picture((600.0, 400.0), 1.25), (854.0, 604.0));
        assert_eq!(picture((3000.0, 7000.0), 1.0), (480.0, 700.0));
        assert_eq!(picture((4000.0, 2800.0), 1.0), room);
        assert_eq!(picture((0.0, 0.0), 1.0), CARD_MIN);
    }

    #[test]
    fn text_extents_count_wrapped_rows_and_wide_characters() {
        assert_eq!(text_extent("", 80), (0, 1));
        assert_eq!(text_extent("ab\nabcd\n", 80), (4, 3));
        assert_eq!(text_extent("abcdefghij", 4), (4, 3));
        assert_eq!(text_extent("日本\n\tx", 80), (9, 2));
        assert_eq!(text_extent("ab", 0), (1, 2), "no room at all");
    }

    #[test]
    fn a_markdown_page_is_measured_unless_it_holds_a_picture() {
        let short = markdown_lines("# Title\n\nBody", 96).unwrap();
        assert!((3.0..6.0).contains(&short), "{short}");
        let long = markdown_lines(&"word ".repeat(400), 96).unwrap();
        assert!(long > 20.0, "it wraps: {long}");
        assert_eq!(markdown_lines("text\n![a](b.png)", 96), None);
        assert_eq!(markdown_lines("<img src=x>", 96), None);
    }

    #[test]
    fn siblings_skip_folders_and_wrap() {
        // dir, file, dir, file, file
        let rows = [true, false, true, false, false];
        assert_eq!(sibling_file_index(&rows, 1, 1), Some(3));
        assert_eq!(sibling_file_index(&rows, 4, 1), Some(1), "wraps forward");
        assert_eq!(sibling_file_index(&rows, 1, -1), Some(4), "wraps back");
        assert_eq!(sibling_file_index(&rows, 0, 1), None, "from a folder");
        assert_eq!(sibling_file_index(&[], 0, 1), None);
    }

    #[test]
    fn data_urls_carry_their_bytes_and_other_urls_none() {
        assert_eq!(
            data_url_bytes("data:image/gif;base64,R0lG"),
            Some(b"GIF".to_vec())
        );
        assert_eq!(
            data_url_bytes("DATA:image/png;BASE64,R0\n lG"),
            Some(b"GIF".to_vec()),
            "case and whitespace"
        );
        assert_eq!(
            data_url_bytes("data:image/svg+xml;utf8,%3Csvg%3E<g/>"),
            Some(b"<svg><g/>".to_vec())
        );
        assert_eq!(data_url_bytes("data:,"), Some(Vec::new()));
        assert_eq!(
            data_url_bytes("data:image/gif;base64,R0lG#frag"),
            Some(b"GIF".to_vec()),
            "a fragment is not data"
        );
        assert_eq!(data_url_bytes("pic1.png"), None);
        assert_eq!(data_url_bytes("https://example.com/a.png"), None);
        assert_eq!(data_url_bytes("data:image/png;base64,***"), None);
        assert_eq!(data_url_bytes("data:text/plain,%zz"), None);
        assert_eq!(data_url_bytes("data:no-comma"), None);
    }
}
