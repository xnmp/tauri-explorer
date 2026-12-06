//! Create, rename and copy/move/replace behind the views. Errors carry the
//! WebView shell's user-facing strings (`src-tauri/src/error.rs`,
//! `entry_plan.rs`).
//!
//! Delete, trash, the Recycle Bin and restore are the platform's
//! (`model::trash`, #2028). What is left here still calls `std::fs`: the
//! Tauri shell's copy/move sessions and entry plans stay bound to its
//! recovery runtime (#2023), so this module keeps its own staged Replace,
//! no-replace renames and per-item revalidation
//! (`docs/lessons/2022-gpui-paste-replace-safety.md`) until they move.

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

/// Whether two paths name the same directory entry, without following a
/// final symlink. Spelling differences (case on case-insensitive volumes,
/// `.` components) compare equal.
#[cfg(unix)]
fn same_entry(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (fs::symlink_metadata(a), fs::symlink_metadata(b)) {
        (Ok(x), Ok(y)) => x.dev() == y.dev() && x.ino() == y.ino(),
        _ => false,
    }
}

/// Windows has no stable no-follow identity in std; symlinks are rare there,
/// so following them is the accepted approximation.
#[cfg(not(unix))]
fn same_entry(a: &Path, b: &Path) -> bool {
    same_file::is_same_file(a, b).unwrap_or(false)
}

/// Whether two paths resolve to the same file or folder, following symlinks.
/// On Unix this stats rather than opens, so a named pipe cannot block it.
#[cfg(unix)]
fn same_resolved(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (fs::metadata(a), fs::metadata(b)) {
        (Ok(x), Ok(y)) => x.dev() == y.dev() && x.ino() == y.ino(),
        _ => false,
    }
}

#[cfg(not(unix))]
fn same_resolved(a: &Path, b: &Path) -> bool {
    same_file::is_same_file(a, b).unwrap_or(false)
}

/// Renames `from` to `to`, failing with `AlreadyExists` instead of replacing
/// an entry at `to`. Linux makes this atomic (`renameat2`); elsewhere, and on
/// filesystems without `RENAME_NOREPLACE`, it checks first, which leaves a
/// window of a few instructions against other processes. Transfers inside
/// the app run one at a time (`ui::dialogs::run_transfer`).
fn rename_noreplace(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        let c = |p: &Path| {
            CString::new(p.as_os_str().as_bytes())
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path contains NUL"))
        };
        let (f, t) = (c(from)?, c(to)?);
        // SAFETY: both pointers are valid NUL-terminated strings for the call.
        let rc = unsafe {
            libc::renameat2(
                libc::AT_FDCWD,
                f.as_ptr(),
                libc::AT_FDCWD,
                t.as_ptr(),
                libc::RENAME_NOREPLACE,
            )
        };
        if rc == 0 {
            return Ok(());
        }
        let e = io::Error::last_os_error();
        if !matches!(e.raw_os_error(), Some(libc::EINVAL) | Some(libc::ENOSYS)) {
            return Err(e);
        }
    }
    if exists_no_follow(to) {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    fs::rename(from, to)
}

/// `path` with its parent resolved but its own final component kept, so a
/// symlink source is located where it sits rather than where it points.
fn locate(path: &Path) -> Option<PathBuf> {
    let parent = fs::canonicalize(path.parent()?).ok()?;
    Some(parent.join(path.file_name()?))
}

/// A destination must be a real folder path. Virtual locations such as the
/// Recycle Bin (`trash://`) are relative as native paths, and joining a name
/// to one would write under the process's working directory.
fn real_folder(dir: &Path) -> Result<(), String> {
    if dir.is_absolute() {
        Ok(())
    } else {
        Err(format!("Items cannot be added here: {}", dir.display()))
    }
}

