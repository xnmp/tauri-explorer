//! Own unpublished payloads and publish them without replacing a racing entry.
//!
//! Staging contains only newly created data. Never put a displaced user entry
//! here: its lifetime must be governed by explicit recovery, not a destructor.
//! Operations are still path-based: replacing the staging namespace from
//! another process requires artifact-identity/handle anchoring beyond this
//! destination-collision boundary.

use std::io;
use std::path::{Path, PathBuf};

use crate::error::AppError;

const STAGE_PREFIX: &str = ".tauri-explorer-stage-";

pub fn private_directory(parent: &Path, prefix: &str) -> io::Result<tempfile::TempDir> {
    let mut builder = tempfile::Builder::new();
    builder.prefix(prefix);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    builder.tempdir_in(parent)
}

/// What holds an unpublished payload, and is cleaned up with it.
enum Stage {
    /// A private directory with the payload inside.
    Directory(tempfile::TempDir),
    /// The payload itself, a hidden file in the destination.
    File(tempfile::TempPath),
}

impl Stage {
    fn close(self) -> io::Result<()> {
        match self {
            Self::Directory(directory) => directory.close(),
            Self::File(file) => {
                let folder = file.parent().map(Path::to_owned);
                match file.close() {
                    // Published, or never written. Unless the folder itself
                    // was moved: the file is still in it.
                    Err(error)
                        if error.kind() == io::ErrorKind::NotFound
                            && folder.is_some_and(|folder| folder.exists()) =>
                    {
                        Ok(())
                    }
                    result => result,
                }
            }
        }
    }

    fn keep(self) {
        match self {
            Self::Directory(directory) => drop(directory.keep()),
            Self::File(file) => drop(file.keep()),
        }
    }
}

pub struct StagedEntry {
    stage: Option<Stage>,
    payload: PathBuf,
    retain_trace_anchor: bool,
}

impl StagedEntry {
    /// The folder the payload is in.
    fn directory(&self) -> &Path {
        self.payload.parent().expect("a payload has a parent")
    }

    /// Keep a second name for the staged inode until Trace commits a terminal
    /// state. After a crash, comparing this retained inode to the target avoids
    /// attributing an unrelated file with identical bytes to our publication.
    ///
    /// A drive without hard links (Google Drive on Windows) keeps no second
    /// name, so the anchor is the payload's own path, which is gone once it is
    /// published; TraceExplorer knows that evidence by the name `payload`.
    pub fn trace_anchor(&self) -> io::Result<PathBuf> {
        self.trace_anchor_with(|payload, anchor| std::fs::hard_link(payload, anchor))
    }

    fn trace_anchor_with(
        &self,
        link: impl FnOnce(&Path, &Path) -> io::Result<()>,
    ) -> io::Result<PathBuf> {
        let anchor = self.directory().join("trace-anchor");
        match link(&self.payload, &anchor) {
            Ok(()) => Ok(anchor),
            Err(error) if no_hard_links(&error) => Ok(self.payload.clone()),
            Err(error) => Err(error),
        }
    }

    pub fn retain_trace_anchor(&mut self) {
        self.retain_trace_anchor = true;
    }

    /// Borrow a generated source while its private directory owner stays live.
    #[cfg(target_os = "linux")]
    pub fn payload(&self) -> &Path {
        &self.payload
    }

    /// Reserve a private namespace on the destination filesystem, then build
    /// an unpublished payload. Errors cannot leave a partial public target.
    pub fn prepare(
        parent: &Path,
        build: impl FnOnce(&Path) -> Result<(), AppError>,
    ) -> Result<Self, AppError> {
        // Retain a physical namespace from creation onward. A user-facing
        // symlink alias must not redirect later payload writes or cleanup.
        let parent = std::fs::canonicalize(parent)?;
        let directory = private_directory(&parent, STAGE_PREFIX)?;
        let payload = directory.path().join("payload");
        Self::build(Stage::Directory(directory), payload, build)
    }

    /// [`Self::prepare`] for a payload that is a file. On a remote mount it is
    /// staged without a directory: making and removing one are requests that
    /// the copy would wait for, for as long as the service throttles them,
    /// while rclone keeps the file itself in its cache (#2415).
    pub fn prepare_file(
        parent: &Path,
        build: impl FnOnce(&Path) -> Result<(), AppError>,
    ) -> Result<Self, AppError> {
        if super::is_remote_mount(parent) {
            Self::prepare_bare_file(parent, build)
        } else {
            Self::prepare(parent, build)
        }
    }

