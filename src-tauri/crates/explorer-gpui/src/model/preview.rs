//! Preview pane model (`state/preview-content.ts`, `domain/preview-kind.ts`
//! `previewFileFor`): which file the preview shows, ticketed content loads
//! so a stale load can never replace a newer selection's content, and the
//! blocking loader the view runs on the background executor.

use std::future::Future;
use std::io::Read as _;
use std::path::Path;

use crate::domain::preview::{
    self, decode_text, folder_chain_note, parse_csv, preview_lines, sort_children, CsvPreview,
    FolderChild, PreviewKind, Truncated, ARCHIVE_ROOT_NOTE, CSV_ROW_LIMIT, MARKDOWN_RENDER_LIMIT,
    MAX_FOLDER_DESCENT, TEXT_READ_LIMIT,
};
use crate::domain::{paths, wire};
use crate::model::picture;

/// The file a preview shows, with the version that keys its content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewSubject {
    /// Wire path (ADR 0031).
    pub path: String,
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub mtime_secs: Option<i64>,
    /// Nanoseconds past `mtime_secs`: a same-second, same-size rewrite is
    /// a new version too (lesson 2046).
    pub mtime_nanos: u32,
}

impl PreviewSubject {
    pub fn kind(&self) -> PreviewKind {
        preview::classify(&self.name, self.is_dir)
    }
}

/// What the preview body shows.
#[derive(Debug, Clone, PartialEq)]
pub enum PreviewContent {
    /// Nothing (or several things) selected.
    Empty,
    /// Loading. `held` keeps the previous image on screen while the next
    /// image loads, so switching images never flashes an empty pane.
    Loading {
        held: Option<(String, Option<(u32, u32)>)>,
    },
    /// No viewer for this kind in the native shell.
    Unsupported,
    Error(String),
    /// `path` is the wire path; `pixels` its header dimensions (the
    /// source's, even when a rendition is drawn). `rendition` is a cached
    /// display-sized copy for the docked pane (#1054); fullscreen and a
    /// failed or skipped rendition draw the original. What a decode keeps
    /// is counted from the decode itself (`ui::preview::picture`), never
    /// from this header.
    Image {
        path: String,
        pixels: Option<(u32, u32)>,
        rendition: Option<String>,
    },
    /// A folder's or ZIP's children. `collapsed_root` is the single-folder
    /// chain the preview descended ("a/b").
    Folder {
        children: Vec<FolderChild>,
        collapsed_root: Option<String>,
        collapsed_note: Option<&'static str>,
    },
    Csv {
        table: CsvPreview,
    },
    /// `properties` is the frontmatter panel (ADR 0007), empty when the
    /// header is absent or not one the panel shows; `source` is the body.
    /// `math` is `source` rewritten for the `TextView` with the formulas
    /// the WebView typesets (`domain::markdown_math`), when it may hold any.
    Markdown {
        properties: Vec<crate::domain::frontmatter::Property>,
        source: String,
        math: Option<std::sync::Arc<crate::domain::markdown_math::Prepared>>,
        truncated: Option<Truncated>,
    },
    Html {
        source: String,
    },
    /// A PDF (wire path): the viewer reads and draws it itself
    /// (`ui::preview::pdf`), its pages in the out-of-process helper.
    Pdf {
        path: String,
    },
    /// A video (wire path): the player probes and plays it itself
    /// (`ui::preview::video`), decoding in ffmpeg children.
    Video {
        path: String,
    },
    /// Plain text, monospace.
    Text {
        text: String,
        truncated: Option<Truncated>,
    },
    /// Source code in a language the WebView highlights
    /// (`preview-content.ts`: `kind: "code"`), monospace in the
    /// highlighter's palette. `tokens` is one entry per line of `text`,
    /// `None` when syntect has no grammar for `language`. `sections` are the
    /// line ranges the reader can close.
    Code {
        text: String,
        sections: Vec<std::ops::RangeInclusive<usize>>,
        language: &'static str,
        tokens: Option<Vec<crate::domain::syntax::LineTokens>>,
        truncated: Option<Truncated>,
    },
}

impl PreviewContent {
    pub fn truncated(&self) -> Option<Truncated> {
        match self {
            PreviewContent::Csv { table } => table.truncated(),
            PreviewContent::Markdown { truncated, .. }
            | PreviewContent::Text { truncated, .. }
            | PreviewContent::Code { truncated, .. } => *truncated,
            _ => None,
        }
    }
}

/// What a pane has selected, as the preview sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaneSelection {
    Nothing,
    One(PreviewSubject),
    Many,
}

/// The file the preview shows for a pane (`previewFileFor`): the single
/// selected entry; otherwise, while the pane waits for its first listing
/// and has nothing selected, the file already shown if it lives in the
/// pane's folder (a new tab does not flash the empty state).
pub fn preview_file_for(
    selection: PaneSelection,
    awaiting_first_listing: bool,
    pane_dir: &str,
    shown: Option<&PreviewSubject>,
) -> Option<PreviewSubject> {
    match selection {
        PaneSelection::One(one) => Some(one),
        PaneSelection::Nothing if awaiting_first_listing && !pane_dir.is_empty() => shown
            .filter(|s| paths::parent(&s.path).as_deref() == Some(pane_dir))
            .cloned(),
        _ => None,
    }
}

