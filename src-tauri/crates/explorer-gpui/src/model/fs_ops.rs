//! Filesystem mutations behind the views. Errors carry the WebView shell's
//! user-facing strings (`src-tauri/src/error.rs`, `entry_plan.rs`).
//!
//! These call `std::fs` and the `trash` crate directly. The Tauri shell's
//! batch worker, history receipts and recovery (`files/`) are Tauri-coupled
//! today; once Stage A lifts them into `explorer-platform` this module
//! becomes a thin adapter over them (ADR 0032, parity ledger "File ops").

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::domain::naming::{check_new_name, copy_name};
use crate::domain::wire;

pub fn already_exists(path: &Path) -> String {
    format!("Path already exists: {}", path.display())
}

fn io_message(e: &io::Error) -> String {
    match e.kind() {
        io::ErrorKind::PermissionDenied => format!("Permission denied: {e}"),
        io::ErrorKind::NotFound => format!("Not found: {e}"),
        _ => e.to_string(),
    }
}

fn exists_no_follow(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

pub fn create_dir(dir: &Path, name: &str) -> Result<PathBuf, String> {
    if let Some(msg) = check_new_name(name) {
        return Err(msg);
    }
    let target = dir.join(name);
    match fs::create_dir(&target) {
        Ok(()) => Ok(target),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Err(already_exists(&target)),
        Err(e) => Err(io_message(&e)),
    }
}

pub fn create_file(dir: &Path, name: &str) -> Result<PathBuf, String> {
    if let Some(msg) = check_new_name(name) {
        return Err(msg);
    }
    let target = dir.join(name);
    match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&target)
    {
        Ok(_) => Ok(target),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Err(already_exists(&target)),
        Err(e) => Err(io_message(&e)),
    }
}

/// Renames within the same directory. A case-only change is allowed even on
/// case-insensitive filesystems.
pub fn rename(path: &Path, new_name: &str) -> Result<PathBuf, String> {
    if let Some(msg) = check_new_name(new_name) {
        return Err(msg);
    }
    let parent = path
        .parent()
        .ok_or_else(|| "Cannot rename the root".to_string())?;
    let target = parent.join(new_name);
    let case_only = path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|old| old != new_name && old.eq_ignore_ascii_case(new_name));
    if !case_only && exists_no_follow(&target) {
        return Err(already_exists(&target));
    }
    fs::rename(path, &target).map_err(|e| io_message(&e))?;
    Ok(target)
}

pub fn trash(paths: &[PathBuf]) -> Result<(), String> {
    trash::delete_all(paths).map_err(|e| e.to_string())
}