pub fn create_dir(dir: &Path, name: &str) -> Result<PathBuf, String> {
    real_folder(dir)?;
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
    real_folder(dir)?;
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

/// Renames within the same directory. A case-only change is allowed on
/// case-insensitive filesystems, where the old and new names are one entry.
pub fn rename(path: &Path, new_name: &str) -> Result<PathBuf, String> {
    if let Some(msg) = check_new_name(new_name) {
        return Err(msg);
    }
    let parent = path
        .parent()
        .ok_or_else(|| "Cannot rename the root".to_string())?;
    let target = parent.join(new_name);
    // On a case-insensitive volume "a.txt" -> "A.txt" names the entry being
    // renamed. Anywhere else an existing target is another entry, even a
    // hard link to the same file.
    let case_variant = path.file_name().is_some_and(|old| {
        let old = wire::name_to_wire(old);
        old != new_name && old.to_lowercase() == new_name.to_lowercase()
    });
    if exists_no_follow(&target) && !(case_variant && same_entry(path, &target)) {
        return Err(already_exists(&target));
    }
    let renamed = if case_variant {
        fs::rename(path, &target)
    } else {
        rename_noreplace(path, &target)
    };
    renamed.map_err(|e| match e.kind() {
        io::ErrorKind::AlreadyExists => already_exists(&target),
        _ => io_message(&e),
    })?;
    Ok(target)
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

/// What the conflict prompt shows about one side of a conflict, so Replace
/// is not a blind choice (A:118, `af31067cc`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EntryFacts {
    /// Files only; a folder's size is not known without a walk.
    pub size: Option<u64>,
    /// Milliseconds since the Unix epoch.
    pub modified_ms: Option<i64>,
}

/// Facts about `path` itself (a symlink is not followed). Missing or
/// unreadable entries give empty facts; this only informs the prompt.
pub fn entry_facts(path: &Path) -> EntryFacts {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return EntryFacts::default();
    };
    EntryFacts {
        size: meta.is_file().then_some(meta.len()),
        modified_ms: meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .and_then(|d| i64::try_from(d.as_millis()).ok()),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resolution {
    Replace,
    Skip,
}

/// The dragged `sources` a drop on folder `dest` acts on
/// (`dropIntoDirectory` for folder and Miller-background drops): a folder
/// cannot go into itself or below itself, so it is left out silently and the
/// rest of the drop goes ahead. An item already in `dest` stays in:
/// `plan_paste` copies it beside itself or, for a move, does nothing.
pub fn drop_sources(sources: &[PathBuf], dest: &Path) -> Vec<PathBuf> {
    sources
        .iter()
        .filter(|source| !dest.starts_with(source))
        .cloned()
        .collect()
}

/// Plans a paste into `dest`. Copying an entry into its own directory takes
/// a " - Copy" name instead of conflicting; moving into the same directory
/// is a no-op and is dropped. A folder can never be pasted into itself, even
/// through a symlink. An item conflicts when its target exists or when an
/// earlier item in the same paste targets the same name.
pub fn plan_paste(
    sources: &[PathBuf],
    dest: &Path,
    mode: TransferMode,
) -> Result<Vec<PasteItem>, String> {
    real_folder(dest)?;
    let dest_resolved = fs::canonicalize(dest).ok();
    let mut items: Vec<PasteItem> = Vec::with_capacity(sources.len());
    for source in sources {
        let name = source
            .file_name()
            .ok_or_else(|| format!("Invalid source: {}", source.display()))?;
        let is_real_dir = fs::symlink_metadata(source).is_ok_and(|m| m.is_dir());
        let into_itself = dest.starts_with(source)
            || (is_real_dir
                && dest_resolved
                    .as_ref()
                    .zip(fs::canonicalize(source).ok())
                    .is_some_and(|(d, s)| d.starts_with(s)));
        if into_itself {
            return Err(format!(
                "Cannot paste a folder into itself: {}",
                source.display()
            ));
        }
        let same_dir = source
            .parent()
            .is_some_and(|p| p == dest || same_resolved(p, dest));
        if same_dir && mode == TransferMode::Move {
            continue;
        }
        let target = if same_dir {
            // Name arithmetic on the wire form keeps non-UTF-8 bytes intact.
            let name = wire::name_to_wire(name);
            let planned = |candidate: &Path| items.iter().any(|i| i.target == candidate);
            let copy = copy_name(&name, is_real_dir, |candidate| {
                let path = dest.join(wire::native_name(candidate));
                exists_no_follow(&path) || planned(&path)
            });
            dest.join(wire::native_name(&copy))
        } else {
            dest.join(name)
        };
        let conflict = exists_no_follow(&target) || items.iter().any(|i| i.target == target);
        items.push(PasteItem {
            source: source.clone(),
            target,
            conflict,
        });
    }
    Ok(items)
}

/// A performed item: the created path, and what could not be finished after
/// the item itself succeeded (an old copy or a moved source left behind).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Executed {
    pub target: PathBuf,
    pub warning: Option<String>,
}

/// Performs one planned item, or returns `None` when it is skipped. The plan may be stale (the dialog was open, the clipboard is old,
/// another item of the same paste ran first), so everything is checked again
/// here: a missing source, or a target that is the source or contains it,
/// is refused before anything is touched; a target that appeared since
/// planning is never overwritten without a Replace answer; and Replace stages
/// the new entry first and swaps it in, so a failure leaves the old one.
pub fn execute(
    item: &PasteItem,
    mode: TransferMode,
    resolution: Resolution,
) -> Result<Option<Executed>, String> {
    if item.conflict && resolution == Resolution::Skip {
        return Ok(None);
    }
    let (source, target) = (&item.source, &item.target);
    fs::symlink_metadata(source).map_err(|e| io_message(&e))?;
    if !exists_no_follow(target) {
        return transfer_new(source, target, mode);
    }
    if !item.conflict {
        return Err(already_exists(target));
    }
    if same_entry(source, target) || same_resolved(source, target) {
        return Err(format!(
            "Cannot replace an item with itself: {}",
            target.display()
        ));
    }
    let target_dir = fs::symlink_metadata(target).is_ok_and(|m| m.is_dir());
    if target_dir {
        if let Ok(dst) = fs::canonicalize(target) {
            // Where the source sits, and (for a symlink) what it points at:
            // replacing either container would delete what is being pasted.
            let inside = |p: Option<PathBuf>| p.is_some_and(|p| p.starts_with(&dst));
            if inside(locate(source)) || inside(fs::canonicalize(source).ok()) {
                return Err(format!(
                    "Cannot replace a folder that contains the item being pasted: {}",
                    target.display()
                ));
            }
        }
    }
    replace(source, target, mode)
}

/// Copies or moves into a target that does not exist, never replacing an
/// entry that appears there meanwhile.
fn transfer_new(
    source: &Path,
    target: &Path,
    mode: TransferMode,
) -> Result<Option<Executed>, String> {
    let fresh_copy = |source: &Path| {
        copy_tree(source, target).map_err(|e| {
            if e.kind() == io::ErrorKind::AlreadyExists {
                // Someone else's entry appeared at the target: leave it.
                already_exists(target)
            } else {
                // Remove the partial copy this call created.
                let _ = remove_any(target);
                io_message(&e)
            }
        })
    };
    let mut warning = None;
    match mode {
        TransferMode::Copy => fresh_copy(source)?,
        TransferMode::Move => match rename_noreplace(source, target) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                return Err(already_exists(target))
            }
            Err(e) if e.kind() == io::ErrorKind::CrossesDevices => {
                fresh_copy(source)?;
                warning = remove_moved_source(source, target);
            }
            Err(e) => return Err(io_message(&e)),
        },
    }
    Ok(Some(Executed {
        target: target.to_path_buf(),
        warning,
    }))
}

