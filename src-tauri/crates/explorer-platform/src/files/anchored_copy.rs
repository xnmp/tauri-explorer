//! Descriptor-relative, cancellable copying into an already-owned private root.
//! Errors deliberately retain partial output for the recovery phase owner.

use super::{
    entry_version::EntryVersion,
    file_identity::{version_at, version_from_metadata},
    native_directory::Directory,
    parallel_io::{self, FanOut},
};
use crate::{error::AppError, progress::ProgressTracker};
use rayon::iter::{IntoParallelIterator, ParallelIterator};
use std::{
    ffi::{OsStr, OsString},
    fs, io,
    io::{Read, Write},
    os::unix::fs::PermissionsExt,
    path::Path,
    sync::{Mutex, MutexGuard, PoisonError},
};

const COPY_BUFFER_BYTES: usize = 1024 * 1024;
const MAX_DEPTH: usize = 256;
const MAX_SYMLINK_BYTES: usize = 64 * 1024;

/// Told by whichever thread copies, one at a time.
pub trait CopyProgress: Send {
    fn check_cancelled(&mut self) -> Result<(), AppError>;
    fn advance(&mut self, bytes: u64, current_file: &Path) -> Result<(), AppError>;
}

impl CopyProgress for ProgressTracker<'_> {
    fn check_cancelled(&mut self) -> Result<(), AppError> {
        ProgressTracker::check_cancelled(self)
    }

    fn advance(&mut self, bytes: u64, current_file: &Path) -> Result<(), AppError> {
        ProgressTracker::advance(self, bytes, current_file)
    }
}

#[derive(Debug, Eq, PartialEq)]
pub struct CopyOutcome {
    pub version: EntryVersion,
    pub final_mode: Option<u32>,
}

/// Copy one exact source entry into an absent target name. Source and target
/// payloads are never reopened by path; `display_path` is progress text only.
/// Each completed directory syncs all child names once, and this outer boundary
/// syncs the root name before returning the final observed version.
pub fn copy_entry(
    source_parent: &Directory,
    source_name: &OsStr,
    target_parent: &Directory,
    target_name: &OsStr,
    display_path: &Path,
    expected: &EntryVersion,
    progress: &mut impl CopyProgress,
) -> Result<CopyOutcome, AppError> {
    copy_with(
        Source {
            parent: source_parent,
            name: source_name,
            display_path,
            expected,
        },
        Target {
            parent: target_parent,
            name: target_name,
        },
        progress,
        true,
        None,
        set_native_mode,
    )
}

/// Ordinary staged copies retain the same identity checks, without the
/// per-file durability barriers required by a recovery journal. A folder is
/// copied on several threads where the storage gains from it.
pub fn copy_entry_buffered(
    source_parent: &Directory,
    source_name: &OsStr,
    target_parent: &Directory,
    target_name: &OsStr,
    display_path: &Path,
    expected: &EntryVersion,
    progress: &mut impl CopyProgress,
) -> Result<CopyOutcome, AppError> {
    let fan_out = expected
        .directory
        .then(|| parallel_io::for_storage_of(&[source_parent, target_parent]))
        .flatten();
    copy_with(
        Source {
            parent: source_parent,
            name: source_name,
            display_path,
            expected,
        },
        Target {
            parent: target_parent,
            name: target_name,
        },
        progress,
        false,
        fan_out,
        set_native_mode,
    )
}

