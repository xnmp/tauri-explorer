//! File CRUD operations: create, rename, copy, move, delete, symlink, estimate, read/write text.

use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use super::copy_state::CopyState;
#[cfg(test)]
use super::entry_plan::validate_entry_name;
use super::entry_plan::EntryPlan;
use super::parallel_io::{self, FanOut};
use super::publication::{rename_noreplace, StagedEntry};
use super::replacement::{self, Displace};
use super::{
    mutation::{FileMutationReceipt, FileMutationRecovery},
    run_blocking,
};
use crate::error::AppError;
use crate::progress::ProgressTracker;
use log;
use rayon::iter::{IntoParallelIterator, ParallelIterator};

/// Entries of one folder handed to several threads at a time, so that a huge
/// folder's listing is never held whole.
const BATCH: usize = 4096;

/// Check whether a path exists without following symlinks, so broken
/// symlinks are still treated as existing entries.
pub fn entry_exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

/// True when two paths name the same directory entry. Parents are resolved,
/// but the final component is never followed. Differing spellings name one
/// entry only when the parent lists exactly one of them (case-insensitive
/// aliasing); when both names are listed they are distinct entries even if
/// they are symlinks to one target or hardlinks to one inode, and treating
/// them as one would let a case-only rename overwrite (or no-op onto) the other.
fn is_same_entry(a: &Path, b: &Path) -> bool {
    let (Some(pa), Some(pb), Some(na), Some(nb)) =
        (a.parent(), b.parent(), a.file_name(), b.file_name())
    else {
        return false;
    };
    match (fs::canonicalize(pa), fs::canonicalize(pb)) {
        (Ok(ca), Ok(cb)) if ca == cb => {}
        _ => return false,
    }
    if na == nb {
        return true;
    }
    if fs::symlink_metadata(a).is_err() || fs::symlink_metadata(b).is_err() {
        return false;
    }
    let Ok(entries) = fs::read_dir(pa) else {
        return false;
    };
    let (mut listed_a, mut listed_b) = (false, false);
    for entry in entries {
        let Ok(entry) = entry else {
            return false;
        };
        let name = entry.file_name();
        listed_a |= name == na;
        listed_b |= name == nb;
        if listed_a && listed_b {
            return false;
        }
    }
    listed_a != listed_b
}

/// Reject copying/moving a directory into itself or one of its descendants.
///
/// A symlink source is judged as the link, never its target: copy recreates
/// links (see [`copy_recursively`]) and move renames them, so neither ever
/// recurses into the target directory (#1594).
pub fn reject_dir_into_itself(source: &Path, dest_dir: &Path) -> Result<(), AppError> {
    if !fs::symlink_metadata(source).is_ok_and(|meta| meta.is_dir()) {
        return Ok(());
    }
    let dest_inside_source = match (fs::canonicalize(source), fs::canonicalize(dest_dir)) {
        (Ok(canon_src), Ok(canon_dest)) => canon_dest.starts_with(&canon_src),
        // Canonicalization can fail on exotic/virtual filesystems. Fall back
        // to the lexical relationship rather than skipping the guard — the
        // check matters most exactly when the paths are misbehaving.
        _ => dest_dir.starts_with(source),
    };
    if dest_inside_source {
        return Err(AppError::InvalidPath(format!(
            "Cannot copy or move a directory into itself: {}",
            source.display()
        )));
    }
    Ok(())
}

pub use crate::files::permanent_delete::remove_entry_at;

/// Copy a file or a directory tree from `source` to `target`, streaming file
/// contents in chunks so a large copy reports byte progress and can be
/// cancelled mid-file via `tracker`. `target` must not exist yet.
///
/// Symlinks are recreated (not followed), matching [`estimate_path_size`]: this
/// keeps progress totals consistent and — crucially — prevents a symlink cycle
/// inside the tree from causing unbounded recursion.
fn copy_recursively(
    source: &Path,
    target: &Path,
    tracker: &mut ProgressTracker,
) -> Result<(), AppError> {
    let meta = fs::symlink_metadata(source)?;
    // The physical path of the entry itself, a link included: `windows_copy`
    // needs one. Staging already made the target's.
    #[cfg(windows)]
    let physical = source
        .parent()
        .zip(source.file_name())
        .and_then(|(parent, name)| Some(fs::canonicalize(parent).ok()?.join(name)));
    #[cfg(windows)]
    let source = physical.as_deref().unwrap_or(source);
    let fan_out = target
        .parent()
        .filter(|_| meta.is_dir())
        .and_then(|folder| parallel_io::for_folders(&[source, folder]));
    copy_with(source, target, &meta, tracker, fan_out.as_ref())
}

fn copy_with(
    source: &Path,
    target: &Path,
    meta: &fs::Metadata,
    tracker: &mut ProgressTracker,
    fan_out: Option<&FanOut>,
) -> Result<(), AppError> {
    let copier = TreeCopier {
        state: CopyState::new(tracker),
        fan_out,
        // WSL makes a file of each alternate stream.
        #[cfg(windows)]
        by_windows: crate::wsl::parse_wsl_unc(&crate::wire_path::encode_path(target)).is_none(),
    };
    let copy = || copier.copy(source, target, meta);
    let copied = match fan_out {
        Some(fan_out) => fan_out.run(copy),
        None => copy(),
    };
    copier.state.outcome(copied)
}

struct TreeCopier<'a, 'b> {
    state: CopyState<'a, ProgressTracker<'b>>,
    fan_out: Option<&'a FanOut>,
    #[cfg(windows)]
    by_windows: bool,
}

impl TreeCopier<'_, '_> {
    /// `meta` is for the kind and, of a link, the size: a listing's may be
    /// older than the file in anything else.
    fn copy(&self, source: &Path, target: &Path, meta: &fs::Metadata) -> Result<(), AppError> {
        self.state.check_cancelled()?;
        if meta.is_symlink() {
            let link_target = fs::read_link(source)?;
            recreate_symlink(&link_target, target, source)?;
            // Count the link itself, exactly as estimate_path_size does.
            self.state.advance(meta.len(), source)
        } else if meta.is_dir() {
            self.copy_directory(source, target)
        } else {
            self.copy_file(source, target)
        }
    }

    fn copy_directory(&self, source: &Path, target: &Path) -> Result<(), AppError> {
        fs::create_dir(target)?;
        let copy_child = |entry: io::Result<fs::DirEntry>| {
            let entry = entry?;
            // Windows lists a folder with its entries' metadata.
            self.copy(
                &entry.path(),
                &target.join(entry.file_name()),
                &entry.metadata()?,
            )
        };
        let mut entries = fs::read_dir(source)?;
        match self.fan_out.and_then(FanOut::open) {
            Some(_open) => loop {
                let batch: Vec<_> = entries.by_ref().take(BATCH).collect();
                if batch.is_empty() {
                    break;
                }
                batch
                    .into_par_iter()
                    .try_for_each(|entry| self.state.or_stop(copy_child(entry)))?;
            },
            None => entries.try_for_each(copy_child)?,
        }
        // Mirror the source directory's permissions onto the copy.
        if let Ok(perms) = fs::metadata(source).map(|m| m.permissions()) {
            let _ = fs::set_permissions(target, perms);
        }
        Ok(())
    }

    /// Copy a single regular file in chunks, advancing the tracker (progress
    /// emit + cancel check) after each chunk. Preserves permissions.
    fn copy_file(&self, source: &Path, target: &Path) -> Result<(), AppError> {
        #[cfg(windows)]
        if self.by_windows {
            return super::windows_copy::copy_file(source, target, &mut |bytes| match bytes {
                // An advance of nothing would use up the report that a
                // quick copy shows its first bytes with.
                0 => self.state.check_cancelled(),
                _ => self.state.advance(bytes, source),
            });
        }
        let mut reader = fs::File::open(source)?;
        let mut writer = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(target)?;
        self.state.with_buffer(|buffer| loop {
            self.state.check_cancelled()?;
            let n = reader.read(buffer)?;
            if n == 0 {
                break Ok::<_, AppError>(());
            }
            writer.write_all(&buffer[..n])?;
            self.state.advance(n as u64, source)?;
        })?;
        writer.flush()?;
        // Preserve permission bits (e.g. +x), matching fs::copy semantics.
        let _ = fs::set_permissions(target, reader.metadata()?.permissions());
        Ok(())
    }
}

/// Recreate a symlink at `link_path` pointing at `link_target`. `original` is
/// the source link, consulted on Windows to choose the dir/file variant.
fn recreate_symlink(link_target: &Path, link_path: &Path, original: &Path) -> Result<(), AppError> {
    #[cfg(unix)]
    {
        let _ = original;
        std::os::unix::fs::symlink(link_target, link_path)?;
    }
    #[cfg(windows)]
    {
        // Choose the symlink kind from what the original resolves to; broken
        // links (metadata fails) fall back to a file symlink.
        let is_dir = fs::metadata(original).map(|m| m.is_dir()).unwrap_or(false);
        if is_dir {
            std::os::windows::fs::symlink_dir(link_target, link_path)?;
        } else {
            std::os::windows::fs::symlink_file(link_target, link_path)?;
        }
    }
    Ok(())
}

