//! Read-only ZIP archive listing for the Preview pane. Compress and extract
//! stay in the app (`src-tauri/src/archive.rs`): they run under mutation
//! admission, file history and renderer ownership, and report progress
//! through the app's Tauri progress tracker.
#![allow(clippy::disallowed_methods)] // Retire-when: #1638 closed (non-UTF-8 names, ADR 0031)

use crate::error::AppError;
use crate::files::{FileEntry, FileKind};
use chrono::{DateTime, Local};
use std::collections::BTreeMap;
use std::fs;

/// Preview listing of a ZIP archive: its entries plus, when the archive's
/// sole top-level item is a directory, the name of that directory we
/// descended into (so the UI can show "contains one folder: X").
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveListing {
    pub entries: Vec<FileEntry>,
    pub root_folder: Option<String>,
}

/// List the contents of a ZIP archive (one level deep) for the preview pane —
/// mirrors how a folder preview shows its direct children. If the only
/// top-level item is a directory, descend into it and report its name as
/// `root_folder`. Directories sort first, then alphabetically.
pub async fn list_archive_contents(archive_path: String) -> Result<ArchiveListing, AppError> {
    let started_at = std::time::Instant::now();
    let log_path = archive_path.clone();
    let result = tokio::task::spawn_blocking(move || list_archive_contents_sync(&archive_path))
        .await
        .map_err(|e| AppError::Other(format!("Task join error: {}", e)))?;
    match result {
        Ok(listing) => {
            log::debug!(
                "preview list_archive_contents completed: path={log_path:?}, entries={}, elapsed={:?}",
                listing.entries.len(),
                started_at.elapsed()
            );
            Ok(listing)
        }
        Err(error) => {
            log::warn!(
                "preview list_archive_contents failed: path={log_path:?}, elapsed={:?}, error={error}",
                started_at.elapsed()
            );
            Err(error)
        }
    }
}

/// One zip entry reduced to its path components + classification.
struct ZipEntryInfo {
    comps: Vec<String>,
    is_dir: bool,
    size: u64,
}

/// Collapse entries to the level directly under `prefix`: the component at
/// index `prefix.len()` of every entry that nests below `prefix`. A name is a
/// directory if anything nests deeper under it, or its own entry is a dir.
/// Returns `name -> (is_dir, size)`.
fn level_under(entries: &[ZipEntryInfo], prefix: &[String]) -> BTreeMap<String, (bool, u64)> {
    let depth = prefix.len();
    let mut level: BTreeMap<String, (bool, u64)> = BTreeMap::new();
    for e in entries {
        if e.comps.len() <= depth || e.comps[..depth] != *prefix {
            continue;
        }
        let name = e.comps[depth].clone();
        let has_more = e.comps.len() > depth + 1;
        let is_dir = has_more || (e.comps.len() == depth + 1 && e.is_dir);
        let size = if is_dir { 0 } else { e.size };
        level
            .entry(name)
            .and_modify(|(d, s)| {
                if is_dir {
                    *d = true;
                } else {
                    *s = size;
                }
            })
            .or_insert((is_dir, size));
    }
    level
}

pub fn list_archive_contents_sync(archive_path: &str) -> Result<ArchiveListing, AppError> {
    let path = crate::wire_path::decode(archive_path)?;
    let path = path.as_ref();
    if !path.exists() {
        return Err(AppError::NotFound(archive_path.to_string()));
    }

    // ZIP entries carry no per-file mtime we surface here; use the archive's
    // own mtime for every row (the preview row doesn't display it anyway).
    let modified = fs::metadata(path)
        .and_then(|m| m.modified())
        .map(|t| {
            DateTime::<Local>::from(t)
                .format("%Y-%m-%dT%H:%M:%S")
                .to_string()
        })
        .unwrap_or_default();

    let file = fs::File::open(path)?;
    let mut zip = zip::ZipArchive::new(file)
        .map_err(|e| AppError::Other(format!("Failed to read ZIP archive: {}", e)))?;

    // Read every entry's path components once (metadata only, no decoding).
    let mut infos: Vec<ZipEntryInfo> = Vec::with_capacity(zip.len());
    for i in 0..zip.len() {
        let entry = zip
            .by_index(i)
            .map_err(|e| AppError::Other(format!("Failed to read ZIP entry: {}", e)))?;
        let Some(enclosed) = entry.enclosed_name() else {
            continue; // skip entries with unsafe/invalid names
        };
        let comps: Vec<String> = enclosed
            .components()
            .map(|c| c.as_os_str().to_string_lossy().to_string())
            .filter(|c| !c.is_empty())
            .collect();
        if comps.is_empty() {
            continue;
        }
        infos.push(ZipEntryInfo {
            comps,
            is_dir: entry.is_dir(),
            size: entry.size(),
        });
    }

    // Start at the top level and keep descending while the sole entry at the
    // current level is a directory, so a single-root archive — or a chain of
    // nested single folders (a/b/c/…) — shows the useful contents instead of
    // one lonely folder. `root_folder` reports the descended path (e.g. "a/b").
    let mut prefix: Vec<String> = Vec::new();
    loop {
        let level = level_under(&infos, &prefix);
        if level.len() != 1 {
            break;
        }
        let (name, (is_dir, _)) = level.iter().next().unwrap();
        if !*is_dir {
            break;
        }
        prefix.push(name.clone());
    }
    let root_folder = if prefix.is_empty() {
        None
    } else {
        Some(prefix.join("/"))
    };
    let level = level_under(&infos, &prefix);

    let mut entries: Vec<FileEntry> = level
        .into_iter()
        .map(|(name, (is_dir, size))| {
            let mut full = prefix.clone();
            full.push(name.clone());
            FileEntry {
                path: format!("{}!/{}", archive_path, full.join("/")),
                kind: if is_dir {
                    FileKind::Directory
                } else {
                    FileKind::File
                },
                size,
                modified: modified.clone(),
                modified_nanos: 0,
                is_symlink: false,
                symlink_target: None,
                is_empty: None,
                is_git_repo: false, // synthetic entries inside an archive, not real dirs
                name,
            }
        })
        .collect();

    entries.sort_by(|a, b| {
        let a_dir = matches!(a.kind, FileKind::Directory);
        let b_dir = matches!(b.kind, FileKind::Directory);
        b_dir
            .cmp(&a_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });

    Ok(ArchiveListing {
        entries,
        root_folder,
    })
}