fn copy_with(
    source: Source<'_>,
    target: Target<'_>,
    progress: &mut impl CopyProgress,
    durable: bool,
    fan_out: Option<FanOut>,
    set_mode: SetMode,
) -> Result<CopyOutcome, AppError> {
    let Source {
        parent: source_parent,
        name: source_name,
        expected,
        ..
    } = source;
    let Target {
        parent: target_parent,
        name: target_name,
    } = target;
    expected.validate()?;
    verify_named(source_parent, source_name, expected)?;
    let copier = Copier {
        progress: Mutex::new(progress),
        buffers: Mutex::default(),
        durable,
        set_mode,
    };
    let fan_out = fan_out.as_ref();
    let copy = || copier.copy_node(source, target, 1, true, fan_out);
    let version = match fan_out {
        Some(fan_out) => fan_out.run(copy),
        None => copy(),
    }?;
    copier.check_cancelled()?;
    if durable {
        target_parent.sync()?;
    }
    verify_target(target_parent, target_name, &version)?;
    verify_named(source_parent, source_name, expected)?;
    Ok(CopyOutcome {
        version,
        final_mode: expected.directory.then_some(permission_mode(expected)),
    })
}

#[derive(Clone, Copy)]
struct Source<'a> {
    parent: &'a Directory,
    name: &'a OsStr,
    display_path: &'a Path,
    expected: &'a EntryVersion,
}

#[derive(Clone, Copy)]
struct Target<'a> {
    parent: &'a Directory,
    name: &'a OsStr,
}

struct Copier<'a, P> {
    progress: Mutex<&'a mut P>,
    /// Copy buffers no file is using.
    buffers: Mutex<Vec<Vec<u8>>>,
    durable: bool,
    set_mode: SetMode,
}