    fn prepare_bare_file(
        parent: &Path,
        build: impl FnOnce(&Path) -> Result<(), AppError>,
    ) -> Result<Self, AppError> {
        let parent = std::fs::canonicalize(parent)?;
        // Only the name is taken here: `build` creates the file, exclusively.
        let file = tempfile::Builder::new()
            .prefix(STAGE_PREFIX)
            .make_in(&parent, |path| match std::fs::symlink_metadata(path) {
                Ok(_) => Err(io::ErrorKind::AlreadyExists.into()),
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
                Err(error) => Err(error),
            })?
            .into_temp_path();
        let payload = file.to_path_buf();
        Self::build(Stage::File(file), payload, build)
    }

    fn build(
        stage: Stage,
        payload: PathBuf,
        build: impl FnOnce(&Path) -> Result<(), AppError>,
    ) -> Result<Self, AppError> {
        let staged = Self {
            stage: Some(stage),
            payload,
            retain_trace_anchor: false,
        };
        match build(&staged.payload) {
            Ok(()) => Ok(staged),
            Err(error) => Err(staged.abort(error)),
        }
    }

    /// Commit once. An occupied target is an error even if it appeared after
    /// name selection. Cleanup failure after commit cannot revoke success.
    pub fn publish(self, target: &Path) -> Result<(), AppError> {
        self.publish_with(target, rename_noreplace)
    }

    /// Retain the staged object's observation and publish relative to the opened
    /// destination. Reopening the public path afterward could adopt a substitute.
    #[cfg(target_os = "linux")]
    pub fn publish_observed(
        self,
        target: &Path,
    ) -> Result<super::mutation::PublishedEntry, AppError> {
        self.publish_observed_in(target, None)
    }

    #[cfg(target_os = "linux")]
    pub fn publish_observed_in(
        self,
        target: &Path,
        expected_parent: Option<&super::object_id::ObjectId>,
    ) -> Result<super::mutation::PublishedEntry, AppError> {
        use super::{
            file_identity::{of_file, version_at},
            native_directory::Directory,
        };
        let stage = Directory::open(self.directory())?;
        let staged_name = self.payload.file_name().expect("a payload has a name");
        let parent_path =
            std::fs::canonicalize(target.parent().ok_or_else(|| {
                AppError::InvalidPath("Copy publication requires a parent".into())
            })?)?;
        let parent = Directory::open(&parent_path)?;
        let identity = of_file(&parent.file)?;
        if expected_parent.is_some_and(|expected| *expected != identity) {
            return Err(AppError::Other(
                "Copy destination directory changed before publication".into(),
            ));
        }
        let physical_parent = parent.path()?;
        let stage_path = stage.path()?;
        let staged_in = match self.stage {
            Some(Stage::File(_)) => Some(stage_path.as_path()),
            _ => stage_path.parent(),
        };
        if staged_in != Some(physical_parent.as_path()) {
            return Err(AppError::Other(
                "Copy destination changed during staging".into(),
            ));
        }
        let name = target.file_name().ok_or_else(|| {
            AppError::InvalidPath("Copy publication requires an entry name".into())
        })?;
        // Observe before temporary permission changes needed for directory rename.
        let publication = super::mutation::PublishedEntry {
            path: physical_parent.join(name),
            parent: identity,
            version: version_at(&stage, staged_name)?,
        };
        let staged_name = staged_name.to_owned();
        self.publish_with(target, |_, _| {
            stage.rename_new(&staged_name, &parent, name)?;
            Ok(publication)
        })
    }

    fn publish_with<T>(
        mut self,
        target: &Path,
        publish: impl FnOnce(&Path, &Path) -> io::Result<T>,
    ) -> Result<T, AppError> {
        // POSIX may require write permission on a directory when moving it
        // between parents (updating '..'). A copied read-only directory must
        // stay writable while unpublished, then regain its final permissions.
        #[cfg(unix)]
        let permissions = match movable_directory(&self.payload) {
            Ok(permissions) => permissions,
            Err(error) => return Err(self.abort(error.into())),
        };
        let result = match publish(&self.payload, target) {
            Ok(result) => result,
            Err(error) => return Err(self.abort(error.into())),
        };
        #[cfg(unix)]
        if let Some((directory, permissions)) = permissions {
            // Restore through the captured handle, so a post-publication path
            // replacement cannot redirect this metadata change to another entry.
            if let Err(error) = directory.set_permissions(permissions) {
                log::warn!(
                    "Published {} but could not restore its directory permissions: {error}",
                    target.display()
                );
            }
        }
        let staging_path = self.directory().to_owned();
        if let Err(error) = self.close_stage() {
            log::warn!(
                "Published {} but could not remove its staging in {}: {error}",
                target.display(),
                staging_path.display()
            );
        }
        Ok(result)
    }