/// After a cross-device move has copied `source` to `target`, removes the
/// source. The move has succeeded either way; a failure is a warning.
fn remove_moved_source(source: &Path, target: &Path) -> Option<String> {
    remove_any(source).err().map(|e| {
        format!(
            "Moved to {}, but some of the original is left at {}: {}",
            target.display(),
            source.display(),
            io_message(&e)
        )
    })
}

/// Replaces an existing `target`: stage the incoming entry beside it, move
/// the old one aside, swap the staged one in, then delete the old one. Each
/// failing step undoes the ones before it, and says so if undoing fails.
fn replace(source: &Path, target: &Path, mode: TransferMode) -> Result<Option<Executed>, String> {
    let staged = temp_sibling(target, "incoming");
    let mut moved_by_rename = false;
    let copy_staged = || {
        copy_tree(source, &staged).map_err(|e| {
            let _ = remove_any(&staged);
            io_message(&e)
        })
    };
    match mode {
        TransferMode::Copy => copy_staged()?,
        TransferMode::Move => match rename_noreplace(source, &staged) {
            Ok(()) => moved_by_rename = true,
            Err(e) if e.kind() == io::ErrorKind::CrossesDevices => copy_staged()?,
            Err(e) => return Err(io_message(&e)),
        },
    }
    // Puts the source back (or drops the staged copy) after a failed swap.
    let unstage = |error: String| -> String {
        let undo = if moved_by_rename {
            fs::rename(&staged, source)
        } else {
            remove_any(&staged)
        };
        match undo {
            Ok(()) => error,
            Err(e) if moved_by_rename => format!(
                "{error}; the item being moved is at {} ({})",
                staged.display(),
                io_message(&e)
            ),
            Err(_) => error,
        }
    };
    let backup = temp_sibling(target, "replaced");
    if let Err(e) = rename_noreplace(target, &backup) {
        return Err(unstage(io_message(&e)));
    }
    if let Err(e) = rename_noreplace(&staged, target) {
        let mut error = io_message(&e);
        if let Err(e) = rename_noreplace(&backup, target) {
            error = format!(
                "{error}; the original is at {} ({})",
                backup.display(),
                io_message(&e)
            );
        }
        return Err(unstage(error));
    }
    let mut warnings = Vec::new();
    if let Err(e) = remove_any(&backup) {
        warnings.push(format!(
            "Replaced {}, but the old copy is left at {}: {}",
            target.display(),
            backup.display(),
            io_message(&e)
        ));
    }
    if mode == TransferMode::Move && !moved_by_rename {
        warnings.extend(remove_moved_source(source, target));
    }
    Ok(Some(Executed {
        target: target.to_path_buf(),
        warning: (!warnings.is_empty()).then(|| warnings.join("; ")),
    }))
}

