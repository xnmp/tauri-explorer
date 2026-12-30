//! Folder previews (#146).
//!
//! A folder preview names up to FOLDER_PREVIEW_MAX_IMAGES representative images
//! directly inside a folder (non-recursive) so the frontend can composite them
//! into the folder tile at large/XL sizes. It deliberately returns *paths*, not
//! pixels — the per-image thumbnail pipeline above supplies the bitmaps, so
//! previews share its cache and invalidation. Selection rules mirror
//! src/lib/domain/folder-preview.ts (the canonical, unit-tested spec).

use super::*;

pub const FOLDER_PREVIEW_MAX_IMAGES: usize = 3;
/// Bound on directory entries examined so huge folders can't stall the scan.
pub(super) const FOLDER_PREVIEW_SCAN_CAP: usize = 4096;

#[derive(Debug, Clone, serde::Serialize)]
pub struct FolderPreview {
    pub folder_path: String,
    pub image_paths: Vec<String>,
    /// How many images the folder has; `None` when it has more entries than
    /// are examined.
    pub image_count: Option<usize>,
    /// The folder's only subfolder, when that is where its images were looked
    /// for: it has none of its own (#2631).
    pub subfolder: Option<String>,
    /// Changes whenever the mtime of the folder (or of `subfolder`) or the
    /// chosen image set (paths + their mtimes) changes; equal fingerprints
    /// mean an identical rendered preview.
    pub fingerprint: String,
}

fn is_hidden_preview_name(name: &str) -> bool {
    name.starts_with('.') || name.starts_with("~$")
}

fn hash_mtime(hasher: &mut Sha256, path: &Path) {
    if let Ok(d) = fs::metadata(path)
        .and_then(|md| md.modified())
        .map(|m| m.duration_since(std::time::UNIX_EPOCH).unwrap_or_default())
    {
        hasher.update(d.as_secs().to_le_bytes());
        hasher.update(d.subsec_nanos().to_le_bytes());
    }
}

/// What a folder holds for a preview of it.
#[derive(Default)]
struct PreviewScan {
    /// In byte order, which matches the frontend spec's `Array#sort`.
    images: Vec<PathBuf>,
    /// How many `images` there are, unless not every entry was examined.
    count: Option<usize>,
    /// Its visible subfolder, if it has just one.
    only_subfolder: Option<PathBuf>,
}

fn scan_preview_folder(dir: &Path) -> std::io::Result<PreviewScan> {
    let mut entries = fs::read_dir(dir)?.flatten();
    let visible = (entries.by_ref())
        .take(FOLDER_PREVIEW_SCAN_CAP)
        .filter(|e| {
            let name = e.file_name();
            name.to_str().is_none_or(|n| !is_hidden_preview_name(n))
        });
    let (mut images, mut subfolders) = (Vec::new(), Vec::new());
    for entry in visible {
        let path = entry.path();
        // A link's own type names neither.
        let is = |want: fn(&fs::FileType) -> bool, follow: fn(&Path) -> bool| {
            (entry.file_type()).is_ok_and(|t| want(&t) || t.is_symlink() && follow(&path))
        };
        if is(fs::FileType::is_dir, Path::is_dir) {
            subfolders.push(path);
        } else if is_supported_image(&path)
            && path.file_name().is_some_and(|n| n.to_str().is_some())
            && is(fs::FileType::is_file, Path::is_file)
        {
            images.push(path);
        }
    }
    images.sort();
    let all = entries.next().is_none();
    Ok(PreviewScan {
        count: all.then_some(images.len()),
        images,
        only_subfolder: (all && subfolders.len() == 1).then(|| subfolders.remove(0)),
    })
}

pub(super) fn get_folder_preview_sync(path: String) -> Result<FolderPreview, AppError> {
    let dir = crate::wire_path::decode(&path)?.into_owned();
    if !dir.is_dir() {
        return Err(AppError::InvalidPath(format!("Not a directory: {}", path)));
    }

    let mut scan = scan_preview_folder(&dir).map_err(AppError::Io)?;
    // A folder that only wraps another shows that one's images. It is not
    // looked past, so links that lead back here cannot make this run on.
    let subfolder = scan
        .only_subfolder
        .take()
        .filter(|_| scan.images.is_empty());
    if let Some(inner) = subfolder.as_deref().map(scan_preview_folder) {
        scan = inner.unwrap_or_default();
    }
    let PreviewScan {
        mut images, count, ..
    } = scan;
    images.truncate(FOLDER_PREVIEW_MAX_IMAGES);

    let mut hasher = Sha256::new();
    for read in std::iter::once(&dir).chain(&subfolder) {
        hasher.update(crate::wire_path::encode_path(read).as_bytes());
        hash_mtime(&mut hasher, read);
    }
    for img in &images {
        hasher.update(crate::wire_path::encode_path(img).as_bytes());
        hash_mtime(&mut hasher, img);
    }

    Ok(FolderPreview {
        folder_path: path,
        image_paths: images
            .into_iter()
            .map(|p| crate::wire_path::encode_path(&p).into_owned())
            .collect(),
        image_count: count,
        subfolder: subfolder.map(|p| crate::wire_path::encode_path(&p).into_owned()),
        fingerprint: hex::encode(&hasher.finalize()[..8]),
    })
}