/// A load the view must run: [`load`] the subject, then [`PreviewState::apply`].
#[derive(Debug, Clone, PartialEq)]
pub struct PreviewLoad {
    pub ticket: u64,
    pub subject: PreviewSubject,
}

#[derive(Debug)]
pub struct PreviewState {
    shown: Option<PreviewSubject>,
    content: PreviewContent,
    next_ticket: u64,
    pending: Option<u64>,
}

impl Default for PreviewState {
    fn default() -> Self {
        Self {
            shown: None,
            content: PreviewContent::Empty,
            next_ticket: 1,
            pending: None,
        }
    }
}

impl PreviewState {
    pub fn subject(&self) -> Option<&PreviewSubject> {
        self.shown.as_ref()
    }

    pub fn content(&self) -> &PreviewContent {
        &self.content
    }

    pub fn is_loading(&self) -> bool {
        self.pending.is_some()
    }

    /// Shows `next`. Returns the load to run, or `None` when nothing needs
    /// loading (empty, or the same version of the same file).
    pub fn show(&mut self, next: Option<PreviewSubject>) -> Option<PreviewLoad> {
        let Some(next) = next else {
            self.shown = None;
            self.content = PreviewContent::Empty;
            self.pending = None;
            return None;
        };
        if self.shown.as_ref() == Some(&next) {
            return None;
        }
        let held = match &self.content {
            PreviewContent::Image {
                path,
                pixels,
                rendition,
                ..
            } if next.kind() == PreviewKind::Image => {
                Some((rendition.clone().unwrap_or_else(|| path.clone()), *pixels))
            }
            PreviewContent::Loading { held } if next.kind() == PreviewKind::Image => held.clone(),
            _ => None,
        };
        let ticket = self.next_ticket;
        self.next_ticket += 1;
        self.pending = Some(ticket);
        self.shown = Some(next.clone());
        self.content = PreviewContent::Loading { held };
        Some(PreviewLoad {
            ticket,
            subject: next,
        })
    }

    /// Loads the shown subject again, its content staying until the new one
    /// lands: a folder that changed on disk. A load still running is
    /// superseded, as it may have read the folder before the change.
    pub fn reload(&mut self) -> Option<PreviewLoad> {
        let subject = self.shown.clone()?;
        let ticket = self.next_ticket;
        self.next_ticket += 1;
        self.pending = Some(ticket);
        Some(PreviewLoad { ticket, subject })
    }

    /// The folders the shown listing was read through (wire paths): the
    /// subject and each lone subfolder skipped below it. `None` unless a
    /// folder's listing is shown.
    pub fn folder_levels(&self) -> Option<Vec<String>> {
        let subject = self.shown.as_ref().filter(|s| s.is_dir)?;
        let PreviewContent::Folder { collapsed_root, .. } = &self.content else {
            return None;
        };
        let mut dir = wire::native(&subject.path);
        let mut levels = vec![subject.path.clone()];
        for name in collapsed_root.iter().flat_map(|chain| chain.split('/')) {
            dir.push(wire::native_name(name));
            levels.push(wire::to_wire(&dir));
        }
        Some(levels)
    }

    /// Shows `next` with content already at hand (a remembered image,
    /// `domain::preview_image_cache`): no load, and any pending load is
    /// superseded.
    pub fn show_ready(&mut self, next: PreviewSubject, content: PreviewContent) {
        self.pending = None;
        self.shown = Some(next);
        self.content = content;
    }

    /// Adds a rendition fetched after the load (fullscreen skipped it, then
    /// left). Only while that image is still shown without one and no newer
    /// load is pending; returns whether it was added.
    pub fn add_rendition(&mut self, image: &str, made: String) -> bool {
        match &mut self.content {
            PreviewContent::Image {
                path, rendition, ..
            } if self.pending.is_none() && path == image && rendition.is_none() => {
                *rendition = Some(made);
                true
            }
            _ => false,
        }
    }

    /// Applies a finished load. Returns false (and changes nothing) for a
    /// load superseded by a later [`show`](Self::show).
    pub fn apply(&mut self, ticket: u64, content: PreviewContent) -> bool {
        if self.pending != Some(ticket) {
            return false;
        }
        self.pending = None;
        self.content = content;
        true
    }
}

// ── Loading (blocking; run off the UI thread) ─────────────────────────────

/// The preview's reader: [`Native`] reads the file ([`load`]); a test may
/// hold a load open to see the pane while it runs. The future runs on
/// GPUI's background executor.
pub trait Loader: Send + Sync {
    fn load(&self, subject: PreviewSubject) -> futures::future::BoxFuture<'static, PreviewContent>;
}

/// Reads previews from disk.
pub struct Native;

impl Loader for Native {
    fn load(&self, subject: PreviewSubject) -> futures::future::BoxFuture<'static, PreviewContent> {
        Box::pin(async move {
            if subject.kind() == PreviewKind::AudioCover {
                return load_audio_cover(&subject).await;
            }
            load(&subject)
        })
    }
}

/// The edge the WebView asks cover art at (`getVideoThumbnailData(path,
/// 1024)`).
pub const COVER_EDGE: u32 = 1024;

