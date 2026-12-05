//! Preview pane model (`state/preview-content.ts`, `domain/preview-kind.ts`
//! `previewFileFor`): which file the preview shows, ticketed content loads
//! so a stale load can never replace a newer selection's content, and the
//! blocking loader the view runs on the background executor.

use std::future::Future;
use std::io::Read as _;
use std::path::Path;

use crate::domain::preview::{
    self, archive_listing, decode_text, folder_chain_note, parse_csv, preview_lines, sort_children,
    ArchiveItem, CsvPreview, FolderChild, PreviewKind, Truncated, ARCHIVE_ROOT_NOTE, CSV_ROW_LIMIT,
    MARKDOWN_RENDER_LIMIT, MAX_FOLDER_DESCENT, TEXT_READ_LIMIT,
};
use crate::domain::{paths, wire};

/// The file a preview shows, with the version that keys its content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewSubject {
    /// Wire path (ADR 0031).
    pub path: String,
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub mtime_secs: Option<i64>,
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
    /// failed or skipped rendition draw the original.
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
    Markdown {
        source: String,
        truncated: Option<Truncated>,
    },
    Html {
        source: String,
    },
    /// Plain text or code, monospace.
    Text {
        text: String,
        truncated: Option<Truncated>,
    },
}

impl PreviewContent {
    pub fn truncated(&self) -> Option<Truncated> {
        match self {
            PreviewContent::Csv { table } => table.truncated(),
            PreviewContent::Markdown { truncated, .. } | PreviewContent::Text { truncated, .. } => {
                *truncated
            }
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

    /// Forgets the shown version so the next [`show`](Self::show) reloads
    /// (the file changed on disk without a new size or mtime).
    pub fn invalidate(&mut self) {
        self.shown = None;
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

/// Reads what the preview shows for `subject`.
pub fn load(subject: &PreviewSubject) -> PreviewContent {
    let path = wire::native(&subject.path);
    match subject.kind() {
        PreviewKind::Directory => load_folder(&path),
        PreviewKind::Zip => load_zip(&path),
        PreviewKind::Image => match image_pixels(&path) {
            Ok(pixels) => PreviewContent::Image {
                path: subject.path.clone(),
                pixels,
                rendition: None,
            },
            Err(()) => PreviewContent::Error("Cannot preview image".into()),
        },
        kind if kind.reads_text() => match read_text(&path) {
            Ok(text) => text_content(kind, text),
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

fn text_content(kind: PreviewKind, text: String) -> PreviewContent {
    match kind {
        PreviewKind::Html => return PreviewContent::Html { source: text },
        PreviewKind::Csv => {
            if let Some(table) = parse_csv(&text, CSV_ROW_LIMIT) {
                return PreviewContent::Csv { table };
            }
        }
        _ => {}
    }
    let (shown, truncated) = preview_lines(&text);
    if kind == PreviewKind::Markdown && shown.chars().count() < MARKDOWN_RENDER_LIMIT {
        PreviewContent::Markdown {
            source: shown,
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
/// (a FIFO would block), bounded even if the file grows, UTF-8 only.
pub fn read_text(path: &Path) -> Result<String, String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("Not a regular file".into());
    }
    if meta.len() > TEXT_READ_LIMIT {
        return Err(format!(
            "File too large: {} bytes (limit: {TEXT_READ_LIMIT})",
            meta.len()
        ));
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    std::fs::File::open(path)
        .and_then(|f| f.take(TEXT_READ_LIMIT + 1).read_to_end(&mut bytes))
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > TEXT_READ_LIMIT {
        return Err(format!(
            "File too large: exceeds limit of {TEXT_READ_LIMIT} bytes"
        ));
    }
    decode_text(bytes)
}

/// Header-only dimensions. `Ok(None)` for an image whose size is unknown
/// but which may still render; `Err` when the file cannot be read at all.
fn image_pixels(path: &Path) -> Result<Option<(u32, u32)>, ()> {
    let meta = std::fs::metadata(path).map_err(|_| ())?;
    if !meta.is_file() {
        return Err(());
    }
    let is_svg = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("svg"));
    if is_svg {
        let data = std::fs::read(path).map_err(|_| ())?;
        return Ok(usvg::Tree::from_data(&data, &usvg::Options::default())
            .ok()
            .map(|t| {
                let size = t.size();
                (size.width().round() as u32, size.height().round() as u32)
            }));
    }
    Ok(image::ImageReader::open(path)
        .and_then(|r| r.with_guessed_format())
        .ok()
        .and_then(|r| r.into_dimensions().ok()))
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
fn load_zip(path: &Path) -> PreviewContent {
    let listing = std::fs::File::open(path)
        .map_err(|e| e.to_string())
        .and_then(|f| {
            zip::ZipArchive::new(f).map_err(|e| format!("Failed to read ZIP archive: {e}"))
        })
        .and_then(|mut archive| {
            let mut items = Vec::with_capacity(archive.len());
            for i in 0..archive.len() {
                let entry = archive
                    .by_index_raw(i)
                    .map_err(|e| format!("Failed to read ZIP entry: {e}"))?;
                let Some(enclosed) = entry.enclosed_name() else {
                    continue;
                };
                let components: Vec<String> = enclosed
                    .components()
                    .map(|c| wire::name_to_wire(c.as_os_str()))
                    .filter(|c| !c.is_empty())
                    .collect();
                if !components.is_empty() {
                    items.push(ArchiveItem {
                        components,
                        is_dir: entry.is_dir(),
                        size: entry.size(),
                    });
                }
            }
            Ok(archive_listing(&items))
        });
    match listing {
        Ok(listing) => PreviewContent::Folder {
            collapsed_note: listing.root.as_ref().map(|_| ARCHIVE_ROOT_NOTE),
            collapsed_root: listing.root,
            children: listing.children,
        },
        Err(message) => PreviewContent::Error(message),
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
        }
    }

    fn fake(name: &str) -> PreviewSubject {
        PreviewSubject {
            path: format!("/d/{name}"),
            name: name.into(),
            is_dir: false,
            size: 1,
            mtime_secs: Some(1),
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
        assert!(st.show(Some(changed.clone())).is_some());
        st.invalidate();
        assert!(
            st.show(Some(changed)).is_some(),
            "invalidate forces a reload"
        );
        assert_eq!(st.show(None), None);
        assert_eq!(st.content(), &PreviewContent::Empty);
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

    #[test]
    fn text_over_the_read_limit_is_refused_and_long_text_is_cut() {
        let dir = tempfile::tempdir().unwrap();
        let big = dir.path().join("big.txt");
        let mut f = fs::File::create(&big).unwrap();
        f.write_all(&vec![b'a'; TEXT_READ_LIMIT as usize + 1])
            .unwrap();
        assert!(
            matches!(load(&subject(&big, false)), PreviewContent::Error(m) if m.starts_with("File too large"))
        );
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
        };
        assert_eq!(
            load(&missing),
            PreviewContent::Error("Cannot preview image".into())
        );
    }

    #[test]
    fn video_and_pdf_have_no_native_viewer() {
        assert_eq!(load(&fake("a.mp4")), PreviewContent::Unsupported);
        assert_eq!(load(&fake("a.pdf")), PreviewContent::Unsupported);
    }
}