    fn abort(mut self, cause: AppError) -> AppError {
        let staging_path = self.directory().to_owned();
        match self.close_stage() {
            Ok(()) => cause,
            Err(cleanup) => AppError::Other(format!(
                "{cause}; unfinished staging data remains at {}: {cleanup}",
                staging_path.display()
            )),
        }
    }

    fn close_stage(&mut self) -> io::Result<()> {
        let stage = self.stage.take().expect("the stage is owned");
        if self.retain_trace_anchor {
            stage.keep();
            Ok(())
        } else {
            stage.close()
        }
    }
}

impl Drop for StagedEntry {
    fn drop(&mut self) {
        if self.retain_trace_anchor {
            if let Some(stage) = self.stage.take() {
                stage.keep();
            }
        }
    }
}

/// Whether a failed hard link says the filesystem has none.
fn no_hard_links(error: &io::Error) -> bool {
    #[cfg(unix)]
    const CODES: [i32; 2] = [libc::EPERM, libc::ENOTSUP];
    // ERROR_INVALID_FUNCTION and ERROR_NOT_SUPPORTED.
    #[cfg(not(unix))]
    const CODES: [i32; 2] = [1, 50];
    error.kind() == io::ErrorKind::Unsupported
        || error
            .raw_os_error()
            .is_some_and(|code| CODES.contains(&code))
}

#[cfg(unix)]
fn movable_directory(path: &Path) -> io::Result<Option<(std::fs::File, std::fs::Permissions)>> {
    use std::{fs, os::unix::fs::PermissionsExt};
    let metadata = fs::symlink_metadata(path)?;
    let permissions = metadata.permissions();
    if !metadata.is_dir() || permissions.mode() & 0o200 != 0 {
        return Ok(None);
    }
    // This is newly built data in our private staging namespace, never the
    // user's source or a displaced original. Read permission lets us retain
    // an fd for finalization even when copied mode bits deny the new owner read.
    fs::set_permissions(path, fs::Permissions::from_mode(permissions.mode() | 0o600))?;
    Ok(Some((fs::File::open(path)?, permissions)))
}

/// A same-filesystem rename that atomically refuses an occupied destination.
/// Elsewhere than Linux an unsupported filesystem fails closed; on Linux the
/// name is checked right before a plain rename (`Directory::rename_new`).
/// Keep EXDEV intact for cross-volume policy.
pub fn rename_noreplace(source: &Path, target: &Path) -> io::Result<()> {
    let result = native_rename_noreplace(source, target);
    #[cfg(target_os = "linux")]
    if result.as_ref().is_err_and(|error| {
        error
            .raw_os_error()
            .is_some_and(super::recovery::move_capability_model::unsupported_exclusive_rename)
    }) {
        use super::native_directory::Directory;
        let parent = |path: &Path| {
            let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
            Directory::open_searchable(&std::fs::canonicalize(parent)?)
        };
        let name = |path: &Path| {
            path.file_name()
                .map(std::ffi::OsStr::to_owned)
                .ok_or(io::ErrorKind::InvalidInput)
        };
        return parent(source)?.rename_new(&name(source)?, &parent(target)?, &name(target)?);
    }
    result
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn native_rename_noreplace(source: &Path, target: &Path) -> io::Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let native_path = |path: &Path| {
        CString::new(path.as_os_str().as_bytes())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "Path contains a NUL byte"))
    };
    let source = native_path(source)?;
    let target = native_path(target)?;
    // SAFETY: both C strings remain alive and NUL-terminated for the call.
    #[cfg(target_os = "linux")]
    let result = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            source.as_ptr(),
            libc::AT_FDCWD,
            target.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    // SAFETY: same C-string lifetime as above; RENAME_EXCL refuses replacement.
    #[cfg(target_os = "macos")]
    let result = unsafe { libc::renamex_np(source.as_ptr(), target.as_ptr(), libc::RENAME_EXCL) };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(target_os = "windows")]
fn native_rename_noreplace(source: &Path, target: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MoveFileExW(source: *const u16, target: *const u16, flags: u32) -> i32;
    }
    let native_path = |path: &Path| {
        let mut value: Vec<u16> = path.as_os_str().encode_wide().collect();
        if value.contains(&0) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Path contains a NUL byte",
            ));
        }
        value.push(0);
        Ok(value)
    };
    let source = native_path(source)?;
    let target = native_path(target)?;
    // SAFETY: the terminated UTF-16 buffers live for the call. No replace or
    // copy flags: cross-volume fallback belongs to the transaction owner.
    let result = unsafe { MoveFileExW(source.as_ptr(), target.as_ptr(), 0) };
    if result != 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
fn native_rename_noreplace(_source: &Path, _target: &Path) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Atomic no-replace rename is unavailable",
    ))
}

#[cfg(test)]
#[path = "../../test_support/file_publication.rs"]
mod tests;