/// Audio `path`'s (wire) cover art as an encoded picture, made by the
/// platform's ffmpeg and cached with its thumbnails; `None` without cover
/// art or without ffmpeg. Runs on the platform runtime; await it from any
/// executor.
pub fn audio_cover(path: String) -> impl Future<Output = Option<Vec<u8>>> + Send {
    use explorer_platform::thumbnails::get_video_thumbnail_data;
    let job = crate::model::platform::spawn(get_video_thumbnail_data(path, Some(COVER_EDGE), None));
    async move { crate::domain::preview::data_url_bytes(&job.await.ok()?) }
}

/// An audio file shows its cover art as a picture (the preview draws it
/// through [`audio_cover`] too), or "Cannot preview video" as the WebView
/// does when there is none.
async fn load_audio_cover(subject: &PreviewSubject) -> PreviewContent {
    let pixels = audio_cover(subject.path.clone()).await.and_then(|bytes| {
        image::ImageReader::new(std::io::Cursor::new(bytes))
            .with_guessed_format()
            .ok()?
            .into_dimensions()
            .ok()
    });
    match pixels {
        Some(pixels) => PreviewContent::Image {
            path: subject.path.clone(),
            pixels: Some(pixels),
            rendition: None,
        },
        None => PreviewContent::Error("Cannot preview video".into()),
    }
}

/// Reads what the preview shows for `subject`. Audio cover art waits on the
/// platform's ffmpeg, so [`Native`] loads it ([`audio_cover`]), not this.
pub fn load(subject: &PreviewSubject) -> PreviewContent {
    let started = std::time::Instant::now();
    let content = read_content(subject);
    if let PreviewContent::Error(error) = &content {
        // L:497: a failed preview leaves path, operation, error and time.
        log::warn!(
            "{}",
            crate::domain::diagnostics::preview_failed(
                &format!("{:?}", subject.kind()).to_lowercase(),
                &subject.path,
                error,
                started.elapsed(),
            )
        );
    }
    content
}

fn read_content(subject: &PreviewSubject) -> PreviewContent {
    let path = wire::native(&subject.path);
    let guessed = !crate::domain::file_types::is_text_file(&subject.name, false);
    match subject.kind() {
        PreviewKind::Directory => load_folder(&path),
        PreviewKind::Zip => load_zip(&path),
        // The picture itself is decoded when drawn, from its own read and
        // within the budget (`model::picture::load_file`); this reads its
        // header for the Pixels row and the error. A codec's panic is
        // this picture's failure, not a crash.
        PreviewKind::Image => match crate::model::crash::contained(|| picture::probe_file(&path))
            .unwrap_or(Err(picture::NoPicture))
        {
            Ok(probe) => PreviewContent::Image {
                path: subject.path.clone(),
                pixels: probe.pixels,
                rendition: None,
            },
            Err(picture::NoPicture) => PreviewContent::Error("Cannot preview image".into()),
        },
        PreviewKind::Pdf => PreviewContent::Pdf {
            path: subject.path.clone(),
        },
        PreviewKind::Video => PreviewContent::Video {
            path: subject.path.clone(),
        },
        // A larger file shows its start (#2231), except HTML: a cut
        // document loses its structure, so it stays refused.
        kind if kind.reads_text() => match read_text(&path, kind != PreviewKind::Html) {
            // Without an extension it was only taken to be text (#2670).
            Ok((text, _)) if guessed && text.contains('\0') => PreviewContent::Unsupported,
            Err(_) if guessed => PreviewContent::Unsupported,
            Ok((text, cut)) => text_content(kind, &subject.name, text, cut),
            Err(message) => PreviewContent::Error(message),
        },
        _ => PreviewContent::Unsupported,
    }
}

/// The display-sized rendition of image `path` for a surface needing
/// `max_edge` device pixels, from `explorer-platform`'s shared rendition
/// cache (`get_preview_image`, the WebView's). `None` means draw the
/// original: the image is small, animated or unsupported, or the rendition
/// failed (`preview-image.ts` falls through to the original the same way).
/// Runs on the platform runtime; await it from any executor.
pub fn rendition(path: String, max_edge: u32) -> impl Future<Output = Option<String>> {
    use explorer_platform::thumbnails::preview_rendition::{get_preview_image, PreviewImageSource};
    let job = crate::model::platform::spawn(get_preview_image(path, max_edge));
    async move {
        match job.await {
            Ok(PreviewImageSource::Rendition { path }) => Some(path),
            _ => None,
        }
    }
}

/// Code is highlighted below this many characters (`preview-content.ts`);
/// longer text shows plain.
pub const CODE_HIGHLIGHT_LIMIT: usize = 50_000;

fn text_content(kind: PreviewKind, name: &str, text: String, cut: bool) -> PreviewContent {
    match kind {
        PreviewKind::Html => return PreviewContent::Html { source: text },
        PreviewKind::Csv => {
            if let Some(table) = parse_csv(&text, CSV_ROW_LIMIT) {
                return PreviewContent::Csv {
                    table: CsvPreview { cut, ..table },
                };
            }
        }
        _ => {}
    }
    let (shown, truncated) = preview_lines(&text, cut);
    if kind == PreviewKind::Markdown && shown.chars().count() < MARKDOWN_RENDER_LIMIT {
        let (properties, source) = match crate::domain::frontmatter::extract(&shown) {
            Some((properties, body)) => (properties, body.to_string()),
            None => (Vec::new(), shown),
        };
        PreviewContent::Markdown {
            math: crate::domain::markdown_math::prepare(&source).map(std::sync::Arc::new),
            properties,
            source,
            truncated,
        }
    } else if let Some(language) = crate::domain::syntax::language_for_file(name)
        .filter(|_| kind != PreviewKind::Markdown && shown.chars().count() < CODE_HIGHLIGHT_LIMIT)
    {
        PreviewContent::Code {
            tokens: crate::domain::syntax::highlight(&shown, Some(language)),
            sections: crate::domain::text_sections::sections(&shown, language),
            text: shown,
            language,
            truncated,
        }
    } else {
        PreviewContent::Text {
            text: shown,
            truncated,
        }
    }
}