/// A tracker that emits nothing and can't be cancelled — for internal copies
/// (cross-device move, overwrite staging) that have no UI job attached.
fn detached_tracker<'a>() -> ProgressTracker<'a> {
    ProgressTracker::new(None, "copy-progress", "Copy cancelled", 0, 0, None)
}

/// Create a new directory.
pub async fn create_directory(
    parent_path: String,
    name: String,
) -> Result<FileMutationReceipt, AppError> {
    execute_entry(EntryPlan::create_directory(parent_path, name)?).await
}

/// Create a new empty file. Fails if any entry already occupies the name.
pub async fn create_empty_file(
    parent_path: String,
    name: String,
) -> Result<FileMutationReceipt, AppError> {
    execute_entry(EntryPlan::create_empty_file(parent_path, name)?).await
}

/// True when renaming changes only case and both names refer to the same entry.
/// `new_name` is a wire name; escapes have no case, so comparing lowercased
/// wire spellings compares the valid text case-insensitively and the
/// undecodable bytes exactly.
fn is_case_only_rename(source: &Path, target: &Path, new_name: &str) -> bool {
    let same_name_ci = source
        .file_name()
        .map(|name| crate::wire_path::encode(name).to_lowercase() == new_name.to_lowercase())
        .unwrap_or(false);
    same_name_ci && is_same_entry(source, target)
}

pub async fn rename_entry(path: String, new_name: String) -> Result<FileMutationReceipt, AppError> {
    execute_entry(EntryPlan::rename(path, new_name)?).await
}

/// One worker dispatch for the exact request inspected by the history layer.
pub async fn execute_entry(plan: EntryPlan) -> Result<FileMutationReceipt, AppError> {
    execute_entry_owned((), plan).await
}

pub async fn execute_entry_owned<O: Send + 'static>(
    owner: O,
    plan: EntryPlan,
) -> Result<FileMutationReceipt, AppError> {
    super::worker::run_blocking_owned(owner, move || execute_entry_impl(plan)).await
}

pub fn execute_entry_impl(plan: EntryPlan) -> Result<FileMutationReceipt, AppError> {
    use super::entry_plan::Request;
    let (target, request, presentation) = plan.into_parts();
    let absent = || {
        if entry_exists(&target) {
            Err(AppError::AlreadyExists(target.display().to_string()))
        } else {
            Ok(())
        }
    };
    match request {
        Request::CreateDirectory | Request::CreateEmptyFile => {
            let parent = target
                .parent()
                .ok_or_else(|| AppError::InvalidPath(target.display().to_string()))?;
            if !parent.exists() {
                return Err(AppError::NotFound(format!(
                    "Parent directory does not exist: {}",
                    parent.display()
                )));
            }
            absent()?;
            if matches!(request, Request::CreateDirectory) {
                fs::create_dir(&target)?;
            } else {
                fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&target)?;
            }
            log::info!("Created entry: {:?}", target.file_name());
        }
        Request::Rename {
            source, new_name, ..
        } => {
            if !entry_exists(&source) {
                return Err(AppError::NotFound(source.display().to_string()));
            }
            let target_exists = entry_exists(&target);
            let case_only = target_exists && is_case_only_rename(&source, &target, &new_name);
            if target_exists && !case_only {
                return Err(AppError::AlreadyExists(target.display().to_string()));
            }
            if case_only {
                fs::rename(&source, &target)?;
            } else {
                rename_noreplace(&source, &target)?;
            }
        }
        Request::WriteText { content } => {
            absent()?;
            let parent = target
                .parent()
                .ok_or_else(|| AppError::InvalidPath(target.display().to_string()))?;
            StagedEntry::prepare_file(parent, |payload| {
                let mut writer = fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(payload)?;
                writer.write_all(content.as_bytes())?;
                writer.flush()?;
                Ok(())
            })?
            .publish(&target)?;
        }
        Request::Symlink {
            target: link_target,
            probe_target,
        } => {
            if !entry_exists(probe_target.as_deref().unwrap_or(&link_target)) {
                return Err(AppError::NotFound(link_target.display().to_string()));
            }
            absent()?;
            #[cfg(unix)]
            std::os::unix::fs::symlink(&link_target, &target)?;
            #[cfg(windows)]
            if link_target.is_dir() {
                std::os::windows::fs::symlink_dir(&link_target, &target)?;
            } else {
                std::os::windows::fs::symlink_file(&link_target, &target)?;
            }
        }
    }
    let mut receipt = FileMutationReceipt::committed(&target);
    if let Some(presentation) = presentation {
        // Preserve the pane's alias spelling only while it still denotes the
        // committed parent. History uses the bound plan's target independently.
        let same_parent =
            presentation
                .parent()
                .zip(target.parent())
                .is_some_and(|(requested, actual)| {
                    fs::canonicalize(requested)
                        .ok()
                        .zip(fs::canonicalize(actual).ok())
                        .is_some_and(|(requested, actual)| requested == actual)
                });
        if same_parent {
            receipt.path = crate::wire_path::encode_path(&presentation).into_owned();
            if let Some(entry) = &mut receipt.entry {
                entry.path = receipt.path.clone();
            }
        }
    }
    Ok(receipt)
}

/// Generate a unique copy name like "name - Copy.ext" or "name - Copy (2).ext".
/// The name is composed on its wire spelling (whose `.` positions are the
/// native ones) and decoded back, so undecodable bytes are kept exactly.
pub fn generate_copy_name(
    dest_dir: &Path,
    source_name: &std::ffi::OsStr,
    is_directory: bool,
) -> PathBuf {
    let source_name = crate::wire_path::encode(source_name);
    let source_name = source_name.as_ref();
    let join = |name: &str| {
        dest_dir.join(
            crate::wire_path::decode_name(name).expect("a composed wire name stays canonical"),
        )
    };
    // Only split off an extension when the dot isn't the leading character,
    // so dotfiles like ".bashrc" keep their full name as the base.
    let (base_name, extension) = if is_directory {
        (source_name.to_string(), String::new())
    } else if let Some(dot_pos) = source_name.rfind('.').filter(|&p| p > 0) {
        (
            source_name[..dot_pos].to_string(),
            source_name[dot_pos..].to_string(),
        )
    } else {
        (source_name.to_string(), String::new())
    };

    let copy_name = format!("{} - Copy{}", base_name, extension);
    let target = join(&copy_name);
    if !entry_exists(&target) {
        return target;
    }

    for counter in 2..=1000 {
        let copy_name = format!("{} - Copy ({}){}", base_name, counter, extension);
        let target = join(&copy_name);
        if !entry_exists(&target) {
            return target;
        }
    }

    // Last resort: pid-tagged names, re-checked for existence so we never
    // silently pick a name that's already taken.
    let pid = std::process::id();
    for counter in 0u64.. {
        let copy_name = format!("{} - Copy ({}-{}){}", base_name, pid, counter, extension);
        let target = join(&copy_name);
        if !entry_exists(&target) {
            return target;
        }
    }
    unreachable!("exhausted copy name candidates")
}

/// Test fixture for copy primitives. Production supplies the ordered session's
/// tracker and cancellation scope directly to `copy_entry_tracked`.
#[cfg(any(test, feature = "test-support"))]
pub fn copy_entry_for_test(
    source: String,
    dest_dir: String,
    overwrite: Option<bool>,
    replace: impl FnOnce(
        &Path,
        &Path,
        &Path,
        &mut ProgressTracker,
    ) -> Result<FileMutationReceipt, AppError>,
) -> Result<FileMutationReceipt, AppError> {
    let total_bytes = fs::symlink_metadata(&source)
        .ok()
        .filter(|meta| !meta.is_dir())
        .map_or(0, |meta| meta.len());
    let mut tracker = ProgressTracker::new(
        None,
        "copy-progress",
        "Copy cancelled",
        0,
        total_bytes,
        None,
    );
    copy_entry_tracked(
        Path::new(&source),
        Path::new(&dest_dir),
        overwrite,
        &mut tracker,
        None,
        replace,
    )
}

#[cfg(any(test, feature = "test-support"))]
pub fn ordinary_copy_for_test(
    source: String,
    dest_dir: String,
    overwrite: Option<bool>,
) -> Result<FileMutationReceipt, AppError> {
    copy_entry_for_test(source, dest_dir, overwrite, copy_entry_overwriting)
}