pub fn delete_permanently(paths: &[PathBuf]) -> Result<(), String> {
    for path in paths {
        let meta = fs::symlink_metadata(path).map_err(|e| io_message(&e))?;
        let result = if meta.is_dir() {
            fs::remove_dir_all(path)
        } else {
            fs::remove_file(path)
        };
        result.map_err(|e| io_message(&e))?;
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferMode {
    Copy,
    Move,
}

/// One planned paste item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PasteItem {
    pub source: PathBuf,
    pub target: PathBuf,
    /// The target exists and the user must choose Replace or Skip.
    pub conflict: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resolution {
    Replace,
    Skip,
}

/// Plans a paste into `dest`. Copying an entry into its own directory takes
/// a " - Copy" name instead of conflicting; moving into the same directory
/// is a no-op and is dropped. A folder can never be pasted into itself.
pub fn plan_paste(
    sources: &[PathBuf],
    dest: &Path,
    mode: TransferMode,
) -> Result<Vec<PasteItem>, String> {
    let mut items = Vec::with_capacity(sources.len());
    for source in sources {
        let name = source
            .file_name()
            .ok_or_else(|| format!("Invalid source: {}", source.display()))?;
        if dest.starts_with(source) {
            return Err(format!(
                "Cannot paste a folder into itself: {}",
                source.display()
            ));
        }
        let same_dir = source.parent() == Some(dest);
        if same_dir && mode == TransferMode::Move {
            continue;
        }
        let target = if same_dir {
            let is_dir = fs::symlink_metadata(source)
                .map(|m| m.is_dir())
                .unwrap_or(false);
            // Name arithmetic on the wire form keeps non-UTF-8 bytes intact.
            let name = wire::name_to_wire(name);
            let copy = copy_name(&name, is_dir, |candidate| {
                exists_no_follow(&dest.join(wire::native_name(candidate)))
            });
            dest.join(wire::native_name(&copy))
        } else {
            dest.join(name)
        };
        let conflict = exists_no_follow(&target);
        items.push(PasteItem {
            source: source.clone(),
            target,
            conflict,
        });
    }
    Ok(items)
}

/// Performs one planned item; returns the created path, or `None` when skipped.
pub fn execute(
    item: &PasteItem,
    mode: TransferMode,
    resolution: Resolution,
) -> Result<Option<PathBuf>, String> {
    if item.conflict {
        if resolution == Resolution::Skip {
            return Ok(None);
        }
        delete_permanently(std::slice::from_ref(&item.target))?;
    }
    match mode {
        TransferMode::Copy => copy_tree(&item.source, &item.target).map_err(|e| io_message(&e))?,
        TransferMode::Move => {
            if let Err(e) = fs::rename(&item.source, &item.target) {
                // Cross-device: copy then remove the source.
                if e.kind() == io::ErrorKind::CrossesDevices {
                    copy_tree(&item.source, &item.target).map_err(|e| io_message(&e))?;
                    delete_permanently(std::slice::from_ref(&item.source))?;
                } else {
                    return Err(io_message(&e));
                }
            }
        }
    }
    Ok(Some(item.target.clone()))
}

/// Recursive copy that recreates symlinks rather than following them.
pub fn copy_tree(source: &Path, target: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(source)?;
    if meta.file_type().is_symlink() {
        let link = fs::read_link(source)?;
        #[cfg(unix)]
        return std::os::unix::fs::symlink(link, target);
        #[cfg(windows)]
        return if fs::metadata(source).map(|m| m.is_dir()).unwrap_or(false) {
            std::os::windows::fs::symlink_dir(link, target)
        } else {
            std::os::windows::fs::symlink_file(link, target)
        };
    }
    if meta.is_dir() {
        fs::create_dir(target)?;
        for entry in fs::read_dir(source)? {
            let entry = entry?;
            copy_tree(&entry.path(), &target.join(entry.file_name()))?;
        }
        fs::set_permissions(target, meta.permissions())?;
        Ok(())
    } else {
        fs::copy(source, target).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp() -> tempfile::TempDir {
        tempfile::tempdir().expect("tempdir")
    }

    #[test]
    fn create_reports_conflicts_with_the_full_path() {
        let d = tmp();
        let made = create_dir(d.path(), "New folder").unwrap();
        assert!(made.is_dir());
        let err = create_dir(d.path(), "New folder").unwrap_err();
        assert_eq!(err, format!("Path already exists: {}", made.display()));
        assert!(create_file(d.path(), "a/b")
            .unwrap_err()
            .starts_with("Name cannot contain path separators"));
        assert!(create_file(d.path(), "x.txt").unwrap().is_file());
    }

    #[test]
    fn rename_conflicts_and_case_only_changes() {
        let d = tmp();
        let a = create_file(d.path(), "a.txt").unwrap();
        create_file(d.path(), "b.txt").unwrap();
        assert_eq!(
            rename(&a, "b.txt").unwrap_err(),
            already_exists(&d.path().join("b.txt"))
        );
        let renamed = rename(&a, "A.txt").unwrap();
        assert_eq!(renamed.file_name().unwrap(), "A.txt");
        assert!(renamed.exists());
    }

    #[test]
    fn paste_plans_copy_names_and_conflicts() {
        let src = tmp();
        let dst = tmp();
        let f = create_file(src.path(), "f.txt").unwrap();
        let sub = create_dir(src.path(), "sub").unwrap();
        create_file(&sub, "inner").unwrap();
        create_file(dst.path(), "f.txt").unwrap();

        let same = plan_paste(std::slice::from_ref(&f), src.path(), TransferMode::Copy).unwrap();
        assert_eq!(same[0].target, src.path().join("f - Copy.txt"));
        assert!(!same[0].conflict);
        assert!(
            plan_paste(std::slice::from_ref(&f), src.path(), TransferMode::Move)
                .unwrap()
                .is_empty()
        );

        let items = plan_paste(&[f.clone(), sub.clone()], dst.path(), TransferMode::Copy).unwrap();
        assert!(items[0].conflict && !items[1].conflict);
        assert_eq!(
            execute(&items[0], TransferMode::Copy, Resolution::Skip).unwrap(),
            None
        );
        execute(&items[1], TransferMode::Copy, Resolution::Replace).unwrap();
        assert!(dst.path().join("sub/inner").is_file());

        assert!(plan_paste(
            std::slice::from_ref(&sub),
            &sub.join("deeper"),
            TransferMode::Copy
        )
        .is_err());
    }

    #[test]
    fn move_replaces_on_request_and_removes_the_source() {
        let src = tmp();
        let dst = tmp();
        let f = create_file(src.path(), "f.txt").unwrap();
        fs::write(&f, b"new").unwrap();
        fs::write(dst.path().join("f.txt"), b"old").unwrap();
        let items = plan_paste(std::slice::from_ref(&f), dst.path(), TransferMode::Move).unwrap();
        execute(&items[0], TransferMode::Move, Resolution::Replace).unwrap();
        assert!(!f.exists());
        assert_eq!(fs::read(dst.path().join("f.txt")).unwrap(), b"new");
    }

    #[test]
    fn permanent_delete_handles_files_and_trees() {
        let d = tmp();
        let sub = create_dir(d.path(), "sub").unwrap();
        create_file(&sub, "x").unwrap();
        let f = create_file(d.path(), "f").unwrap();
        delete_permanently(&[sub.clone(), f.clone()]).unwrap();
        assert!(!sub.exists() && !f.exists());
        assert!(delete_permanently(&[f]).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn copy_tree_recreates_symlinks() {
        let d = tmp();
        let target = create_file(d.path(), "t").unwrap();
        std::os::unix::fs::symlink(&target, d.path().join("link")).unwrap();
        copy_tree(&d.path().join("link"), &d.path().join("link2")).unwrap();
        assert!(fs::symlink_metadata(d.path().join("link2"))
            .unwrap()
            .file_type()
            .is_symlink());
    }
}