/// `read_text_file` with the preview's 512 KB limit: regular files only
/// (a FIFO would block), bounded even if the file grows, UTF-8 only. With
/// `head`, a larger file yields its start cut back to the last whole line
/// and `true`; without, it is an error (#2231).
pub fn read_text(path: &Path, head: bool) -> Result<(String, bool), String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("Not a regular file".into());
    }
    if meta.len() > TEXT_READ_LIMIT && !head {
        return Err(format!(
            "File too large: {} bytes (limit: {TEXT_READ_LIMIT})",
            meta.len()
        ));
    }
    let mut bytes = Vec::with_capacity(meta.len().min(TEXT_READ_LIMIT + 1) as usize);
    std::fs::File::open(path)
        .and_then(|f| f.take(TEXT_READ_LIMIT + 1).read_to_end(&mut bytes))
        .map_err(|e| e.to_string())?;
    let cut = bytes.len() as u64 > TEXT_READ_LIMIT;
    if cut {
        if !head {
            return Err(format!(
                "File too large: exceeds limit of {TEXT_READ_LIMIT} bytes"
            ));
        }
        bytes.truncate(TEXT_READ_LIMIT as usize);
        bytes = crate::domain::preview::whole_lines_head(bytes);
    }
    decode_text(bytes).map(|text| (text, cut))
}

fn read_children(dir: &Path) -> std::io::Result<Vec<FolderChild>> {
    let mut children: Vec<FolderChild> = std::fs::read_dir(dir)?
        .flatten()
        .map(|e| {
            // `metadata` follows symlinks, so a link to a folder lists as one.
            let meta = std::fs::metadata(e.path()).ok();
            let is_dir = meta.as_ref().is_some_and(|m| m.is_dir());
            FolderChild {
                name: wire::name_to_wire(&e.file_name()),
                is_dir,
                size: if is_dir {
                    0
                } else {
                    meta.map_or(0, |m| m.len())
                },
            }
        })
        .collect();
    sort_children(&mut children);
    Ok(children)
}

/// A folder's children, descending through a chain of single subfolders.
fn load_folder(dir: &Path) -> PreviewContent {
    let mut dir = dir.to_path_buf();
    let mut chain: Vec<String> = Vec::new();
    for _ in 0..MAX_FOLDER_DESCENT {
        let children = match read_children(&dir) {
            Ok(c) => c,
            Err(e) => return PreviewContent::Error(e.to_string()),
        };
        match children.as_slice() {
            [only] if only.is_dir => {
                dir.push(wire::native_name(&only.name));
                chain.push(only.name.clone());
            }
            _ => {
                return PreviewContent::Folder {
                    children,
                    collapsed_note: folder_chain_note(chain.len()),
                    collapsed_root: (!chain.is_empty()).then(|| chain.join("/")),
                }
            }
        }
    }
    PreviewContent::Folder {
        children: Vec::new(),
        collapsed_root: None,
        collapsed_note: None,
    }
}