/// A panic elsewhere already ends the copy; what it held is still sound.
fn lock<T>(shared: &Mutex<T>) -> MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<P: CopyProgress> Copier<'_, P> {
    fn check_cancelled(&self) -> Result<(), AppError> {
        lock(&self.progress).check_cancelled()
    }

    fn advance(&self, bytes: u64, current_file: &Path) -> Result<(), AppError> {
        lock(&self.progress).advance(bytes, current_file)
    }

    fn copy_node(
        &self,
        source: Source<'_>,
        target: Target<'_>,
        depth: usize,
        root: bool,
        fan_out: Option<&FanOut>,
    ) -> Result<EntryVersion, AppError> {
        if depth > MAX_DEPTH {
            return Err(AppError::InvalidPath(format!(
                "Copy source exceeds the {MAX_DEPTH}-directory depth limit"
            )));
        }
        verify_named(source.parent, source.name, source.expected)?;
        if source.expected.symlink {
            self.copy_symlink(source, target)
        } else if source.expected.directory {
            self.copy_directory(source, target, depth, root, fan_out)
        } else if source.expected.mode & 0o170000 == 0o100000 {
            self.copy_file(source, target)
        } else {
            Err(AppError::InvalidPath(format!(
                "Copy source is not a regular file, directory, or symbolic link: {}",
                source.display_path.display()
            )))
        }
    }

    fn copy_file(
        &self,
        source_entry: Source<'_>,
        target_entry: Target<'_>,
    ) -> Result<EntryVersion, AppError> {
        let mut source = source_entry.parent.open_file(source_entry.name)?;
        verify_handle(
            &source,
            source_entry.expected,
            "Copy source file changed before reading",
        )?;
        self.check_cancelled()?;
        let mut target = target_entry.parent.create_file(target_entry.name)?;
        let mut buffer = lock(&self.buffers)
            .pop()
            .unwrap_or_else(|| vec![0; COPY_BUFFER_BYTES]);
        let mut remaining = source_entry.expected.size;
        while remaining != 0 {
            self.check_cancelled()?;
            let requested = usize::try_from(remaining.min(buffer.len() as u64))
                .expect("copy chunk is bounded by the buffer length");
            let read = source.read(&mut buffer[..requested])?;
            if read == 0 {
                return Err(AppError::Other(
                    "Copy source file became shorter while reading".into(),
                ));
            }
            self.check_cancelled()?;
            target.write_all(&buffer[..read])?;
            self.advance(read as u64, source_entry.display_path)?;
            remaining -= read as u64;
        }
        self.check_cancelled()?;
        if source.read(&mut buffer[..1])? != 0 {
            return Err(AppError::Other(
                "Copy source file became longer while reading".into(),
            ));
        }
        lock(&self.buffers).push(buffer);
        self.check_cancelled()?;
        target.flush()?;
        verify_handle(
            &source,
            source_entry.expected,
            "Copy source file changed while reading",
        )?;
        verify_named(
            source_entry.parent,
            source_entry.name,
            source_entry.expected,
        )?;
        self.check_cancelled()?;
        apply_copied_mode(
            (self.set_mode)(&target, permission_mode(source_entry.expected)),
            source_entry.display_path,
        )?;
        self.check_cancelled()?;
        if self.durable {
            target.sync_all()?;
        }
        self.check_cancelled()?;
        let version = version_from_metadata(&target.metadata()?)?;
        verify_target(target_entry.parent, target_entry.name, &version)?;
        verify_handle(
            &source,
            source_entry.expected,
            "Copy source file changed before completion",
        )?;
        verify_named(
            source_entry.parent,
            source_entry.name,
            source_entry.expected,
        )?;
        Ok(version)
    }

    fn copy_directory(
        &self,
        source_entry: Source<'_>,
        target_entry: Target<'_>,
        depth: usize,
        root: bool,
        fan_out: Option<&FanOut>,
    ) -> Result<EntryVersion, AppError> {
        let source = source_entry.parent.open_existing(source_entry.name)?;
        verify_directory_handle(
            &source,
            source_entry.expected,
            "Copy source directory changed before reading",
        )?;
        self.check_cancelled()?;
        let target = target_entry.parent.create_directory(target_entry.name)?;
        let names = source.entries()?.collect::<io::Result<Vec<OsString>>>()?;
        let copy_child = |name: OsString, fan_out: Option<&FanOut>| {
            self.check_cancelled()?;
            let child = version_at(&source, &name)?;
            let child_display = source_entry.display_path.join(&name);
            self.copy_node(
                Source {
                    parent: &source,
                    name: &name,
                    display_path: &child_display,
                    expected: &child,
                },
                Target {
                    parent: &target,
                    name: &name,
                },
                depth + 1,
                false,
                fan_out,
            )?;
            Ok::<_, AppError>(())
        };
        let in_turn = |names: Vec<_>| {
            names
                .into_iter()
                .try_for_each(|name| copy_child(name, None))
        };
        match fan_out.map(|fan_out| (fan_out, fan_out.open())) {
            Some((_, Some(_open))) => names
                .into_par_iter()
                .try_for_each(|name| copy_child(name, fan_out))?,
            Some((fan_out, None)) => {
                let _alone = fan_out.alone();
                in_turn(names)?;
            }
            None => in_turn(names)?,
        }
        verify_directory_handle(
            &source,
            source_entry.expected,
            "Copy source directory changed while reading",
        )?;
        verify_named(
            source_entry.parent,
            source_entry.name,
            source_entry.expected,
        )?;
        self.check_cancelled()?;
        let final_mode = permission_mode(source_entry.expected);
        let applied_mode = if root { final_mode | 0o700 } else { final_mode };
        apply_copied_mode(
            (self.set_mode)(&target.file, applied_mode),
            source_entry.display_path,
        )?;
        self.check_cancelled()?;
        if self.durable {
            target.sync()?;
        }
        self.check_cancelled()?;
        let version = version_from_metadata(&target.metadata()?)?;
        verify_target(target_entry.parent, target_entry.name, &version)?;
        verify_directory_handle(
            &source,
            source_entry.expected,
            "Copy source directory changed before completion",
        )?;
        verify_named(
            source_entry.parent,
            source_entry.name,
            source_entry.expected,
        )?;
        Ok(version)
    }

    fn copy_symlink(
        &self,
        source: Source<'_>,
        target: Target<'_>,
    ) -> Result<EntryVersion, AppError> {
        let link = source.parent.read_link(source.name, MAX_SYMLINK_BYTES)?;
        verify_named(source.parent, source.name, source.expected)?;
        self.check_cancelled()?;
        target.parent.create_symlink(target.name, &link)?;
        let version = version_at(target.parent, target.name)?;
        let created_link = target.parent.read_link(target.name, MAX_SYMLINK_BYTES)?;
        if !version.symlink || created_link != link {
            return Err(AppError::MutationUncertain(
                "Copy target symbolic link changed during creation".into(),
            ));
        }
        self.advance(source.expected.size, source.display_path)?;
        verify_named(source.parent, source.name, source.expected)?;
        verify_target(target.parent, target.name, &version)?;
        if target.parent.read_link(target.name, MAX_SYMLINK_BYTES)? != link {
            return Err(AppError::MutationUncertain(
                "Copy target symbolic link changed before durability completed".into(),
            ));
        }
        Ok(version)
    }
}