/// A hidden, unused name beside `target` for staging a replace. It does not
/// embed the target's name, so it stays short for any name.
fn temp_sibling(target: &Path, role: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let parent = target.parent().unwrap_or(Path::new("."));
    loop {
        let candidate = parent.join(format!(
            ".explorer-{role}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        if !exists_no_follow(&candidate) {
            return candidate;
        }
    }
}

fn remove_any(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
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
        apply_mode(|| fs::set_permissions(target, meta.permissions()))
    } else if meta.is_file() {
        copy_file_new(source, target)
    } else {
        // Pipes, sockets and devices: opening one can block forever.
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            format!("Cannot copy a special file: {}", source.display()),
        ))
    }
}

/// `fs::copy` truncates an existing target; this refuses it instead.
fn copy_file_new(source: &Path, target: &Path) -> io::Result<()> {
    let mut from = fs::File::open(source)?;
    let perms = from.metadata()?.permissions();
    let mut to = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(target)?;
    io::copy(&mut from, &mut to)?;
    apply_mode(|| to.set_permissions(perms))
}

/// Applies a copied entry's mode. A filesystem without Unix modes (a GVfs
/// Google Drive mount answers chmod with `ENOTSUP`) keeps the mode it
/// synthesises, as `cp` does; any other failure fails the copy (L:1507,
/// `anchored_copy::apply_copied_mode`).
fn apply_mode(set: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
    #[cfg(test)]
    let set = || match tests::MODE_FAULT.get() {
        Some(code) => Err(io::Error::from_raw_os_error(code)),
        None => set(),
    };
    match set() {
        Err(e) if mode_unsupported(&e) => Ok(()),
        other => other,
    }
}