/// A ZIP archive's top level from its central directory (nothing is
/// decompressed). Entries with unsafe names are skipped.
/// A ZIP's children through `explorer-platform`'s archive listing, the
/// WebView's (`list_archive_contents`): one level deep, descending while the
/// archive holds a single folder chain, folders first.
fn load_zip(path: &Path) -> PreviewContent {
    use explorer_platform::files::FileKind;
    match explorer_platform::archive::list_archive_contents_sync(&wire::to_wire(path)) {
        Ok(listing) => PreviewContent::Folder {
            collapsed_note: listing.root_folder.as_ref().map(|_| ARCHIVE_ROOT_NOTE),
            collapsed_root: listing.root_folder,
            children: listing
                .entries
                .into_iter()
                .map(|e| FolderChild {
                    is_dir: matches!(e.kind, FileKind::Directory),
                    size: e.size,
                    name: e.name,
                })
                .collect(),
        },
        Err(e) => PreviewContent::Error(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::Write as _;

    fn subject(path: &Path, is_dir: bool) -> PreviewSubject {
        let meta = fs::metadata(path).ok();
        PreviewSubject {
            path: wire::to_wire(path),
            name: wire::name_to_wire(path.file_name().unwrap()),
            is_dir,
            size: meta.map_or(0, |m| m.len()),
            mtime_secs: Some(1),
            mtime_nanos: 0,
        }
    }

    fn fake(name: &str) -> PreviewSubject {
        PreviewSubject {
            path: format!("/d/{name}"),
            name: name.into(),
            is_dir: false,
            size: 1,
            mtime_secs: Some(1),
            mtime_nanos: 0,
        }
    }

    #[test]
    fn a_stale_load_never_replaces_the_current_selection() {
        let mut st = PreviewState::default();
        let first = st.show(Some(fake("a.txt"))).unwrap();
        let second = st.show(Some(fake("b.txt"))).unwrap();
        let text = |t: &str| PreviewContent::Text {
            text: t.into(),
            truncated: None,
        };
        assert!(!st.apply(first.ticket, text("a")), "superseded");
        assert_eq!(st.content(), &PreviewContent::Loading { held: None });
        assert!(st.apply(second.ticket, text("b")));
        assert_eq!(st.content(), &text("b"));
        assert!(!st.apply(second.ticket, text("again")), "applied once");
    }

    #[test]
    fn reselecting_the_same_version_does_not_reload_but_a_new_version_does() {
        let mut st = PreviewState::default();
        let load = st.show(Some(fake("a.txt"))).unwrap();
        st.apply(load.ticket, PreviewContent::Unsupported);
        assert_eq!(st.show(Some(fake("a.txt"))), None);
        let mut changed = fake("a.txt");
        changed.size = 2;
        assert!(st.show(Some(changed)).is_some());
        assert_eq!(st.show(None), None);
        assert_eq!(st.content(), &PreviewContent::Empty);
    }

    #[test]
    fn content_at_hand_shows_at_once_and_supersedes_a_pending_load() {
        let mut st = PreviewState::default();
        let load = st.show(Some(fake("a.png"))).unwrap();
        let remembered = PreviewContent::Image {
            path: "/d/b.png".into(),
            pixels: Some((4, 4)),
            rendition: None,
        };
        st.show_ready(fake("b.png"), remembered.clone());
        assert!(!st.is_loading(), "nothing to wait for");
        assert_eq!(st.content(), &remembered);
        assert!(
            !st.apply(load.ticket, PreviewContent::Unsupported),
            "superseded"
        );
        assert_eq!(st.content(), &remembered);
        assert_eq!(st.show(Some(fake("b.png"))), None, "already shown");
    }

    #[test]
    fn a_late_rendition_lands_only_on_its_image_without_one() {
        let mut st = PreviewState::default();
        let load = st.show(Some(fake("a.jpg"))).unwrap();
        let img = |p: &str| PreviewContent::Image {
            path: p.into(),
            pixels: Some((9000, 9000)),
            rendition: None,
        };
        assert!(st.apply(load.ticket, img("/d/a.jpg")));
        assert!(
            !st.add_rendition("/d/b.jpg", "/c/b".into()),
            "another image"
        );
        assert!(st.add_rendition("/d/a.jpg", "/c/a".into()));
        assert!(
            !st.add_rendition("/d/a.jpg", "/c/a2".into()),
            "already has one"
        );
        let next = st.show(Some(fake("b.jpg"))).unwrap();
        assert!(
            !st.add_rendition("/d/a.jpg", "/c/a".into()),
            "a newer load is pending"
        );
        assert!(st.apply(next.ticket, img("/d/b.jpg")));
        assert!(!st.add_rendition("/d/a.jpg", "/c/a".into()), "moved on");
    }

    #[test]
    fn the_previous_image_is_held_only_for_the_next_image() {
        let mut st = PreviewState::default();
        let load = st.show(Some(fake("a.png"))).unwrap();
        st.apply(
            load.ticket,
            PreviewContent::Image {
                path: "/d/a.png".into(),
                pixels: Some((2, 2)),
                rendition: Some("/cache/a.preview.jpg".into()),
            },
        );
        st.show(Some(fake("b.png")));
        assert_eq!(
            st.content(),
            &PreviewContent::Loading {
                held: Some(("/cache/a.preview.jpg".into(), Some((2, 2))))
            }
        );
        st.show(Some(fake("c.png")));
        assert!(
            matches!(st.content(), PreviewContent::Loading { held: Some((p, _)) } if p == "/cache/a.preview.jpg"),
            "still the last shown image"
        );
        st.show(Some(fake("c.txt")));
        assert_eq!(st.content(), &PreviewContent::Loading { held: None });
    }

    #[test]
    fn preview_file_follows_a_single_selection_and_holds_while_loading() {
        use PaneSelection::{Many, Nothing, One};
        let a = fake("a.txt");
        assert_eq!(
            preview_file_for(One(a.clone()), false, "/d", None),
            Some(a.clone())
        );
        assert_eq!(preview_file_for(Many, true, "/d", Some(&a)), None);
        assert_eq!(preview_file_for(Nothing, false, "/d", Some(&a)), None);
        assert_eq!(
            preview_file_for(Nothing, true, "/d", Some(&a)),
            Some(a.clone())
        );
        assert_eq!(
            preview_file_for(Nothing, true, "/other", Some(&a)),
            None,
            "a file from another folder is never held"
        );
    }

    #[test]
    fn loads_text_markdown_csv_and_reports_binary() {
        let dir = tempfile::tempdir().unwrap();
        let p = |n: &str| dir.path().join(n);
        fs::write(p("a.txt"), "hello\nworld").unwrap();
        fs::write(p("a.md"), "# Title").unwrap();
        fs::write(p("a.csv"), "x,y\n1,2\n").unwrap();
        fs::write(p("bad.csv"), "x,y\n1,2,3\n").unwrap();
        fs::write(p("bin.txt"), [0xff, 0xfe, 0x01]).unwrap();
        assert_eq!(
            load(&subject(&p("a.txt"), false)),
            PreviewContent::Text {
                text: "hello\nworld".into(),
                truncated: None
            }
        );
        assert!(
            matches!(load(&subject(&p("a.md"), false)), PreviewContent::Markdown { source, .. } if source == "# Title")
        );
        assert!(
            matches!(load(&subject(&p("a.csv"), false)), PreviewContent::Csv { table } if table.rows == [vec!["1".to_string(), "2".into()]])
        );
        assert!(
            matches!(
                load(&subject(&p("bad.csv"), false)),
                PreviewContent::Text { .. }
            ),
            "malformed CSV shows as text"
        );
        assert_eq!(
            load(&subject(&p("bin.txt"), false)),
            PreviewContent::Error("File contains invalid UTF-8 (likely binary)".into())
        );
    }

    /// `preview-content.ts`: a file in a registered language under 50,000
    /// characters is code, highlighted; anything else stays plain text.
    #[test]
    fn code_files_are_highlighted_and_huge_or_unknown_ones_stay_text() {
        let dir = tempfile::tempdir().unwrap();
        let p = |n: &str| dir.path().join(n);
        fs::write(p("main.rs"), "fn main() {\n    let s = \"x\";\n}").unwrap();
        fs::write(p("Makefile"), "all:\n\techo hi").unwrap();
        fs::write(p("notes.txt"), "fn main() {}").unwrap();
        let wide = format!("{}\n", "x".repeat(400));
        fs::write(p("huge.rs"), wide.repeat(150)).unwrap();
        match load(&subject(&p("main.rs"), false)) {
            PreviewContent::Code {
                text,
                language,
                tokens,
                ..
            } => {
                assert_eq!(language, "rust");
                let tokens = tokens.expect("rust has a grammar");
                assert_eq!(tokens.len(), text.split('\n').count(), "a line each");
                assert!(
                    tokens[0]
                        .iter()
                        .any(|(_, k)| *k == crate::domain::syntax::TokenKind::Keyword),
                    "`fn` is a keyword: {tokens:?}"
                );
            }
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            load(&subject(&p("Makefile"), false)),
            PreviewContent::Code {
                language: "makefile",
                ..
            }
        ));
        assert!(matches!(
            load(&subject(&p("notes.txt"), false)),
            PreviewContent::Text { .. }
        ));
        assert!(
            matches!(
                load(&subject(&p("huge.rs"), false)),
                PreviewContent::Text { .. }
            ),
            "60,000 characters is past the highlighter's limit"
        );
    }

    /// `LB:code-preview-font`: Kotlin, Swift, SCSS, INI and TOML files
    /// preview highlighted, not as plain text.
    #[test]
    fn kotlin_swift_scss_ini_and_toml_files_preview_highlighted() {
        let dir = tempfile::tempdir().unwrap();
        for (name, body) in [
            ("a.kt", "fun main() {}"),
            ("a.swift", "func main() {}"),
            ("a.scss", "$a: 1; // c"),
            ("a.ini", "[s]\n# c\nk = 1"),
            ("a.toml", "[s]\n# c\nk = 1"),
        ] {
            let path = dir.path().join(name);
            fs::write(&path, body).unwrap();
            match load(&subject(&path, false)) {
                PreviewContent::Code { tokens, .. } => {
                    let tokens = tokens.unwrap_or_else(|| panic!("{name} has a grammar"));
                    assert!(
                        tokens
                            .iter()
                            .flatten()
                            .any(|(_, k)| *k != crate::domain::syntax::TokenKind::Plain),
                        "{name} draws more than plain text: {tokens:?}"
                    );
                }
                other => panic!("{name}: {other:?}"),
            }
        }
    }

    #[test]
    fn text_over_the_read_limit_shows_its_start_and_html_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        // Just over the limit, in lines that do not divide it evenly.
        let rows = TEXT_READ_LIMIT as usize / 7 + 10;
        let big: String = "abcdef\n".repeat(rows);
        for name in ["big.txt", "big.rs", "big.md"] {
            let path = dir.path().join(name);
            fs::write(&path, &big).unwrap();
            let content = load(&subject(&path, false));
            let (text, note) = match &content {
                PreviewContent::Text { text, .. } | PreviewContent::Code { text, .. } => {
                    (text.clone(), content.truncated().map(|t| t.note()))
                }
                PreviewContent::Markdown { source, .. } => {
                    (source.clone(), content.truncated().map(|t| t.note()))
                }
                other => panic!("{name}: {other:?}"),
            };
            assert!(text.starts_with("abcdef\nabcdef"), "{name}");
            let note = note.unwrap_or_default();
            assert!(
                note.starts_with("Showing first 200 of more than "),
                "{name}: {note}"
            );
        }
        // A cut file with few lines says how much it shows.
        let wide = dir.path().join("wide.txt");
        fs::write(
            &wide,
            format!("{}\n{}", "a".repeat(400_000), "b".repeat(200_000)),
        )
        .unwrap();
        let content = load(&subject(&wide, false));
        assert_eq!(
            content.truncated().map(|t| t.note()),
            Some("Showing the first 512 KB of this file".into())
        );
        // A CSV cut mid-row keeps whole rows only.
        let csv = dir.path().join("big.csv");
        fs::write(&csv, format!("a,b\n{}", "1,2\n".repeat(200_000))).unwrap();
        match load(&subject(&csv, false)) {
            PreviewContent::Csv { table } => {
                assert_eq!(table.rows.len(), 200);
                assert!(table.truncated().unwrap().note().contains("more than"));
            }
            other => panic!("{other:?}"),
        }
        let html = dir.path().join("big.html");
        fs::write(&html, &big).unwrap();
        assert!(
            matches!(load(&subject(&html, false)), PreviewContent::Error(m) if m.starts_with("File too large"))
        );
        // Binary data over the limit is still refused.
        let bin = dir.path().join("bin.txt");
        fs::write(&bin, vec![0xffu8; TEXT_READ_LIMIT as usize + 5]).unwrap();
        assert!(matches!(
            load(&subject(&bin, false)),
            PreviewContent::Error(_)
        ));
    }

    #[test]
    fn long_text_within_the_read_limit_is_cut_at_200_lines() {
        let dir = tempfile::tempdir().unwrap();
        let long = dir.path().join("long.rs");
        fs::write(&long, "x\n".repeat(300)).unwrap();
        let content = load(&subject(&long, false));
        assert_eq!(
            content.truncated().map(|t| t.note()),
            Some("Showing first 200 of 301 lines".into())
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_fifo_is_not_opened() {
        let dir = tempfile::tempdir().unwrap();
        let fifo = dir.path().join("pipe.txt");
        let c = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).unwrap();
        // SAFETY: a valid NUL-terminated path.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o644) }, 0);
        assert_eq!(
            load(&subject(&fifo, false)),
            PreviewContent::Error("Not a regular file".into())
        );
    }

    #[test]
    fn folders_list_children_and_descend_single_subfolder_chains() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        fs::create_dir_all(root.join("only/inner")).unwrap();
        fs::write(root.join("only/inner/a.txt"), "a").unwrap();
        fs::write(root.join("only/inner/b.txt"), "bb").unwrap();
        match load(&subject(&root, true)) {
            PreviewContent::Folder {
                children,
                collapsed_root,
                collapsed_note,
            } => {
                assert_eq!(collapsed_root.as_deref(), Some("only/inner"));
                assert_eq!(collapsed_note, Some("single-folder chain"));
                assert_eq!(
                    children
                        .iter()
                        .map(|c| (c.name.as_str(), c.size))
                        .collect::<Vec<_>>(),
                    [("a.txt", 1), ("b.txt", 2)]
                );
            }
            other => panic!("{other:?}"),
        }
        fs::create_dir(root.join("second")).unwrap();
        assert!(matches!(load(&subject(&root, true)),
            PreviewContent::Folder { collapsed_root: None, children, .. } if children.len() == 2));
    }

    #[test]
    fn zip_archives_list_their_top_level() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.zip");
        let mut zw = zip::ZipWriter::new(fs::File::create(&path).unwrap());
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        zw.start_file("pkg/readme.txt", opts).unwrap();
        zw.write_all(b"hi").unwrap();
        zw.start_file("pkg/src/main.rs", opts).unwrap();
        zw.write_all(b"fn main(){}").unwrap();
        zw.finish().unwrap();
        match load(&subject(&path, false)) {
            PreviewContent::Folder {
                children,
                collapsed_root,
                collapsed_note,
            } => {
                assert_eq!(collapsed_root.as_deref(), Some("pkg"));
                assert_eq!(collapsed_note, Some("single top-level folder"));
                assert_eq!(
                    children
                        .iter()
                        .map(|c| (c.name.as_str(), c.is_dir))
                        .collect::<Vec<_>>(),
                    [("src", true), ("readme.txt", false)]
                );
            }
            other => panic!("{other:?}"),
        }
        let junk = dir.path().join("junk.zip");
        fs::write(&junk, b"not a zip").unwrap();
        assert!(
            matches!(load(&subject(&junk, false)), PreviewContent::Error(m) if m.starts_with("Failed to read ZIP archive"))
        );
    }

    #[test]
    fn images_report_header_dimensions_and_unreadable_files_error() {
        let dir = tempfile::tempdir().unwrap();
        let png = dir.path().join("a.png");
        image::RgbaImage::new(3, 2).save(&png).unwrap();
        assert_eq!(
            load(&subject(&png, false)),
            PreviewContent::Image {
                path: wire::to_wire(&png),
                pixels: Some((3, 2)),
                rendition: None,
            }
        );
        let svg = dir.path().join("a.svg");
        fs::write(
            &svg,
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="30"></svg>"#,
        )
        .unwrap();
        assert!(matches!(
            load(&subject(&svg, false)),
            PreviewContent::Image {
                pixels: Some((40, 30)),
                ..
            }
        ));
        let missing = PreviewSubject {
            path: wire::to_wire(&dir.path().join("gone.png")),
            name: "gone.png".into(),
            is_dir: false,
            size: 0,
            mtime_secs: None,
            mtime_nanos: 0,
        };
        assert_eq!(
            load(&missing),
            PreviewContent::Error("Cannot preview image".into())
        );
        // A header that does not parse cannot draw either.
        let corrupt = dir.path().join("bad.png");
        fs::write(&corrupt, b"not a png").unwrap();
        assert_eq!(
            load(&subject(&corrupt, false)),
            PreviewContent::Error("Cannot preview image".into())
        );
    }

    /// A PNG claiming `w`x`h` in a valid header (CRCs and all), with no
    /// pixel data.
    fn png_header(w: u32, h: u32) -> Vec<u8> {
        fn crc32(bytes: &[u8]) -> u32 {
            let mut crc = !0u32;
            for &b in bytes {
                crc ^= b as u32;
                for _ in 0..8 {
                    crc = if crc & 1 != 0 {
                        (crc >> 1) ^ 0xEDB8_8320
                    } else {
                        crc >> 1
                    };
                }
            }
            !crc
        }
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut ihdr = w.to_be_bytes().to_vec();
        ihdr.extend(h.to_be_bytes());
        ihdr.extend([8, 6, 0, 0, 0]);
        // The header, then an empty first data chunk: the decoder reads
        // the header up to there.
        for (kind, data) in [(&b"IHDR"[..], ihdr), (b"IDAT", vec![]), (b"IEND", vec![])] {
            let mut chunk = kind.to_vec();
            chunk.extend(&data);
            png.extend((data.len() as u32).to_be_bytes());
            png.extend(&chunk);
            png.extend(crc32(&chunk).to_be_bytes());
        }
        png
    }

    /// #208 (A:185): a crafted header claiming 65500x65500 would have the
    /// picture decoder allocate ~16 GB, and an oversized file is read
    /// whole; neither reaches the decoder.
    #[test]
    fn crafted_or_oversized_images_are_refused_before_decoding() {
        let dir = tempfile::tempdir().unwrap();
        let ok = dir.path().join("ok.png");
        fs::write(&ok, png_header(640, 480)).unwrap();
        assert!(
            matches!(
                load(&subject(&ok, false)),
                PreviewContent::Image {
                    pixels: Some((640, 480)),
                    ..
                }
            ),
            "the header alone gives the size"
        );
        let bomb = dir.path().join("bomb.png");
        fs::write(&bomb, png_header(65_500, 65_500)).unwrap();
        assert_eq!(
            load(&subject(&bomb, false)),
            PreviewContent::Error("Cannot preview image".into())
        );
        let huge = dir.path().join("huge.png");
        let file = fs::File::create(&huge).unwrap();
        // Sparse: no disk is used.
        file.set_len(explorer_platform::thumbnails::MAX_IMAGE_FILE_BYTES + 1)
            .unwrap();
        assert_eq!(
            load(&subject(&huge, false)),
            PreviewContent::Error("Cannot preview image".into())
        );
    }

    /// A GIF of `frames` 1×1 images on a `w`×`h` screen.
    fn gif(w: u16, h: u16, frames: u32) -> Vec<u8> {
        let mut b = b"GIF89a".to_vec();
        b.extend(w.to_le_bytes());
        b.extend(h.to_le_bytes());
        b.extend([0x80, 0, 0, 0, 0, 0, 255, 255, 255]);
        for _ in 0..frames {
            b.extend([0x21, 0xF9, 4, 0, 10, 0, 0, 0]);
            b.extend([0x2C, 0, 0, 0, 0, 1, 0, 1, 0, 0, 2, 1, 0x44, 0]);
        }
        b.push(0x3B);
        b
    }

    /// The reviewer's bypasses (#208, A:185): the budget comes from the
    /// content, whatever the name, and counts what the decode keeps.
    #[test]
    fn the_image_budget_reads_the_content_not_the_name() {
        let dir = tempfile::tempdir().unwrap();
        let write = |name: &str, bytes: &[u8]| {
            let path = dir.path().join(name);
            fs::write(&path, bytes).unwrap();
            load(&subject(&path, false))
        };
        let refused = PreviewContent::Error("Cannot preview image".into());
        assert_eq!(
            write("bomb.svg", &gif(65_535, 65_535, 2)),
            refused,
            "a GIF named .svg: past 16384 a side"
        );
        assert_eq!(write("broken.svg", b"<svg width="), refused);
        assert_eq!(write("icon.icns", b"icns\0\0\0\x10it32\0\0\0\x08"), refused);
        assert_eq!(write("photo.avif", b"\0\0\0\x1cftypavif\0\0\0\0"), refused);
        // 22 KB holding 1000 frames of 8192²: its decoder would hold three
        // canvases past the budget before the first frame.
        assert_eq!(write("bomb.gif", &gif(8192, 8192, 1000)), refused);
        // 1000 frames of 4096²: shown (the decode keeps its first frame).
        assert!(matches!(
            write("bomb.gif", &gif(4096, 4096, 1000)),
            PreviewContent::Image {
                pixels: Some((4096, 4096)),
                ..
            }
        ));
        assert!(matches!(
            write("spin.gif", &gif(30, 20, 12)),
            PreviewContent::Image {
                pixels: Some((30, 20)),
                ..
            }
        ));
        let big_svg =
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="8192" height="8192"></svg>"#;
        assert!(matches!(
            write("big.svg", big_svg.as_bytes()),
            PreviewContent::Image {
                pixels: Some((8192, 8192)),
                ..
            }
        ));
    }

    #[test]
    fn video_and_pdf_are_read_by_their_viewers() {
        assert_eq!(
            load(&fake("a.mp4")),
            PreviewContent::Video {
                path: fake("a.mp4").path
            },
            "the player probes it"
        );
        assert_eq!(
            load(&fake("a.pdf")),
            PreviewContent::Pdf {
                path: fake("a.pdf").path
            },
            "the viewer reads it"
        );
    }
}