/// Execute one child using its session's cancellation/progress identity.
/// Naming is resolved here against effects of previously completed children.
pub fn copy_entry_tracked(
    source_path: &Path,
    dest_dir_path: &Path,
    overwrite: Option<bool>,
    tracker: &mut ProgressTracker,
    observation: Option<&super::mutation::CopyObservation>,
    replace: impl FnOnce(
        &Path,
        &Path,
        &Path,
        &mut ProgressTracker,
    ) -> Result<FileMutationReceipt, AppError>,
) -> Result<FileMutationReceipt, AppError> {
    tracker.check_cancelled()?;
    if !entry_exists(source_path) {
        return Err(AppError::NotFound(source_path.display().to_string()));
    }
    if !dest_dir_path.is_dir() {
        return Err(AppError::NotFound(format!(
            "Destination directory does not exist: {}",
            dest_dir_path.display()
        )));
    }
    let source_name = source_path
        .file_name()
        .ok_or_else(|| AppError::InvalidPath("Invalid source path".into()))?;
    reject_dir_into_itself(source_path, dest_dir_path)?;
    #[cfg(target_os = "linux")]
    validate_copy_observation(source_path, dest_dir_path, overwrite, observation)?;
    copy_entry_inner_with(
        source_path,
        dest_dir_path,
        source_name,
        overwrite,
        observation,
        tracker,
        replace,
    )
}