#[cfg(unix)]
fn mode_unsupported(error: &io::Error) -> bool {
    // Linux defines ENOTSUP as EOPNOTSUPP; other Unix targets keep two values.
    matches!(error.raw_os_error(), Some(code) if code == libc::ENOTSUP || code == libc::EOPNOTSUPP)
}

#[cfg(not(unix))]
fn mode_unsupported(_: &io::Error) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drops_skip_only_folders_dropped_into_themselves_or_below() {
        let p = |s: &str| PathBuf::from(s);
        let sources = [p("/w/a"), p("/w/a/b/f.txt"), p("/w/notes.txt"), p("/w/ab")];
        // Onto /w/a/b: /w/a would go below itself; /w/a/b/f.txt is already
        // there (kept: copies duplicate it); /w/ab only shares a prefix.
        assert_eq!(
            drop_sources(&sources, Path::new("/w/a/b")),
            [p("/w/a/b/f.txt"), p("/w/notes.txt"), p("/w/ab")]
        );
        assert_eq!(
            drop_sources(&sources[..1], Path::new("/w/a")),
            Vec::<PathBuf>::new()
        );
        assert_eq!(drop_sources(&[], Path::new("/w")), Vec::<PathBuf>::new());
        assert_eq!(
            drop_sources(&sources[2..3], Path::new("/w")),
            [p("/w/notes.txt")]
        );
    }

    thread_local! {
        /// Makes every mode change on this thread fail with this errno.
        pub(super) static MODE_FAULT: std::cell::Cell<Option<i32>> =
            const { std::cell::Cell::new(None) };
    }

    #[cfg(unix)]
    #[test]
    fn copying_onto_a_filesystem_without_modes_still_succeeds() {
        let src = tmp();
        let dst = tmp();
        let sub = create_dir(src.path(), "sub").unwrap();
        fs::write(sub.join("f.txt"), b"data").unwrap();
        let items = plan_paste(std::slice::from_ref(&sub), dst.path(), TransferMode::Copy).unwrap();

        MODE_FAULT.set(Some(libc::EOPNOTSUPP));
        let copied = execute(&items[0], TransferMode::Copy, Resolution::Skip);
        MODE_FAULT.set(None);

        copied.unwrap();
        assert_eq!(fs::read(dst.path().join("sub/f.txt")).unwrap(), b"data");
    }

    #[cfg(unix)]
    #[test]
    fn other_mode_failures_still_fail_the_copy_and_leave_nothing() {
        for code in [libc::EPERM, libc::ENOSYS, libc::EROFS] {
            let src = tmp();
            let dst = tmp();
            let f = create_file(src.path(), "f.txt").unwrap();
            let items =
                plan_paste(std::slice::from_ref(&f), dst.path(), TransferMode::Copy).unwrap();
            MODE_FAULT.set(Some(code));
            let copied = execute(&items[0], TransferMode::Copy, Resolution::Skip);
            MODE_FAULT.set(None);
            assert!(copied.is_err(), "errno {code} fails the copy");
            assert!(
                !dst.path().join("f.txt").exists(),
                "errno {code} leaves no partial copy"
            );
        }
    }

    #[test]
    fn nothing_is_created_or_pasted_into_a_virtual_location() {
        let src = tmp();
        let f = create_file(src.path(), "f.txt").unwrap();
        let bin = Path::new("trash://");
        assert!(create_dir(bin, "x").is_err());
        assert!(create_file(bin, "x").is_err());
        assert!(plan_paste(&[f], bin, TransferMode::Copy).is_err());
        assert!(!Path::new("trash:").exists());
    }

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

    fn names(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| wire::name_to_wire(&e.unwrap().file_name()))
            .collect();
        v.sort();
        v
    }

    // ── Review findings (adversarial review, #2022) ─────────────────────

    #[test]
    fn replace_refuses_a_target_that_contains_the_source() {
        // Moving x/project/project up into x and choosing Replace must not
        // delete x/project, the folder the source lives in.
        let x = tmp();
        let outer = create_dir(x.path(), "project").unwrap();
        let inner = create_dir(&outer, "project").unwrap();
        fs::write(inner.join("keep.txt"), b"data").unwrap();
        let items = plan_paste(std::slice::from_ref(&inner), x.path(), TransferMode::Move).unwrap();
        assert!(items[0].conflict);
        assert!(execute(&items[0], TransferMode::Move, Resolution::Replace).is_err());
        assert_eq!(fs::read(inner.join("keep.txt")).unwrap(), b"data");
    }

    #[test]
    fn replace_refuses_when_the_source_is_gone() {
        // A stale Copy clipboard: the first paste made dst/f.txt, then the
        // original was deleted. Replacing must keep the copy that exists.
        let src = tmp();
        let dst = tmp();
        let f = src.path().join("f.txt");
        fs::write(&f, b"v1").unwrap();
        let first = plan_paste(std::slice::from_ref(&f), dst.path(), TransferMode::Copy).unwrap();
        execute(&first[0], TransferMode::Copy, Resolution::Replace).unwrap();
        fs::remove_file(&f).unwrap();
        let stale = plan_paste(std::slice::from_ref(&f), dst.path(), TransferMode::Copy).unwrap();
        assert!(stale[0].conflict);
        assert!(execute(&stale[0], TransferMode::Copy, Resolution::Replace).is_err());
        assert_eq!(fs::read(dst.path().join("f.txt")).unwrap(), b"v1");
    }

    #[test]
    fn replace_refuses_an_item_whose_target_is_its_source() {
        let d = tmp();
        let f = d.path().join("f.txt");
        fs::write(&f, b"only copy").unwrap();
        let item = PasteItem {
            source: f.clone(),
            target: d.path().join(".").join("f.txt"),
            conflict: true,
        };
        for mode in [TransferMode::Copy, TransferMode::Move] {
            assert!(execute(&item, mode, Resolution::Replace).is_err());
            assert_eq!(fs::read(&f).unwrap(), b"only copy");
        }
    }

    #[cfg(unix)]
    #[test]
    fn pasting_through_a_symlinked_folder_is_recognised_as_the_same_folder() {
        let d = tmp();
        let real = create_dir(d.path(), "real").unwrap();
        std::os::unix::fs::symlink(&real, d.path().join("link")).unwrap();
        let f = real.join("f.txt");
        fs::write(&f, b"keep").unwrap();
        let link = d.path().join("link");
        let copy = plan_paste(std::slice::from_ref(&f), &link, TransferMode::Copy).unwrap();
        assert_eq!(copy[0].target, link.join("f - Copy.txt"));
        assert!(!copy[0].conflict);
        assert!(
            plan_paste(std::slice::from_ref(&f), &link, TransferMode::Move)
                .unwrap()
                .is_empty()
        );
        assert_eq!(fs::read(&f).unwrap(), b"keep");
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_cannot_be_copied_into_its_own_descendant_through_a_symlink() {
        let d = tmp();
        let src = create_dir(d.path(), "src").unwrap();
        let sub = create_dir(&src, "sub").unwrap();
        std::os::unix::fs::symlink(&sub, d.path().join("alias")).unwrap();
        assert!(plan_paste(
            std::slice::from_ref(&src),
            &d.path().join("alias"),
            TransferMode::Copy
        )
        .is_err());
        assert!(names(&sub).is_empty());
    }

    #[test]
    fn case_only_rename_never_overwrites_a_distinct_sibling() {
        let d = tmp();
        fs::write(d.path().join("a.txt"), b"lower").unwrap();
        let case_insensitive = d.path().join("A.txt").exists();
        if case_insensitive {
            // One entry with two spellings: the case change must succeed.
            let renamed = rename(&d.path().join("a.txt"), "A.txt").unwrap();
            assert_eq!(names(d.path()), ["A.txt"]);
            assert_eq!(fs::read(renamed).unwrap(), b"lower");
        } else {
            fs::write(d.path().join("A.txt"), b"upper").unwrap();
            assert_eq!(
                rename(&d.path().join("a.txt"), "A.txt").unwrap_err(),
                already_exists(&d.path().join("A.txt"))
            );
            assert_eq!(fs::read(d.path().join("A.txt")).unwrap(), b"upper");
            assert_eq!(fs::read(d.path().join("a.txt")).unwrap(), b"lower");
        }
    }

    #[test]
    fn two_sources_with_one_name_never_silently_overwrite_each_other() {
        let x = tmp();
        let y = tmp();
        let dst = tmp();
        fs::write(x.path().join("r.txt"), b"from x").unwrap();
        fs::write(y.path().join("r.txt"), b"from y").unwrap();
        let sources = [x.path().join("r.txt"), y.path().join("r.txt")];
        let items = plan_paste(&sources, dst.path(), TransferMode::Move).unwrap();
        assert!(!items[0].conflict);
        assert!(
            items[1].conflict,
            "the second one targets what the first creates"
        );
        execute(&items[0], TransferMode::Move, Resolution::Replace).unwrap();
        assert_eq!(
            execute(&items[1], TransferMode::Move, Resolution::Skip).unwrap(),
            None
        );
        assert_eq!(fs::read(dst.path().join("r.txt")).unwrap(), b"from x");
        assert_eq!(fs::read(y.path().join("r.txt")).unwrap(), b"from y");
    }

    #[test]
    fn a_target_that_appears_after_planning_is_not_overwritten() {
        let src = tmp();
        let dst = tmp();
        fs::write(src.path().join("f.txt"), b"incoming").unwrap();
        let sources = [src.path().join("f.txt")];
        for mode in [TransferMode::Copy, TransferMode::Move] {
            let items = plan_paste(&sources, dst.path(), mode).unwrap();
            assert!(!items[0].conflict);
            fs::write(dst.path().join("f.txt"), b"made meanwhile").unwrap();
            assert_eq!(
                execute(&items[0], mode, Resolution::Replace).unwrap_err(),
                already_exists(&dst.path().join("f.txt"))
            );
            assert_eq!(
                fs::read(dst.path().join("f.txt")).unwrap(),
                b"made meanwhile"
            );
            assert_eq!(fs::read(src.path().join("f.txt")).unwrap(), b"incoming");
            fs::remove_file(dst.path().join("f.txt")).unwrap();
        }
    }

    #[test]
    fn replacing_a_folder_swaps_in_the_new_contents_and_leaves_no_temporaries() {
        let src = tmp();
        let dst = tmp();
        let new = create_dir(src.path(), "sub").unwrap();
        fs::write(new.join("new.txt"), b"n").unwrap();
        let old = create_dir(dst.path(), "sub").unwrap();
        fs::write(old.join("old.txt"), b"o").unwrap();
        for mode in [TransferMode::Copy, TransferMode::Move] {
            let items = plan_paste(std::slice::from_ref(&new), dst.path(), mode).unwrap();
            assert!(items[0].conflict);
            execute(&items[0], mode, Resolution::Replace).unwrap();
            assert_eq!(names(&dst.path().join("sub")), ["new.txt"]);
            assert_eq!(names(dst.path()), ["sub"]);
        }
        assert!(!new.exists(), "the move removed the source");
    }

    // ── Second review (verifier) findings ───────────────────────────────

    /// Runs `f` on a thread and fails the test if it does not finish in 3 s.
    fn within_3s<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(f());
        });
        rx.recv_timeout(std::time::Duration::from_secs(3))
            .expect("operation hung")
    }

    #[cfg(unix)]
    #[test]
    fn replace_refuses_a_symlink_source_that_points_inside_the_target() {
        let d = tmp();
        let y = tmp();
        let proj = create_dir(d.path(), "proj").unwrap();
        let inner = create_dir(&proj, "inner").unwrap();
        fs::write(inner.join("precious"), b"p").unwrap();
        std::os::unix::fs::symlink(&inner, y.path().join("proj")).unwrap();
        let source = y.path().join("proj");
        for mode in [TransferMode::Copy, TransferMode::Move] {
            let items = plan_paste(std::slice::from_ref(&source), d.path(), mode).unwrap();
            assert!(items[0].conflict);
            assert!(execute(&items[0], mode, Resolution::Replace).is_err());
            assert_eq!(fs::read(inner.join("precious")).unwrap(), b"p");
        }
    }

    #[cfg(unix)]
    #[test]
    fn named_pipes_are_refused_instead_of_hanging() {
        let d = tmp();
        let dst = tmp();
        let fifo = d.path().join("pipe");
        let made = std::process::Command::new("mkfifo").arg(&fifo).status();
        if !made.is_ok_and(|s| s.success()) {
            return; // no mkfifo on this host
        }
        // A pipe as the source.
        let items =
            plan_paste(std::slice::from_ref(&fifo), dst.path(), TransferMode::Copy).unwrap();
        let item = items[0].clone();
        assert!(
            within_3s(move || execute(&item, TransferMode::Copy, Resolution::Replace)).is_err()
        );
        assert!(!dst.path().join("pipe").exists());
        // A pipe as the target being replaced.
        fs::write(d.path().join("f"), b"x").unwrap();
        let target_pipe = dst.path().join("f");
        std::process::Command::new("mkfifo")
            .arg(&target_pipe)
            .status()
            .unwrap();
        let items = plan_paste(&[d.path().join("f")], dst.path(), TransferMode::Copy).unwrap();
        let item = items[0].clone();
        within_3s(move || execute(&item, TransferMode::Copy, Resolution::Replace)).unwrap();
        assert_eq!(fs::read(dst.path().join("f")).unwrap(), b"x");
    }

    #[test]
    fn replace_works_for_names_near_the_length_limit() {
        let src = tmp();
        let dst = tmp();
        let name = format!("{}.txt", "n".repeat(240));
        fs::write(src.path().join(&name), b"new").unwrap();
        fs::write(dst.path().join(&name), b"old").unwrap();
        let items = plan_paste(&[src.path().join(&name)], dst.path(), TransferMode::Copy).unwrap();
        execute(&items[0], TransferMode::Copy, Resolution::Replace).unwrap();
        assert_eq!(fs::read(dst.path().join(&name)).unwrap(), b"new");
    }

    #[cfg(unix)]
    #[test]
    fn rename_onto_a_hard_link_of_the_same_file_is_refused() {
        let d = tmp();
        fs::write(d.path().join("a.txt"), b"x").unwrap();
        fs::hard_link(d.path().join("a.txt"), d.path().join("b.txt")).unwrap();
        assert_eq!(
            rename(&d.path().join("a.txt"), "b.txt").unwrap_err(),
            already_exists(&d.path().join("b.txt"))
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_cross_device_move_that_cannot_remove_its_source_still_completes_and_says_so() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let dst = tmp();
        let Ok(other) = tempfile::tempdir_in("/dev/shm") else {
            return;
        };
        let dev = |p: &Path| fs::metadata(p).unwrap().dev();
        if dev(other.path()) == dev(dst.path()) {
            return; // needs two filesystems
        }
        let pkg = create_dir(other.path(), "pkg").unwrap();
        fs::write(pkg.join("a"), b"a").unwrap();
        let ro = create_dir(&pkg, "ro").unwrap();
        fs::write(ro.join("b"), b"b").unwrap();
        fs::set_permissions(&ro, fs::Permissions::from_mode(0o555)).unwrap();
        if fs::remove_file(ro.join("b")).is_ok() {
            return; // running as root: permissions do not bite
        }
        let old = create_dir(dst.path(), "pkg").unwrap();
        fs::write(old.join("old"), vec![0u8; 1024]).unwrap();
        let items = plan_paste(std::slice::from_ref(&pkg), dst.path(), TransferMode::Move).unwrap();
        let done = execute(&items[0], TransferMode::Move, Resolution::Replace)
            .expect("the replace itself succeeded")
            .expect("not skipped");
        assert!(done.warning.is_some(), "the leftover source is reported");
        assert_eq!(names(&dst.path().join("pkg")), ["a", "ro"]);
        assert_eq!(names(dst.path()), ["pkg"], "no hidden leftovers");
        fs::set_permissions(&ro, fs::Permissions::from_mode(0o755)).unwrap();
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