fn verify_handle(file: &fs::File, expected: &EntryVersion, message: &str) -> Result<(), AppError> {
    if version_from_metadata(&file.metadata()?)? != *expected {
        return Err(AppError::Other(message.into()));
    }
    Ok(())
}

fn verify_directory_handle(
    directory: &Directory,
    expected: &EntryVersion,
    message: &str,
) -> Result<(), AppError> {
    if version_from_metadata(&directory.metadata()?)? != *expected {
        return Err(AppError::Other(message.into()));
    }
    Ok(())
}

fn verify_named(parent: &Directory, name: &OsStr, expected: &EntryVersion) -> Result<(), AppError> {
    if version_at(parent, name)? != *expected {
        return Err(AppError::Other(
            "Copy source name or contents changed after admission".into(),
        ));
    }
    Ok(())
}

fn verify_target(
    parent: &Directory,
    name: &OsStr,
    expected: &EntryVersion,
) -> Result<(), AppError> {
    if version_at(parent, name)? != *expected {
        return Err(AppError::MutationUncertain(
            "Copy target namespace changed before durability completed".into(),
        ));
    }
    Ok(())
}

/// Changes the Unix mode of a newly created payload through its handle.
/// Injected so tests can model filesystems without a settable mode (#1507).
type SetMode = fn(&fs::File, u32) -> io::Result<()>;

fn set_native_mode(file: &fs::File, mode: u32) -> io::Result<()> {
    file.set_permissions(fs::Permissions::from_mode(mode))
}

/// Mode preservation is metadata on newly created private payload, never a
/// namespace or content effect. Filesystems with no settable Unix permission
/// model reject it with `ENOTSUP`/`EOPNOTSUPP`: gvfsd-fuse maps every chmod to
/// `unix::mode`, which the Google Drive backend (and other GVfs backends) do
/// not implement, so a strict copy could never paste onto them (#1507). Keep
/// the destination's synthesized mode there, as `cp` does, and observe the
/// resulting version afterwards. Every other failure (`EPERM`, `EROFS`, `EIO`,
/// ...) still fails the copy: those come from a permission model that exists.
pub fn apply_copied_mode(result: io::Result<()>, display_path: &Path) -> io::Result<()> {
    match result {
        Err(error) if mode_unsupported(&error) => {
            log::debug!(
                "Destination filesystem cannot set the copied mode of {}; keeping its own: {error}",
                display_path.display()
            );
            Ok(())
        }
        other => other,
    }
}

fn mode_unsupported(error: &io::Error) -> bool {
    // Linux defines ENOTSUP as EOPNOTSUPP; other Unix targets keep two values.
    matches!(error.raw_os_error(), Some(code) if code == libc::ENOTSUP || code == libc::EOPNOTSUPP)
}

fn permission_mode(version: &EntryVersion) -> u32 {
    version.mode & 0o7777
}

#[cfg(test)]
#[path = "../../test_support/anchored_copy.rs"]
mod tests;