#[cfg(target_os = "linux")]
fn validate_copy_observation(
    source_path: &Path,
    dest_dir_path: &Path,
    overwrite: Option<bool>,
    observation: Option<&super::mutation::CopyObservation>,
) -> Result<(), AppError> {
    if let Some(observation) = observation {
        use super::{
            file_identity::{of_file, version_from_metadata},
            native_directory::Directory,
        };
        if version_from_metadata(&fs::symlink_metadata(source_path)?)? != observation.source
            || of_file(&Directory::open(dest_dir_path)?.file)? != observation.parent
        {
            return Err(AppError::Other("Copy source or destination directory changed while awaiting a decision; retry the copy".into()));
        }
        if overwrite == Some(true) {
            let target =
                dest_dir_path.join(source_path.file_name().expect("validated source name"));
            let current = match fs::symlink_metadata(target) {
                Ok(meta) => Some(version_from_metadata(&meta)?),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                Err(error) => return Err(error.into()),
            };
            if current != observation.target {
                return Err(AppError::Other("Copy destination changed while awaiting a decision; retry to review the new conflict".into()));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
fn copy_entry_inner(
    source_path: &Path,
    dest_dir_path: &Path,
    source_name: &std::ffi::OsStr,
    overwrite: Option<bool>,
    tracker: &mut ProgressTracker,
) -> Result<FileMutationReceipt, AppError> {
    copy_entry_inner_with(
        source_path,
        dest_dir_path,
        source_name,
        overwrite,
        None,
        tracker,
        copy_entry_overwriting,
    )
}

fn copy_entry_inner_with(
    source_path: &Path,
    dest_dir_path: &Path,
    source_name: &std::ffi::OsStr,
    overwrite: Option<bool>,
    observation: Option<&super::mutation::CopyObservation>,
    tracker: &mut ProgressTracker,
    replace: impl FnOnce(
        &Path,
        &Path,
        &Path,
        &mut ProgressTracker,
    ) -> Result<FileMutationReceipt, AppError>,
) -> Result<FileMutationReceipt, AppError> {
    let mut target = dest_dir_path.join(source_name);

    if entry_exists(&target) {
        if overwrite.unwrap_or(false) {
            if is_same_entry(source_path, &target) {
                return Err(AppError::InvalidPath(format!(
                    "Source and destination are the same: {}",
                    source_path.display()
                )));
            }
            return replace(source_path, dest_dir_path, &target, tracker);
        } else {
            let folder = fs::symlink_metadata(source_path)?.is_dir();
            target = generate_copy_name(dest_dir_path, source_name, folder);
        }
    }

    let staged = stage_copy(source_path, dest_dir_path, tracker, observation)?;
    #[cfg(target_os = "linux")]
    let publication = Some(std::sync::Arc::new(match observation {
        Some(observation) => staged.publish_observed_in(&target, Some(&observation.parent))?,
        None => staged.publish_observed(&target)?,
    }));
    #[cfg(not(target_os = "linux"))]
    let publication = {
        staged.publish(&target)?;
        None
    };

    log::info!(
        "Copied entry (is_dir={}) overwrite={}",
        source_path.is_dir(),
        overwrite.unwrap_or(false)
    );
    let mut receipt = FileMutationReceipt::committed(&target);
    receipt.publication = publication;
    Ok(receipt)
}

/// Stages what `build` makes of `source`: a file, or a folder or link.
fn stage_like(
    source: &Path,
    dest_dir: &Path,
    build: impl FnOnce(&Path) -> Result<(), AppError>,
) -> Result<StagedEntry, AppError> {
    if fs::symlink_metadata(source)?.is_file() {
        StagedEntry::prepare_file(dest_dir, build)
    } else {
        StagedEntry::prepare(dest_dir, build)
    }
}

fn stage_copy(
    source: &Path,
    dest_dir: &Path,
    tracker: &mut ProgressTracker,
    observation: Option<&super::mutation::CopyObservation>,
) -> Result<StagedEntry, AppError> {
    #[cfg(not(target_os = "linux"))]
    let _ = observation;
    stage_like(source, dest_dir, |payload| {
        #[cfg(target_os = "linux")]
        if let Some(observation) = observation {
            use super::native_directory::Directory;
            use std::os::unix::fs::PermissionsExt;
            let parent = Directory::open(source.parent().expect("validated source parent"))?;
            let stage = Directory::open(payload.parent().expect("staging parent"))?;
            let outcome = super::anchored_copy::copy_entry_buffered(
                &parent,
                source.file_name().expect("source name"),
                &stage,
                payload.file_name().expect("payload name"),
                source,
                &observation.source,
                tracker,
            )?;
            if let Some(mode) = outcome.final_mode {
                super::anchored_copy::apply_copied_mode(
                    fs::set_permissions(payload, fs::Permissions::from_mode(mode)),
                    source,
                )?;
            }
            return Ok(());
        }
        copy_recursively(source, payload, tracker)
    })
}

/// [`copy_entry_overwriting_observed`] for the primitives' own tests, which
/// check staging and rollback, not where the original goes.
#[cfg(any(test, feature = "test-support"))]
pub fn copy_entry_overwriting(
    source: &Path,
    dest_dir: &Path,
    target: &Path,
    tracker: &mut ProgressTracker,
) -> Result<FileMutationReceipt, AppError> {
    copy_entry_overwriting_observed(source, dest_dir, target, Displace::Delete, tracker, None)
}

/// Build the replacement before displacing the destination. Failed publication
/// restores without replacing a racing entry; retained originals outlive errors.
pub fn copy_entry_overwriting_observed(
    source: &Path,
    dest_dir: &Path,
    target: &Path,
    displace: Displace,
    tracker: &mut ProgressTracker,
    observation: Option<&super::mutation::CopyObservation>,
) -> Result<FileMutationReceipt, AppError> {
    if displace == Displace::Trash {
        // Before staging: a refusal must not cost a whole copy first.
        super::trash::ensure_available(target)?;
    }
    let staged = stage_copy(source, dest_dir, tracker, observation)?;
    #[cfg(target_os = "linux")]
    validate_copy_observation(source, dest_dir, Some(true), observation)?;
    #[cfg(target_os = "linux")]
    let (publication, displaced) = replacement::replace(target, displace, || {
        staged.publish_observed_in(target, observation.map(|observation| &observation.parent))
    })?;
    #[cfg(not(target_os = "linux"))]
    let (_, displaced) = replacement::replace(target, displace, || staged.publish(target))?;
    let (displaced, warning) = displaced.settle();
    let receipt = FileMutationReceipt {
        displaced,
        warning,
        ..FileMutationReceipt::committed(target)
    };
    #[cfg(target_os = "linux")]
    let receipt = FileMutationReceipt {
        publication: Some(std::sync::Arc::new(publication)),
        ..receipt
    };
    Ok(receipt)
}

/// Direct filesystem test seam. Live commands and inverses use move_execution
/// so their worker cannot bypass application recovery ownership.
#[cfg(any(test, feature = "test-support"))]
pub async fn move_entry(
    source: String,
    dest_dir: String,
    overwrite: Option<bool>,
) -> Result<FileMutationReceipt, AppError> {
    run_blocking(move || move_entry_impl(source, dest_dir, overwrite)).await
}

#[cfg(any(test, feature = "test-support"))]
pub fn move_entry_impl(
    source: String,
    dest_dir: String,
    overwrite: Option<bool>,
) -> Result<FileMutationReceipt, AppError> {
    move_entry_with(source, dest_dir, overwrite, perform_move)
}

/// A move with an injected transfer step; the app's move-recovery tests
/// drive cleanup failures through it.
#[cfg(any(test, feature = "test-support"))]
pub fn move_entry_with(
    source: String,
    dest_dir: String,
    overwrite: Option<bool>,
    move_entry: impl FnOnce(&Path, &Path, &Path) -> Result<Option<FileMutationRecovery>, AppError>,
) -> Result<FileMutationReceipt, AppError> {
    let source = crate::wire_path::decode(&source)?;
    let name = source
        .file_name()
        .ok_or_else(|| AppError::InvalidPath("Invalid source path".to_string()))?;
    let target = crate::wire_path::decode(&dest_dir)?.join(name);
    let displace = (overwrite == Some(true)).then_some(Displace::Delete);
    move_to_with(&source, &target, displace, move_entry)
}

/// Moves `source` to exactly `target`, displacing what is there only as
/// `displace` allows.
pub fn move_to(
    source: &Path,
    target: &Path,
    displace: Option<Displace>,
) -> Result<FileMutationReceipt, AppError> {
    move_to_with(source, target, displace, perform_move)
}

fn move_to_with(
    source: &Path,
    target: &Path,
    displace: Option<Displace>,
    move_entry: impl FnOnce(&Path, &Path, &Path) -> Result<Option<FileMutationRecovery>, AppError>,
) -> Result<FileMutationReceipt, AppError> {
    let dest_dir = target
        .parent()
        .ok_or_else(|| AppError::InvalidPath("Move target requires a parent".into()))?;
    if !entry_exists(source) {
        // Debug-format the raw path: multi-file DnD reports "path not
        // found" (#253) and any hidden characters (percent-encoding, CR/LF
        // from uri-list parsing) must be visible in the log.
        log::warn!("move_to: source does not exist: {source:?} (target {target:?})");
        return Err(AppError::NotFound(source.display().to_string()));
    }
    if !dest_dir.exists() {
        log::warn!("move_to: dest dir does not exist: {dest_dir:?} (source {source:?})");
        return Err(AppError::NotFound(format!(
            "Destination directory does not exist: {}",
            dest_dir.display()
        )));
    }

    reject_dir_into_itself(source, dest_dir)?;

    let displace = if entry_exists(target) {
        let Some(displace) = displace else {
            return Err(AppError::AlreadyExists(target.display().to_string()));
        };
        if is_same_entry(source, target) {
            return Err(AppError::InvalidPath(format!(
                "Source and destination are the same: {}",
                source.display()
            )));
        }
        // Displacing the folder the source is in would take the source too.
        if reject_dir_into_itself(target, source.parent().unwrap_or(source)).is_err() {
            return Err(AppError::InvalidPath(format!(
                "{} is inside the folder it would replace",
                source.display()
            )));
        }
        Some(displace)
    } else {
        None
    };

    let Some(displace) = displace else {
        let recovery = move_entry(source, dest_dir, target)?;
        return Ok(FileMutationReceipt {
            recovery,
            ..FileMutationReceipt::committed(target)
        });
    };
    let (mut recovery, displaced) =
        replacement::replace(target, displace, || move_entry(source, dest_dir, target))?;
    let (displaced, warning) = match &mut recovery {
        // Both the committed destination and its displaced original may be
        // necessary for recovery after partial source removal.
        Some(recovery) => {
            recovery.displaced_path = displaced
                .retain()
                .map(|path| crate::wire_path::encode_path(&path).into_owned());
            (None, None)
        }
        None => displaced.settle(),
    };
    Ok(FileMutationReceipt {
        recovery,
        displaced,
        warning,
        ..FileMutationReceipt::committed(target)
    })
}

/// Move `source` to `target`: rename when possible, staged copy+delete for
/// cross-filesystem moves. `target` must not exist.
fn perform_move(
    source_path: &Path,
    dest_dir_path: &Path,
    target: &Path,
) -> Result<Option<FileMutationRecovery>, AppError> {
    // Raw OS error for a cross-filesystem rename, as a fallback for platforms
    // where std hasn't categorized the code into `ErrorKind::CrossesDevices`.
    // Unix `EXDEV` = 18; Windows `ERROR_NOT_SAME_DEVICE` = 17. `raw_os_error()`
    // returns the Win32 code on Windows, NOT the CRT errno, so the constant
    // must be 17 there — comparing against `libc::EXDEV` would never match.
    #[cfg(unix)]
    const CROSS_DEVICE_ERRNO: i32 = libc::EXDEV;
    #[cfg(windows)]
    const CROSS_DEVICE_ERRNO: i32 = 17;
    #[cfg(not(any(unix, windows)))]
    const CROSS_DEVICE_ERRNO: i32 = -1;

    // Try a simple rename first (works if same filesystem)
    match rename_noreplace(source_path, target) {
        Ok(()) => Ok(None),
        Err(e) => {
            // Only fall back to copy+delete for cross-filesystem moves.
            // Other errors (permission denied, etc.) should be returned immediately.
            // `CrossesDevices` (stable since Rust 1.85) is the portable signal;
            // the raw-errno check is a belt-and-suspenders fallback.
            let is_cross_device = e.kind() == std::io::ErrorKind::CrossesDevices
                || e.raw_os_error() == Some(CROSS_DEVICE_ERRNO);
            if !is_cross_device {
                log::warn!("Move failed (not cross-device): {}", e);
                return Err(AppError::Io(e));
            }
            log::info!("Cross-device move detected, falling back to copy+delete");
            // Stage the copy in the destination dir, swap it into place once
            // complete, and only then delete the source.
            cross_device_move(source_path, dest_dir_path, target, remove_entry_at)
        }
    }
}

/// Copy-then-remove across filesystems; also a seam for the app's
/// move-recovery tests.
pub fn cross_device_move(
    source: &Path,
    destination: &Path,
    target: &Path,
    cleanup: impl FnOnce(&Path) -> Result<(), AppError>,
) -> Result<Option<FileMutationRecovery>, AppError> {
    stage_like(source, destination, |payload| {
        copy_recursively(source, payload, &mut detached_tracker())
    })?
    .publish(target)?;
    // Publication is committed. Recursive cleanup can have removed any subset
    // of the source before failing, so preserve the actual effect separately
    // from the complete requested Move and never expose a retryable error.
    Ok(cleanup(source).err().map(|error| FileMutationRecovery {
        source_path: crate::wire_path::encode_path(source).into_owned(),
        destination_path: crate::wire_path::encode_path(target).into_owned(),
        error: error.to_string(),
        displaced_path: None,
    }))
}

/// Write text content to a new file.
pub async fn write_text_file(
    path: String,
    content: String,
) -> Result<FileMutationReceipt, AppError> {
    execute_entry(EntryPlan::write_text(path, content)?).await
}

/// Delete a file or directory permanently (not to trash).
pub async fn delete_entry_permanent(path: String) -> Result<(), AppError> {
    run_blocking(move || delete_path(&path)).await
}

pub use crate::files::permanent_delete::delete_path;

/// Create a symbolic link.
pub async fn create_symlink(
    target_path: String,
    link_path: String,
) -> Result<FileMutationReceipt, AppError> {
    execute_entry(EntryPlan::symlink(target_path, link_path)?).await
}

/// Walk a path accumulating file count and byte size. Never follows
/// symlinks: a symlink counts as a single entry with the link's own size,
/// so cycles can't cause unbounded recursion.
pub fn estimate_path_size(path: &Path, file_count: &mut u64, total_bytes: &mut u64) {
    walk_size(path, None, file_count, total_bytes);
}

/// [`estimate_path_size`]'s byte total, abandoned (`None`) once `stop` is
/// set, so a copy that finishes before the walk does not wait for it (#2160).
pub fn tree_bytes_until(path: &Path, stop: &std::sync::atomic::AtomicBool) -> Option<u64> {
    let (mut files, mut bytes) = (0, 0);
    walk_size(path, Some(stop), &mut files, &mut bytes).then_some(bytes)
}

/// Returns false when `stop` cut the walk short. Windows lists a folder with
/// its entries' metadata, whose size can be behind for a file still being
/// written, but costs no open per file.
fn walk_size(
    path: &Path,
    stop: Option<&std::sync::atomic::AtomicBool>,
    file_count: &mut u64,
    total_bytes: &mut u64,
) -> bool {
    let mut folders = Vec::new();
    let mut visit = |path: PathBuf, metadata: io::Result<fs::Metadata>| match metadata {
        Ok(metadata) if metadata.is_dir() => Some(path),
        Ok(metadata) => {
            // Regular files and symlinks (counted as the link itself).
            *file_count += 1;
            *total_bytes += metadata.len();
            None
        }
        Err(_) => None,
    };
    let stopped = || stop.is_some_and(|stop| stop.load(std::sync::atomic::Ordering::Relaxed));
    if stopped() {
        return false;
    }
    folders.extend(visit(path.to_path_buf(), fs::symlink_metadata(path)));
    while let Some(folder) = folders.pop() {
        if stopped() {
            return false;
        }
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            if stopped() {
                return false;
            }
            folders.extend(visit(entry.path(), entry.metadata()));
        }
    }
    true
}

/// Whether `path` is an entry of the wanted kind. `None` asks only that an
/// entry exists (lstat, so a broken symlink counts); `Some(directory)` follows
/// symlinks and requires a directory or a regular file respectively.
pub fn path_matches_kind(path: &Path, directory: Option<bool>) -> bool {
    match directory {
        None => entry_exists(path),
        Some(want_directory) => fs::metadata(path).is_ok_and(|metadata| {
            if want_directory {
                metadata.is_dir()
            } else {
                metadata.is_file()
            }
        }),
    }
}

/// Batch-check which wire paths name an entry of the wanted kind
/// ([`path_matches_kind`]); an undecodable path does not. One answer per path,
/// in order, all `false` if the check itself could not run.
pub async fn check_paths_exist(paths: Vec<String>, directory: Option<bool>) -> Vec<bool> {
    // lstat per path can stall on slow mounts; keep it off the async executor.
    let count = paths.len();
    run_blocking(move || {
        Ok(paths
            .iter()
            .map(|p| {
                crate::wire_path::decode(p).is_ok_and(|path| path_matches_kind(&path, directory))
            })
            .collect())
    })
    .await
    .unwrap_or_else(|_| vec![false; count])
}

#[cfg(test)]
#[path = "../../test_support/file_publication_regressions.rs"]
mod publication_regressions;

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;
    use tempfile::tempdir;

    #[test]
    fn selection_checks_current_kind_and_follows_valid_symlinks() {
        let root = tempdir().unwrap();
        let path = root.path().join("reused");
        fs::write(&path, b"file").unwrap();
        assert!(path_matches_kind(&path, Some(false)));
        assert!(!path_matches_kind(&path, Some(true)));
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        assert!(!path_matches_kind(&path, Some(false)));
        assert!(path_matches_kind(&path, Some(true)));
        #[cfg(unix)]
        {
            let link = root.path().join("link");
            std::os::unix::fs::symlink(&path, &link).unwrap();
            assert!(path_matches_kind(&link, Some(true)));
            fs::remove_dir(&path).unwrap();
            assert!(!path_matches_kind(&link, Some(true)));
            assert!(path_matches_kind(&link, None));
        }
    }

    #[test]
    fn checking_paths_answers_each_in_order_and_rejects_missing_or_malformed() {
        let root = tempdir().unwrap();
        let file = root.path().join("file.txt");
        fs::write(&file, b"x").unwrap();
        let wire = |path: &Path| crate::wire_path::encode_path(path).into_owned();
        let paths = vec![
            wire(&file),
            wire(&root.path().join("missing")),
            wire(root.path()),
            String::new(),
        ];
        let block_on = |paths, directory| {
            tokio::runtime::Runtime::new()
                .unwrap()
                .block_on(check_paths_exist(paths, directory))
        };
        assert_eq!(
            block_on(paths.clone(), None),
            vec![true, false, true, false]
        );
        assert_eq!(
            block_on(paths.clone(), Some(false)),
            vec![true, false, false, false]
        );
        assert_eq!(block_on(paths, Some(true)), vec![false, false, true, false]);
        assert!(block_on(Vec::new(), None).is_empty());
        // Escaped bytes that spell valid UTF-8 are a non-canonical wire path,
        // refused even though the entry they would name exists.
        #[cfg(unix)]
        {
            fs::write(root.path().join("\u{e9}"), b"x").unwrap();
            let escaped = format!("{}/\u{EFC3}\u{EFA9}", wire(root.path()));
            assert_eq!(block_on(vec![escaped], None), vec![false]);
        }
    }

    /// Distinct case-variant symlinks to one target are separate entries: a
    /// case-only rename must not treat them as one and overwrite the other.
    #[cfg(unix)]
    #[test]
    #[cfg_attr(
        target_os = "macos",
        ignore = "default APFS volumes are case-insensitive: case-variant names cannot coexist"
    )]
    fn case_variant_symlinks_to_one_target_are_not_the_same_entry() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("payload"), b"target").unwrap();
        std::os::unix::fs::symlink("payload", dir.path().join("foo")).unwrap();
        std::os::unix::fs::symlink("./payload", dir.path().join("FOO")).unwrap();
        let result = block_on(rename_entry(
            dir.path().join("foo").to_string_lossy().into_owned(),
            "FOO".into(),
        ));
        assert!(
            matches!(result, Err(AppError::AlreadyExists(_))),
            "{result:?}"
        );
        assert_eq!(
            fs::read_link(dir.path().join("FOO")).unwrap(),
            Path::new("./payload")
        );
        assert_eq!(
            fs::read_link(dir.path().join("foo")).unwrap(),
            Path::new("payload")
        );
        assert!(!is_same_entry(
            &dir.path().join("foo"),
            &dir.path().join("FOO")
        ));
        assert!(is_same_entry(
            &dir.path().join("foo"),
            &dir.path().join("foo")
        ));
    }

    /// Two hardlinked names are distinct entries: rename(2) between them is a
    /// silent no-op, so a case-only rename must report the collision instead.
    #[cfg(unix)]
    #[test]
    #[cfg_attr(
        target_os = "macos",
        ignore = "default APFS volumes are case-insensitive: case-variant names cannot coexist"
    )]
    fn case_variant_hardlinks_are_not_the_same_entry() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("foo"), b"shared").unwrap();
        fs::hard_link(dir.path().join("foo"), dir.path().join("FOO")).unwrap();
        let result = block_on(rename_entry(
            dir.path().join("foo").to_string_lossy().into_owned(),
            "FOO".into(),
        ));
        assert!(
            matches!(result, Err(AppError::AlreadyExists(_))),
            "{result:?}"
        );
        assert!(dir.path().join("foo").exists() && dir.path().join("FOO").exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_real_case_only_rename_of_one_entry_still_succeeds() {
        let dir = tempdir().unwrap();
        std::os::unix::fs::symlink("target", dir.path().join("link")).unwrap();
        block_on(rename_entry(
            dir.path().join("link").to_string_lossy().into_owned(),
            "LINK".into(),
        ))
        .unwrap();
        let names: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(names, vec![std::ffi::OsString::from("LINK")]);
    }

    #[test]
    fn test_create_directory() {
        let dir = tempdir().unwrap();
        let result = block_on(create_directory(
            dir.path().to_string_lossy().to_string(),
            "new_folder".to_string(),
        ))
        .unwrap();

        assert_eq!(result.entry.as_ref().unwrap().name, "new_folder");
        assert!(matches!(
            result.entry.as_ref().unwrap().kind,
            super::super::FileKind::Directory
        ));
        assert!(dir.path().join("new_folder").exists());
    }

    #[test]
    fn test_create_empty_file() {
        let dir = tempdir().unwrap();
        let result = block_on(create_empty_file(
            dir.path().to_string_lossy().to_string(),
            "notes.txt".to_string(),
        ))
        .unwrap();

        assert_eq!(result.entry.as_ref().unwrap().name, "notes.txt");
        assert!(matches!(
            result.entry.as_ref().unwrap().kind,
            super::super::FileKind::File
        ));
        let created = dir.path().join("notes.txt");
        assert!(created.exists());
        assert_eq!(std::fs::metadata(&created).unwrap().len(), 0);
    }

    #[test]
    fn test_create_empty_file_rejects_existing() {
        let dir = tempdir().unwrap();
        File::create(dir.path().join("dup.txt")).unwrap();

        let result = block_on(create_empty_file(
            dir.path().to_string_lossy().to_string(),
            "dup.txt".to_string(),
        ));

        assert!(matches!(result, Err(AppError::AlreadyExists(_))));
    }

    #[test]
    fn test_rename_entry() {
        let dir = tempdir().unwrap();
        let file_path = dir.path().join("old_name.txt");
        File::create(&file_path).unwrap();

        let result = block_on(rename_entry(
            file_path.to_string_lossy().to_string(),
            "new_name.txt".to_string(),
        ))
        .unwrap();

        assert_eq!(result.entry.as_ref().unwrap().name, "new_name.txt");
        assert!(!file_path.exists());
        assert!(dir.path().join("new_name.txt").exists());
    }

    // ----- Shared-fixture contract tests (#299) -----
    // Mirror `tests/contract/fs-ops.contract.test.ts` (mock side): both drive
    // the rename/delete scenarios from tests/contract/fixtures/fs_ops.json and
    // assert the same shape + semantics, so mock drift fails one side.

    fn fs_ops_fixture() -> serde_json::Value {
        serde_json::from_str(include_str!(
            "../../../../../tests/contract/fixtures/fs_ops.json"
        ))
        .expect("fixture is valid JSON")
    }

    #[test]
    fn contract_rename_matches_fixture() {
        let fx = fs_ops_fixture();
        let original = fx["rename"]["original"].as_str().unwrap();
        let new_name = fx["rename"]["new_name"].as_str().unwrap();
        let expected_kind = fx["rename"]["expected_kind"].as_str().unwrap();

        let dir = tempdir().unwrap();
        let source = dir.path().join(original);
        fs::write(&source, "x").unwrap();

        let entry = block_on(rename_entry(
            source.to_string_lossy().to_string(),
            new_name.to_string(),
        ))
        .unwrap();

        // Shape: returned entry carries the new name, full new path, and kind.
        assert_eq!(entry.entry.as_ref().unwrap().name, new_name);
        assert_eq!(
            entry.path,
            dir.path().join(new_name).to_string_lossy().to_string()
        );
        let kind = match serde_json::to_value(&entry.entry.as_ref().unwrap().kind).unwrap() {
            serde_json::Value::String(s) => s,
            other => panic!("kind did not serialize to a string: {other:?}"),
        };
        assert_eq!(kind, expected_kind);

        // Semantics: old name gone, new name present.
        assert!(!source.exists());
        assert!(dir.path().join(new_name).exists());
    }

    #[test]
    fn contract_delete_matches_fixture() {
        let fx = fs_ops_fixture();
        let target = fx["delete"]["target"].as_str().unwrap();

        let dir = tempdir().unwrap();
        let victim = dir.path().join(target);
        fs::write(&victim, "x").unwrap();
        assert!(victim.exists());

        block_on(delete_entry_permanent(victim.to_string_lossy().to_string())).unwrap();

        assert!(!victim.exists(), "deleted entry must leave the directory");
    }

    #[test]
    fn test_generate_copy_name() {
        let dir = tempdir().unwrap();

        let name = generate_copy_name(dir.path(), "test.txt".as_ref(), false);
        assert_eq!(
            name.file_name().unwrap().to_str().unwrap(),
            "test - Copy.txt"
        );

        File::create(&name).unwrap();
        let name2 = generate_copy_name(dir.path(), "test.txt".as_ref(), false);
        assert_eq!(
            name2.file_name().unwrap().to_str().unwrap(),
            "test - Copy (2).txt"
        );
    }

    #[test]
    fn test_generate_copy_name_dotfile() {
        let dir = tempdir().unwrap();

        let name = generate_copy_name(dir.path(), ".bashrc".as_ref(), false);
        assert_eq!(
            name.file_name().unwrap().to_str().unwrap(),
            ".bashrc - Copy"
        );

        File::create(&name).unwrap();
        let name2 = generate_copy_name(dir.path(), ".bashrc".as_ref(), false);
        assert_eq!(
            name2.file_name().unwrap().to_str().unwrap(),
            ".bashrc - Copy (2)"
        );
    }

    #[test]
    fn test_validate_entry_name() {
        assert!(validate_entry_name("normal.txt").is_ok());
        assert!(validate_entry_name(".hidden").is_ok());
        assert!(validate_entry_name("with spaces and (parens)").is_ok());

        assert!(validate_entry_name("").is_err());
        assert!(validate_entry_name("a/b").is_err());
        assert!(validate_entry_name("a\\b").is_err());
        assert!(validate_entry_name("/abs").is_err());
        assert!(validate_entry_name("..").is_err());
        assert!(validate_entry_name(".").is_err());
        assert!(validate_entry_name("../escape").is_err());
    }

    #[test]
    fn test_create_directory_rejects_separators() {
        let dir = tempdir().unwrap();
        let result = block_on(create_directory(
            dir.path().to_string_lossy().to_string(),
            "../evil".to_string(),
        ));
        assert!(matches!(result, Err(AppError::InvalidPath(_))));
    }

    #[test]
    fn test_rename_entry_rejects_traversal() {
        let dir = tempdir().unwrap();
        let file_path = dir.path().join("victim.txt");
        File::create(&file_path).unwrap();

        let result = block_on(rename_entry(
            file_path.to_string_lossy().to_string(),
            "sub/dir.txt".to_string(),
        ));
        assert!(matches!(result, Err(AppError::InvalidPath(_))));
        assert!(file_path.exists());
    }

    fn block_on<F: std::future::Future>(f: F) -> F::Output {
        tokio::runtime::Runtime::new().unwrap().block_on(f)
    }

    #[test]
    fn test_copy_entry_folder_with_files() {
        let dir = tempdir().unwrap();

        let source_dir = dir.path().join("my_folder");
        fs::create_dir(&source_dir).unwrap();
        fs::write(source_dir.join("file1.txt"), "hello").unwrap();
        fs::write(source_dir.join("file2.txt"), "world").unwrap();
        let sub = source_dir.join("sub");
        fs::create_dir(&sub).unwrap();
        fs::write(sub.join("nested.txt"), "nested content").unwrap();

        let dest_dir = dir.path().join("dest");
        fs::create_dir(&dest_dir).unwrap();

        let result = ordinary_copy_for_test(
            source_dir.to_string_lossy().to_string(),
            dest_dir.to_string_lossy().to_string(),
            None,
        );

        assert!(result.is_ok(), "copy_entry failed: {:?}", result.err());
        let entry = result.unwrap();
        assert_eq!(entry.entry.as_ref().unwrap().name, "my_folder");

        let copied = dest_dir.join("my_folder");
        assert!(copied.exists());
        assert!(copied.join("file1.txt").exists());
        assert!(copied.join("file2.txt").exists());
        assert!(copied.join("sub").exists());
        assert!(copied.join("sub/nested.txt").exists());
        assert_eq!(
            fs::read_to_string(copied.join("file1.txt")).unwrap(),
            "hello"
        );
    }

    #[test]
    fn test_copy_entry_folder_same_dir() {
        let dir = tempdir().unwrap();

        let source_dir = dir.path().join("my_folder");
        fs::create_dir(&source_dir).unwrap();
        fs::write(source_dir.join("file1.txt"), "hello").unwrap();

        let result = ordinary_copy_for_test(
            source_dir.to_string_lossy().to_string(),
            dir.path().to_string_lossy().to_string(),
            None,
        );

        assert!(
            result.is_ok(),
            "copy_entry same dir failed: {:?}",
            result.err()
        );
        let entry = result.unwrap();
        assert_eq!(entry.entry.as_ref().unwrap().name, "my_folder - Copy");

        let copied = dir.path().join("my_folder - Copy");
        assert!(copied.exists());
        assert!(copied.join("file1.txt").exists());
    }

    #[test]
    fn test_copy_entry_overwrite_same_path_preserves_source() {
        let dir = tempdir().unwrap();
        let file_path = dir.path().join("precious.txt");
        fs::write(&file_path, "do not destroy").unwrap();

        // Copy into the file's own parent with overwrite=true: target == source.
        let result = ordinary_copy_for_test(
            file_path.to_string_lossy().to_string(),
            dir.path().to_string_lossy().to_string(),
            Some(true),
        );

        assert!(result.is_err(), "expected same-path copy to error");
        assert_eq!(fs::read_to_string(&file_path).unwrap(), "do not destroy");
    }

    #[test]
    fn test_move_entry_overwrite_same_path_preserves_source() {
        let dir = tempdir().unwrap();
        let file_path = dir.path().join("precious.txt");
        fs::write(&file_path, "do not destroy").unwrap();

        let result = block_on(move_entry(
            file_path.to_string_lossy().to_string(),
            dir.path().to_string_lossy().to_string(),
            Some(true),
        ));

        assert!(result.is_err(), "expected same-path move to error");
        assert_eq!(fs::read_to_string(&file_path).unwrap(), "do not destroy");
    }

    #[test]
    fn test_copy_entry_dir_into_own_subdir_rejected() {
        let dir = tempdir().unwrap();
        let source_dir = dir.path().join("outer");
        let inner = source_dir.join("inner");
        fs::create_dir_all(&inner).unwrap();

        let result = ordinary_copy_for_test(
            source_dir.to_string_lossy().to_string(),
            inner.to_string_lossy().to_string(),
            None,
        );

        assert!(matches!(result, Err(AppError::InvalidPath(_))));
        assert!(source_dir.exists());
    }

    #[test]
    fn test_copy_entry_overwrite_replaces_target() {
        let dir = tempdir().unwrap();
        let src_dir = dir.path().join("src");
        let dst_dir = dir.path().join("dst");
        fs::create_dir_all(&src_dir).unwrap();
        fs::create_dir_all(&dst_dir).unwrap();
        fs::write(src_dir.join("a.txt"), "new content").unwrap();
        fs::write(dst_dir.join("a.txt"), "old content").unwrap();

        let result = ordinary_copy_for_test(
            src_dir.join("a.txt").to_string_lossy().to_string(),
            dst_dir.to_string_lossy().to_string(),
            Some(true),
        );

        assert!(result.is_ok(), "overwrite copy failed: {:?}", result.err());
        assert_eq!(
            fs::read_to_string(dst_dir.join("a.txt")).unwrap(),
            "new content"
        );
        // Source untouched, no staging leftovers.
        assert_eq!(
            fs::read_to_string(src_dir.join("a.txt")).unwrap(),
            "new content"
        );
        let leftovers: Vec<_> = fs::read_dir(&dst_dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp."))
            .collect();
        assert!(leftovers.is_empty(), "staging leftovers: {:?}", leftovers);
    }

    #[test]
    fn test_move_entry_overwrite_replaces_target() {
        let dir = tempdir().unwrap();
        let src_dir = dir.path().join("src");
        let dst_dir = dir.path().join("dst");
        fs::create_dir_all(&src_dir).unwrap();
        fs::create_dir_all(&dst_dir).unwrap();
        fs::write(src_dir.join("a.txt"), "new content").unwrap();
        fs::write(dst_dir.join("a.txt"), "old content").unwrap();

        let result = block_on(move_entry(
            src_dir.join("a.txt").to_string_lossy().to_string(),
            dst_dir.to_string_lossy().to_string(),
            Some(true),
        ));

        assert!(result.is_ok(), "overwrite move failed: {:?}", result.err());
        assert_eq!(
            fs::read_to_string(dst_dir.join("a.txt")).unwrap(),
            "new content"
        );
        assert!(!src_dir.join("a.txt").exists());
    }

    #[cfg(unix)]
    #[test]
    fn test_delete_broken_symlink() {
        let dir = tempdir().unwrap();
        let link = dir.path().join("dangling");
        std::os::unix::fs::symlink(dir.path().join("nonexistent"), &link).unwrap();
        assert!(fs::symlink_metadata(&link).is_ok());

        let result = block_on(delete_entry_permanent(link.to_string_lossy().to_string()));
        assert!(
            result.is_ok(),
            "delete broken symlink failed: {:?}",
            result.err()
        );
        assert!(fs::symlink_metadata(&link).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn test_rename_broken_symlink() {
        let dir = tempdir().unwrap();
        let link = dir.path().join("dangling");
        std::os::unix::fs::symlink(dir.path().join("nonexistent"), &link).unwrap();

        let result = block_on(rename_entry(
            link.to_string_lossy().to_string(),
            "renamed_link".to_string(),
        ));
        assert!(
            result.is_ok(),
            "rename broken symlink failed: {:?}",
            result.err()
        );
        assert!(fs::symlink_metadata(dir.path().join("renamed_link")).is_ok());
    }

    // ---- Large / streaming copy hardening (issue #174) ----

    use std::sync::atomic::AtomicBool;

    /// Streaming copy of a multi-chunk file reproduces content byte-for-byte.
    #[test]
    fn test_copy_streams_multichunk_file_exactly() {
        let dir = tempdir().unwrap();
        let src = dir.path().join("big.bin");
        // ~8 MiB + a tail, so several 1 MiB chunks plus a partial one.
        let mut data = vec![0u8; 8 * 1024 * 1024 + 7];
        for (i, b) in data.iter_mut().enumerate() {
            *b = (i % 251) as u8;
        }
        fs::write(&src, &data).unwrap();

        let mut tracker = detached_tracker();
        let dst = dir.path().join("copy.bin");
        copy_recursively(&src, &dst, &mut tracker).unwrap();

        assert_eq!(fs::metadata(&dst).unwrap().len(), data.len() as u64);
        assert_eq!(fs::read(&dst).unwrap(), data);
    }

    /// A cancellation flag set before the copy starts aborts it mid-file
    /// (proves the streaming loop checks the flag, not just between files).
    #[test]
    fn test_copy_cancel_aborts_mid_file() {
        let dir = tempdir().unwrap();
        let src = dir.path().join("big.bin");
        fs::write(&src, vec![1u8; 4 * 1024 * 1024]).unwrap();

        let flag = AtomicBool::new(true); // already cancelled
        let mut tracker =
            ProgressTracker::new(None, "copy-progress", "Copy cancelled", 0, 0, Some(&flag));
        let dst = dir.path().join("copy.bin");
        let err = copy_recursively(&src, &dst, &mut tracker).expect_err("cancelled copy must fail");
        assert!(err.to_string().contains("cancelled"), "got: {}", err);
    }

    /// A cancelled/failed copy must not leave a partially-written target.
    #[test]
    fn test_copy_cancel_cleans_up_partial_target() {
        let dir = tempdir().unwrap();
        let src_dir = dir.path().join("src");
        fs::create_dir(&src_dir).unwrap();
        fs::write(src_dir.join("a.bin"), vec![0u8; 2 * 1024 * 1024]).unwrap();
        let dest_dir = dir.path().join("dest");
        fs::create_dir(&dest_dir).unwrap();

        let flag = AtomicBool::new(true);
        let mut tracker =
            ProgressTracker::new(None, "copy-progress", "Copy cancelled", 0, 0, Some(&flag));
        let err = copy_entry_inner(&src_dir, &dest_dir, "src".as_ref(), None, &mut tracker)
            .expect_err("cancelled copy must fail");
        assert!(err.to_string().contains("cancelled"));
        assert!(
            !dest_dir.join("src").exists(),
            "partial copy should have been cleaned up"
        );
    }

    /// A moderately large directory tree copies completely without recursing
    /// unboundedly or losing entries.
    #[test]
    fn test_copy_tree_many_files() {
        let dir = tempdir().unwrap();
        let src = dir.path().join("src");
        // 1,500 files across 15 subdirs — enough to exercise the recursive walk
        // while staying fast on CI.
        for d in 0..15 {
            let sub = src.join(format!("dir{d:02}"));
            fs::create_dir_all(&sub).unwrap();
            for f in 0..100 {
                fs::write(sub.join(format!("f{f:03}.txt")), b"x").unwrap();
            }
        }
        let dest = dir.path().join("dest");
        fs::create_dir(&dest).unwrap();

        ordinary_copy_for_test(
            src.to_string_lossy().to_string(),
            dest.to_string_lossy().to_string(),
            None,
        )
        .unwrap();

        let copied = dest.join("src");
        let mut fc = 0u64;
        let mut tb = 0u64;
        estimate_path_size(&copied, &mut fc, &mut tb);
        assert_eq!(fc, 1500, "all files should be copied");
    }

    /// `depth` folders of `files` files inside each other, and as many beside.
    fn nested_tree(at: &Path, depth: usize, files: usize) {
        fs::create_dir_all(at).unwrap();
        for file in 0..files {
            fs::write(at.join(format!("f{file}")), format!("{depth}/{file}")).unwrap();
        }
        fs::create_dir(at.join("empty")).unwrap();
        if depth > 0 {
            nested_tree(&at.join("deep"), depth - 1, files);
            nested_tree(&at.join("beside"), 0, files);
        }
    }

    /// Every entry below `at`, with a file's content.
    fn contents(at: &Path) -> std::collections::BTreeMap<PathBuf, Option<Vec<u8>>> {
        let mut found = std::collections::BTreeMap::new();
        let mut folders = vec![at.to_path_buf()];
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                let content = path.is_file().then(|| fs::read(&path).unwrap());
                if content.is_none() {
                    folders.push(path.clone());
                }
                found.insert(path.strip_prefix(at).unwrap().to_path_buf(), content);
            }
        }
        found
    }

    #[test]
    fn several_threads_copy_a_tree_exactly_and_count_every_byte() {
        let dir = tempdir().unwrap();
        let (src, dst) = (dir.path().join("src"), dir.path().join("dst"));
        nested_tree(&src, 20, 30);
        let bytes = tree_bytes_until(&src, &AtomicBool::new(false)).unwrap();
        let reported = std::sync::atomic::AtomicU64::new(0);
        let report = |p: crate::progress::ByteProgress| {
            reported.fetch_max(p.bytes_done, std::sync::atomic::Ordering::Relaxed);
        };
        let mut tracker = ProgressTracker::new(None, "", "", 0, bytes, None).report_to(&report);

        let meta = fs::symlink_metadata(&src).unwrap();
        copy_with(&src, &dst, &meta, &mut tracker, Some(&FanOut::for_tests())).unwrap();
        // The next report carries everything the threads counted.
        std::thread::sleep(std::time::Duration::from_millis(110));
        tracker.advance(0, &src).unwrap();

        assert_eq!(contents(&dst), contents(&src));
        assert_eq!(reported.into_inner(), bytes);
    }

    /// A finished copy waits for the count, so not for folders it still has to
    /// open.
    #[test]
    fn a_stopped_count_opens_no_more_folders() {
        let dir = tempdir().unwrap();
        for folder in 0..20_000 {
            fs::create_dir(dir.path().join(folder.to_string())).unwrap();
        }
        let stop = AtomicBool::new(false);
        let count = || tree_bytes_until(dir.path(), &stop);
        let started = std::time::Instant::now();
        assert_eq!(count(), Some(0));
        let whole = started.elapsed();
        let waited = std::thread::scope(|scope| {
            let counting = scope.spawn(count);
            std::thread::sleep(whole / 2);
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
            let stopped = std::time::Instant::now();
            counting.join().unwrap();
            stopped.elapsed()
        });
        assert!(waited < whole / 4, "waited {waited:?} of {whole:?}");
    }

    #[test]
    fn cancel_stops_every_thread() {
        let dir = tempdir().unwrap();
        let src = dir.path().join("src");
        nested_tree(&src, 3, 200);
        let meta = fs::symlink_metadata(&src).unwrap();
        let cancelled = AtomicBool::new(false);
        // Cancelled from the first report, so while files are being copied.
        let report = |_| cancelled.store(true, std::sync::atomic::Ordering::Relaxed);
        let mut tracker = ProgressTracker::new(None, "", "Copy cancelled", 0, 1, Some(&cancelled))
            .report_to(&report);
        let dst = dir.path().join("dst");
        let error = copy_with(&src, &dst, &meta, &mut tracker, Some(&FanOut::for_tests()))
            .expect_err("a cancelled copy ends");
        assert!(error.to_string().contains("cancelled"), "got: {error}");
        let copied = contents(&dst).values().flatten().count();
        assert!(copied < 100, "{copied} files were copied after Cancel");
    }

    /// The error must not wait for the folders beside it. Whichever folder the
    /// first copied file is in loses its other files, so the thread already
    /// there meets the error next: nothing here waits for another to start.
    #[test]
    fn a_file_that_fails_ends_the_copy_of_the_folders_beside_it() {
        let dir = tempdir().unwrap();
        let src = dir.path().join("src");
        let names: Vec<_> = (0..4).map(|folder| format!("big{folder}")).collect();
        for name in &names {
            let big = src.join(name);
            fs::create_dir_all(&big).unwrap();
            for file in 0..2000 {
                fs::write(big.join(format!("f{file}")), "x").unwrap();
            }
        }
        let meta = fs::symlink_metadata(&src).unwrap();
        let dst = dir.path().join("dst");
        let once = std::sync::Once::new();
        let report = |p: crate::progress::ByteProgress| {
            once.call_once(|| {
                let failing = Path::new(&p.current_file).parent().unwrap();
                for file in 0..2000 {
                    fs::remove_file(failing.join(format!("f{file}"))).unwrap();
                }
            });
        };
        let mut tracker = detached_tracker().report_to(&report);
        let error = copy_with(&src, &dst, &meta, &mut tracker, Some(&FanOut::for_tests()))
            .expect_err("some files are gone");
        assert!(!error.to_string().contains("Another part"), "{error:?}");
        // Waiting for them would copy all of the other three.
        let copied = contents(&dst).values().flatten().count();
        assert!(copied < 6000, "{copied} files were copied");
    }

    /// A symlink cycle inside a copied tree must not cause unbounded recursion:
    /// the link is recreated as a link rather than followed.
    #[cfg(unix)]
    #[test]
    fn test_copy_tree_recreates_symlink_without_following_cycle() {
        let dir = tempdir().unwrap();
        let src = dir.path().join("src");
        fs::create_dir(&src).unwrap();
        fs::write(src.join("real.txt"), "real").unwrap();
        // Cycle: src/loop -> src
        std::os::unix::fs::symlink(&src, src.join("loop")).unwrap();

        let dest = dir.path().join("dest");
        fs::create_dir(&dest).unwrap();
        ordinary_copy_for_test(
            src.to_string_lossy().to_string(),
            dest.to_string_lossy().to_string(),
            None,
        )
        .expect("copy with symlink cycle must terminate");

        let copied = dest.join("src");
        assert!(copied.join("real.txt").exists());
        let link_meta = fs::symlink_metadata(copied.join("loop")).unwrap();
        assert!(
            link_meta.file_type().is_symlink(),
            "symlink should be recreated, not followed"
        );
    }

    /// Heavy: 1 GiB single-file copy streams without buffering the whole file.
    /// Run manually: `cargo test copy_large_sparse -- --ignored --nocapture`.
    #[test]
    #[ignore = "allocates ~1 GiB of IO; run on demand"]
    fn test_copy_large_sparse_file() {
        use std::io::{Seek, SeekFrom};
        let dir = tempdir().unwrap();
        let src = dir.path().join("huge.bin");
        let size: u64 = 1024 * 1024 * 1024;
        {
            let mut f = fs::File::create(&src).unwrap();
            f.seek(SeekFrom::Start(size - 1)).unwrap();
            f.write_all(&[0u8]).unwrap();
        }
        let dest_dir = dir.path().join("dest");
        fs::create_dir(&dest_dir).unwrap();

        let start = std::time::Instant::now();
        ordinary_copy_for_test(
            src.to_string_lossy().to_string(),
            dest_dir.to_string_lossy().to_string(),
            None,
        )
        .unwrap();
        eprintln!("1 GiB copy took {:?}", start.elapsed());
        assert_eq!(fs::metadata(dest_dir.join("huge.bin")).unwrap().len(), size);
    }

    /// Heavy: 20k-file tree copy. Run manually with `--ignored --nocapture`.
    #[test]
    #[ignore = "creates 20k files; run on demand"]
    fn test_copy_tree_20k_files() {
        let dir = tempdir().unwrap();
        let src = dir.path().join("src");
        for d in 0..40 {
            let sub = src.join(format!("dir{d:02}"));
            fs::create_dir_all(&sub).unwrap();
            for f in 0..500 {
                fs::write(sub.join(format!("f{f:03}.txt")), b"x").unwrap();
            }
        }
        let dest = dir.path().join("dest");
        fs::create_dir(&dest).unwrap();
        let start = std::time::Instant::now();
        ordinary_copy_for_test(
            src.to_string_lossy().to_string(),
            dest.to_string_lossy().to_string(),
            None,
        )
        .unwrap();
        eprintln!("20k-file tree copy took {:?}", start.elapsed());
        let mut fc = 0u64;
        let mut tb = 0u64;
        estimate_path_size(&dest.join("src"), &mut fc, &mut tb);
        assert_eq!(fc, 20_000);
    }

    #[cfg(unix)]
    #[test]
    fn issue_1594_symlink_to_dir_moves_into_its_own_target() {
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("A");
        std::fs::create_dir_all(target.join("sub")).unwrap();
        let link = root.path().join("L");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        // The link is a file-like entry: copy recreates it, move renames it.
        assert!(reject_dir_into_itself(&link, &target.join("sub")).is_ok());
        // Control: the real directory into itself via a symlinked spelling.
        assert!(reject_dir_into_itself(&target, &link.join("sub")).is_err());
        assert!(reject_dir_into_itself(&target, &target.join("sub")).is_err());
    }

    /// Behaviours the #1594 review found sound, pinned through the real copy
    /// and move entry points: a link to a directory is an entry of its own.
    #[cfg(unix)]
    #[test]
    fn issue_1594_symlink_into_its_own_target_through_copy_and_move() {
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("A");
        std::fs::create_dir_all(target.join("sub")).unwrap();
        std::fs::write(target.join("file.txt"), "kept").unwrap();
        let link = root.path().join("L");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let s = |p: &Path| p.to_string_lossy().into_owned();
        // Tree below A, without following links, as (relative path, is link).
        let tree = || {
            let mut out = Vec::new();
            let mut stack = vec![target.clone()];
            while let Some(dir) = stack.pop() {
                for entry in std::fs::read_dir(&dir).unwrap() {
                    let path = entry.unwrap().path();
                    let kind = std::fs::symlink_metadata(&path).unwrap().file_type();
                    if kind.is_dir() {
                        stack.push(path.clone());
                    }
                    let rel = path
                        .strip_prefix(&target)
                        .unwrap()
                        .to_string_lossy()
                        .into_owned();
                    out.push((rel, kind.is_symlink()));
                }
            }
            out.sort();
            out
        };

        // Copied into its own target: recreated as a link, no recursion.
        ordinary_copy_for_test(s(&link), s(&target.join("sub")), None).unwrap();
        let copy = target.join("sub").join("L");
        assert_eq!(std::fs::read_link(&copy).unwrap(), target);
        assert_eq!(
            tree(),
            [
                ("file.txt".to_string(), false),
                ("sub".to_string(), false),
                ("sub/L".to_string(), true),
            ]
        );

        // Moved into its own target: the link is renamed, the target intact.
        move_entry_impl(s(&link), s(&target), None).unwrap();
        assert!(std::fs::symlink_metadata(&link).is_err());
        assert_eq!(std::fs::read_link(target.join("L")).unwrap(), target);
        assert_eq!(
            std::fs::read_to_string(target.join("file.txt")).unwrap(),
            "kept"
        );

        // The real directory into itself through a symlinked spelling of its
        // destination is still refused, for both copy and move.
        let alias = root.path().join("M");
        std::os::unix::fs::symlink(&target, &alias).unwrap();
        let before = tree();
        let moved = move_entry_impl(s(&target), s(&alias.join("sub")), None);
        assert!(matches!(moved, Err(AppError::InvalidPath(_))), "{moved:?}");
        let copied = ordinary_copy_for_test(s(&target), s(&alias.join("sub")), None);
        assert!(
            matches!(copied, Err(AppError::InvalidPath(_))),
            "{copied:?}"
        );
        assert!(target.is_dir());
        assert_eq!(tree(), before);
    }
}

// Cross-device move recovery and admitted moves through the recovery runtime
// (`move_execution`).
#[cfg(test)]
#[path = "../../test_support/file_move_recovery.rs"]
mod move_recovery_tests;
