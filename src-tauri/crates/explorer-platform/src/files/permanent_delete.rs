//! Permanent deletion binds its effect to the object that was selected.
//!
//! On Unix a selected entry is first captured by an atomic no-replace rename
//! into a fresh private sibling directory, through a retained handle to the
//! verified physical parent. Its identity is checked after that move and
//! before any irreversible removal: a replaced leaf or ancestor is restored
//! (or retained and reported), never deleted. The guarantee covers
//! substitution of the requested namespace by other processes; it does not
//! defend the private staging directory against a hostile same-user process,
//! nor prove the provenance of every descendant discovered while removing.
//!
//! Windows keeps its path-based removal and makes no identity claim; a
//! handle-disposition adapter is separate work.
//!
//! GVfs FUSE mounts (Google Drive, SMB, SFTP, ... under
//! `$XDG_RUNTIME_DIR/gvfs`) are removed in place instead (#1508). Their inode
//! numbers are libfuse path-node ids rather than remote object identities, and
//! the staging folder and capture rename are remote service writes: Google
//! Drive applies the capture as a metadata update whose refreshed entry can
//! carry a new modification time, which the capture check compares. In-place
//! removal keeps the selection's claims, the full version and birth-time check
//! immediately before removal and the walk's depth-1 object admission; like
//! every leaf `unlinkat`, it cannot fence a substitution between that last
//! check and the removal.
use crate::{error::AppError, files::trash_artifact::TrashSuccess};
use std::path::Path;

#[cfg(unix)]
pub use unix::prepare_selection;
#[cfg(unix)]
pub use unix::{prepare_exact_selection, PreparedSelection as ExactSelection};

/// Delete one entry now. The returned warning reports completed deletion with
/// leftover empty staging, which must not become an uncertain failure.
pub fn delete(path: &Path) -> Result<TrashSuccess, AppError> {
    #[cfg(unix)]
    {
        unix::delete_native(path)
    }
    #[cfg(not(unix))]
    {
        let is_dir = std::fs::symlink_metadata(path)?.is_dir();
        remove_entry_at(path).map_err(|error| AppError::MutationUncertain(error.to_string()))?;
        log::info!("Permanently deleted entry (is_dir={is_dir})");
        Ok(TrashSuccess::default())
    }
}

/// Permanently delete the entry a wire path names, logging a completed-with-
/// warning receipt instead of returning it.
pub fn delete_path(path: &str) -> Result<(), AppError> {
    delete_native_path(&crate::wire_path::decode(path)?)
}

pub fn delete_native_path(file_path: &Path) -> Result<(), AppError> {
    let success = delete(file_path)?;
    if let Some(warning) = success.warning {
        log::warn!("{warning}");
    }
    Ok(())
}

/// Permanent deletion with its completed-with-warning receipt preserved.
#[cfg(not(target_os = "linux"))]
pub fn delete_path_receipt(path: &str) -> Result<TrashSuccess, AppError> {
    delete(&crate::wire_path::decode(path)?)
}

/// Remove a file, directory tree, or symlink (the link itself, not its target).
pub fn remove_entry_at(path: &Path) -> Result<(), AppError> {
    let meta = std::fs::symlink_metadata(path)?;
    if meta.is_dir() {
        #[cfg(windows)]
        super::windows_removal::remove_tree(path)?;
        #[cfg(not(windows))]
        std::fs::remove_dir_all(path)?;
    } else if meta.file_type().is_symlink() {
        #[cfg(windows)]
        std::fs::remove_file(path).or_else(|_| std::fs::remove_dir(path))?;
        #[cfg(not(windows))]
        std::fs::remove_file(path)?;
    } else {
        std::fs::remove_file(path)?;
    }
    Ok(())
}

/// Native namespace effects, injectable so tests can substitute entries at the
/// exact seam between the last check and the atomic capture.
#[cfg(unix)]
pub trait Operations {
    fn rename(
        &mut self,
        source: &super::native_directory::Directory,
        name: &std::ffi::OsStr,
        target: &super::native_directory::Directory,
        target_name: &std::ffi::OsStr,
    ) -> std::io::Result<()> {
        source.rename_to(name, target, target_name)
    }

    fn make_directory(
        &mut self,
        parent: &super::native_directory::Directory,
        name: &std::ffi::OsStr,
    ) -> std::io::Result<()> {
        parent.make_directory(name)
    }

    fn unlink(
        &mut self,
        directory: &super::native_directory::Directory,
        name: &std::ffi::OsStr,
        is_directory: bool,
    ) -> std::io::Result<()> {
        directory.unlink(name, is_directory)
    }

    /// Threads that may empty `payload` past [`Self::unlink`].
    fn fan_out(
        &self,
        _payload: &super::native_directory::Directory,
    ) -> Option<super::parallel_io::FanOut> {
        None
    }
}

#[cfg(unix)]
struct Native;

#[cfg(unix)]
impl Operations for Native {
    fn fan_out(
        &self,
        payload: &super::native_directory::Directory,
    ) -> Option<super::parallel_io::FanOut> {
        super::parallel_io::for_storage_of(&[payload])
    }
}

// Selections are admitted on Linux only; other Unix platforms delete one path.
#[cfg(unix)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
mod unix {
    use super::{Native, Operations};
    use crate::{
        error::AppError,
        files::{
            entry_version::EntryVersion,
            file_identity::{of_file, version_at},
            native_directory::Directory,
            object_id::ObjectId,
            prepared_selection::{self, Preparation, SelectionItem, MAX_PLAN_BYTES},
            recovery::resources::{self, Access, Scope, SelectionRole},
            trash_artifact::TrashSuccess,
            tree_removal::{self, AbsentRoot, MountEvidence, Policy, Removal},
        },
    };
    use std::{
        ffi::{OsStr, OsString},
        io,
        os::unix::fs::MetadataExt,
        path::{Path, PathBuf},
        sync::Arc,
    };

    const PAYLOAD: &str = "payload";
    const CONTAINER_PREFIX: &str = ".tauri-delete-";

    /// A captured payload was verified just before removal starts. Deeper
    /// trees stop with retained residue rather than growing without bound.
    /// Mount ids refine the device boundary where the kernel reports them;
    /// without them a same-device bind mount stays undetectable, as it does for
    /// every other device-based check, rather than refusing every deletion.
    const REMOVAL: Policy = Policy {
        max_depth: 32_768,
        mount_evidence: MountEvidence::DeviceFallback,
        absent_root: AbsentRoot::Refused,
    };

    /// Removal authority for one captured payload: the walk may start only at
    /// the object that was captured, and its effects go through `operations`.
    struct Captured<'a, O> {
        operations: &'a mut O,
        object: ObjectId,
    }

    impl<O: Operations> Removal for Captured<'_, O> {
        type Error = io::Error;

        fn admit(&mut self, entry: &tree_removal::Entry<'_>) -> io::Result<()> {
            if entry.depth == 1 && entry.version.object != self.object {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "The captured item changed before it could be deleted",
                ));
            }
            Ok(())
        }

        fn unlink(
            &mut self,
            directory: &Directory,
            name: &OsStr,
            is_directory: bool,
        ) -> io::Result<()> {
            self.operations.unlink(directory, name, is_directory)
        }

        fn fan_out(&self, root: &Directory) -> Option<super::super::parallel_io::FanOut> {
            self.operations.fan_out(root)
        }
    }

    pub type PreparedSelection = prepared_selection::PreparedSelection<Item>;

    impl SelectionItem for Item {
        const NOUN: &'static str = "Deletion";
        const EXECUTION: &'static str = "Deletion";

        fn retained_bytes(&self) -> usize {
            self.parent.capacity() + self.name.capacity() + self.container.capacity()
        }
    }

    /// One observed physical entry and its planned private staging sibling.
    /// Crate-visible only because the shared prepared-selection type names it.
    pub struct Item {
        parent: PathBuf,
        parent_object: ObjectId,
        name: OsString,
        version: EntryVersion,
        /// Linux birth time: unlike mtime it cannot be forged with `utimensat`,
        /// so a reused inode with replicated metadata still mismatches.
        birth: Option<Birth>,
        container: OsString,
        capture: Capture,
    }

    /// How an item is bound to its selected object before removal.
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub enum Capture {
        /// Rename into fresh private staging and verify there (the default).
        Staged,
        /// Verify at the selected name, then remove there: GVfs and rclone
        /// FUSE have no stable object identity for staging to prove (#1508,
        /// #2109).
        InPlace,
    }

    /// Capture policy for a physical source, from the mount holding its
    /// parent. An unreadable mount table keeps the staged default.
    #[cfg(target_os = "linux")]
    pub fn capture_for(
        mounts: Option<&crate::files::trash_mounts::MountSnapshot>,
        physical: &Path,
    ) -> Capture {
        let in_gvfs = physical
            .parent()
            .zip(mounts)
            .and_then(|(parent, mounts)| mounts.resolve(parent).ok().map(|m| m.is_remote_fuse()))
            .unwrap_or(false);
        if in_gvfs {
            Capture::InPlace
        } else {
            Capture::Staged
        }
    }

    /// The default capture policy: one mount-table snapshot per selection.
    fn native_capture() -> impl FnMut(&Path) -> Capture {
        #[cfg(target_os = "linux")]
        {
            let mut mounts = None;
            move |physical: &Path| {
                let mounts = mounts
                    .get_or_insert_with(|| crate::files::trash_mounts::MountSnapshot::read().ok());
                capture_for(mounts.as_ref(), physical)
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            |_: &Path| Capture::Staged
        }
    }

    pub type Birth = (i64, u32);

    /// Birth time of `name` relative to `directory` (or an absolute path with
    /// `AT_FDCWD`), without following a final symlink. `None` when the
    /// filesystem or kernel does not report it.
    #[cfg(target_os = "linux")]
    fn birth_time(directory: libc::c_int, name: &std::ffi::CStr) -> io::Result<Option<Birth>> {
        let mut stat = std::mem::MaybeUninit::<libc::statx>::zeroed();
        // SAFETY: the descriptor (or AT_FDCWD) and terminated name are valid,
        // and stat is writable storage for the kernel to fill.
        let result = unsafe {
            libc::statx(
                directory,
                name.as_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
                libc::STATX_BTIME,
                stat.as_mut_ptr(),
            )
        };
        if result != 0 {
            let error = io::Error::last_os_error();
            return match error.raw_os_error() {
                Some(libc::ENOSYS) => Ok(None),
                _ => Err(error),
            };
        }
        // SAFETY: successful statx initialized stat.
        let stat = unsafe { stat.assume_init() };
        Ok((stat.stx_mask & libc::STATX_BTIME != 0)
            .then_some((stat.stx_btime.tv_sec, stat.stx_btime.tv_nsec)))
    }

    #[cfg(target_os = "linux")]
    fn birth_of_path(path: &Path) -> io::Result<Option<Birth>> {
        use std::os::unix::ffi::OsStrExt;
        let path = std::ffi::CString::new(path.as_os_str().as_bytes())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "Path contains a NUL byte"))?;
        birth_time(libc::AT_FDCWD, &path)
    }

    #[cfg(all(test, target_os = "linux"))]
    pub fn birth_of_path_for_test(path: &Path) -> io::Result<Option<Birth>> {
        birth_of_path(path)
    }

    #[cfg(target_os = "linux")]
    fn birth_at(directory: &Directory, name: &OsStr) -> io::Result<Option<Birth>> {
        use std::os::fd::AsRawFd;
        birth_time(
            directory.file.as_raw_fd(),
            &crate::files::native_directory::native_name(name)?,
        )
    }

    #[cfg(not(target_os = "linux"))]
    fn birth_of_path(_: &Path) -> io::Result<Option<Birth>> {
        Ok(None)
    }

    #[cfg(not(target_os = "linux"))]
    fn birth_at(_: &Directory, _: &OsStr) -> io::Result<Option<Birth>> {
        Ok(None)
    }

    fn random(bytes: &mut [u8]) -> io::Result<()> {
        getrandom::fill(bytes).map_err(io::Error::other)
    }

    pub fn prepare_selection(paths: Arc<Vec<String>>) -> Result<PreparedSelection, AppError> {
        prepare_with(paths, &mut random)
    }

    /// A native path keeps non-Unicode names exact; there is no receipt key.
    pub fn delete_native(path: &Path) -> Result<TrashSuccess, AppError> {
        let mut preparation = Preparation::new(MAX_PLAN_BYTES);
        prepare_item(
            &mut preparation,
            path,
            &mut random,
            &mut birth_of_path,
            &mut native_capture(),
            None,
        )?;
        preparation
            .into_items()
            .pop_front()
            .expect("one prepared item per path")
            .map_err(AppError::Other)?
            .execute(&mut Native)
    }

    /// Observe the whole selection before any effect. Physical duplicates,
    /// ancestor overlap and alias conflicts are rejected by the shared index;
    /// hardlinked leaves stay distinct namespace entries.
    pub fn prepare_with(
        paths: Arc<Vec<String>>,
        random: &mut impl FnMut(&mut [u8]) -> io::Result<()>,
    ) -> Result<PreparedSelection, AppError> {
        prepare_observed(paths, random, MAX_PLAN_BYTES, &mut birth_of_path)
    }

    /// [`prepare_with`] under an explicit budget and birth-time reader, the
    /// seams tests use to pin what a prepared deletion retains and captures.
    pub fn prepare_observed(
        paths: Arc<Vec<String>>,
        random: &mut impl FnMut(&mut [u8]) -> io::Result<()>,
        maximum: usize,
        birth_of: &mut impl FnMut(&Path) -> io::Result<Option<Birth>>,
    ) -> Result<PreparedSelection, AppError> {
        prepare_captured(paths, random, maximum, birth_of, &mut native_capture())
    }

    /// [`prepare_observed`] with an explicit capture policy, the seam tests
    /// use to exercise GVfs in-place removal on an ordinary filesystem.
    pub fn prepare_captured(
        paths: Arc<Vec<String>>,
        random: &mut impl FnMut(&mut [u8]) -> io::Result<()>,
        maximum: usize,
        birth_of: &mut impl FnMut(&Path) -> io::Result<Option<Birth>>,
        capture_of: &mut impl FnMut(&Path) -> Capture,
    ) -> Result<PreparedSelection, AppError> {
        PreparedSelection::prepare(paths, maximum, |preparation, paths| {
            for path in paths {
                prepare_item(
                    preparation,
                    &crate::wire_path::decode(path)?,
                    random,
                    birth_of,
                    capture_of,
                    None,
                )?;
            }
            Ok(())
        })
    }

    /// Native Trash identities use opaque receipt keys and exact native paths,
    /// including non-UTF-8 names. Bind the listing's version before staging.
    pub fn prepare_exact_selection(
        keys: Arc<Vec<String>>,
        entries: &[Result<(PathBuf, EntryVersion), String>],
    ) -> Result<PreparedSelection, AppError> {
        let mut capture_of = native_capture();
        PreparedSelection::prepare(keys, MAX_PLAN_BYTES, |preparation, keys| {
            if keys.len() != entries.len() {
                return Err(AppError::WorkerFailed(
                    "Trash deletion selection is misaligned".into(),
                ));
            }
            for entry in entries {
                match entry {
                    Ok((path, version)) => prepare_item(
                        preparation,
                        path,
                        &mut random,
                        &mut birth_of_path,
                        &mut capture_of,
                        Some(version),
                    )?,
                    Err(error) => preparation.push(Err(AppError::Other(error.clone())))?,
                }
            }
            Ok(())
        })
    }

    fn prepare_item(
        preparation: &mut Preparation<Item>,
        path: &Path,
        random: &mut impl FnMut(&mut [u8]) -> io::Result<()>,
        birth_of: &mut impl FnMut(&Path) -> io::Result<Option<Birth>>,
        capture_of: &mut impl FnMut(&Path) -> Capture,
        expected: Option<&EntryVersion>,
    ) -> Result<(), AppError> {
        // Birth time is read right after the version, before any claim.
        let (source, birth) = preparation.observe_with(path, |physical, version| {
            Ok(match version {
                Some(_) => birth_of(physical)?,
                None => None,
            })
        })?;
        let Some(version) = source.version else {
            return preparation.push(Err(AppError::NotFound(path.display().to_string())));
        };
        if expected.is_some_and(|expected| *expected != version) {
            return preparation.push(Err(AppError::Other(
                "The item in the Trash changed since it was listed; nothing was deleted".into(),
            )));
        }
        let (Some(parent), Some(name)) = (source.path.parent(), source.path.file_name()) else {
            return Err(AppError::InvalidPath(path.display().to_string()));
        };
        let capture = capture_of(&source.path);
        let mut nonce = [0u8; 16];
        random(&mut nonce)?;
        let container: OsString = format!(
            "{CONTAINER_PREFIX}{}",
            nonce
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>()
        )
        .into();
        preparation.claim(
            &resources::capture(&parent.join(&container), Access::Write, Scope::Subtree)?,
            SelectionRole::Exclusive,
        )?;
        preparation.push(Ok(Item {
            parent: parent.to_owned(),
            parent_object: source.parent,
            name: name.to_owned(),
            version,
            birth,
            container,
            capture,
        }))
    }

    impl PreparedSelection {
        /// Consume a refused Trash item so later receipt keys stay aligned.
        pub fn skip_next(&mut self, requested: &str) -> Result<(), AppError> {
            self.run_next(requested, |_| Ok(()))
        }

        pub fn execute_next(&mut self, requested: &str) -> Result<TrashSuccess, AppError> {
            self.execute_next_with(requested, &mut Native)
        }

        pub fn execute_next_with(
            &mut self,
            requested: &str,
            operations: &mut impl Operations,
        ) -> Result<TrashSuccess, AppError> {
            self.run_next(requested, |item| item.execute(operations))
        }
    }

    #[cfg(target_os = "linux")]
    fn open_parent(path: &Path) -> io::Result<Directory> {
        Directory::open_searchable(path)
    }

    #[cfg(not(target_os = "linux"))]
    fn open_parent(path: &Path) -> io::Result<Directory> {
        Directory::open(path)
    }

    /// Fresh staging must be an empty private directory owned by this user.
    fn verify_container(container: &Directory) -> io::Result<()> {
        let metadata = container.metadata()?;
        // SAFETY: geteuid has no preconditions.
        let uid = unsafe { libc::geteuid() };
        if !metadata.is_dir()
            || metadata.uid() != uid
            || metadata.mode() & 0o077 != 0
            || container.entries()?.next().is_some()
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Deletion staging directory is not a fresh private directory",
            ));
        }
        Ok(())
    }

    impl Item {
        fn describe(&self) -> String {
            self.parent.join(&self.name).display().to_string()
        }

        fn residue(&self) -> String {
            self.parent.join(&self.container).display().to_string()
        }

        fn execute(self, operations: &mut impl Operations) -> Result<TrashSuccess, AppError> {
            let parent = open_parent(&self.parent)?;
            if of_file(&parent.file)? != self.parent_object {
                return Err(AppError::Other(format!(
                    "The folder containing {} changed after it was selected; nothing was deleted",
                    self.describe()
                )));
            }
            if version_at(&parent, &self.name)? != self.version {
                return Err(AppError::Other(format!(
                    "{} changed after it was selected; nothing was deleted",
                    self.describe()
                )));
            }
            if self.capture == Capture::InPlace {
                return self.remove_in_place(&parent, operations);
            }
            match operations.make_directory(&parent, &self.container) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                    return Err(AppError::AlreadyExists(format!(
                        "Deletion staging name {} is occupied; nothing was deleted",
                        self.residue()
                    )));
                }
                // mkdirat failed: nothing was created.
                Err(error) => return Err(error.into()),
            }
            // Created but unverifiable staging is reported, never removed: its
            // name alone does not prove the directory is still ours.
            let unverified = |error: io::Error| {
                Err(AppError::MutationUncertain(format!(
                    "Could not delete {}: its staging folder {} was created but could not be verified: {error}; nothing was deleted",
                    self.describe(),
                    self.residue()
                )))
            };
            let container = match parent.open_existing(&self.container) {
                Ok(container) => container,
                Err(error) => return unverified(error),
            };
            let staged = match container.metadata() {
                Ok(metadata) => (metadata.dev(), metadata.ino()),
                Err(error) => return unverified(error),
            };
            if let Err(error) = verify_container(&container) {
                drop(container);
                return self.discard_container(&parent, Some(staged), operations, error.into());
            }
            let payload = OsStr::new(PAYLOAD);
            if let Err(error) = operations.rename(&parent, &self.name, &container, payload) {
                drop(container);
                return self.discard_container(&parent, Some(staged), operations, error.into());
            }
            // Captured: from here the selected name may hold a newcomer.
            let captured = version_at(&container, payload).and_then(|version| {
                let birth = match self.birth {
                    Some(_) => birth_at(&container, payload)?,
                    None => None,
                };
                Ok(version == self.version && birth == self.birth)
            });
            match captured {
                Ok(true) => {}
                Ok(false) => {
                    return self.restore(
                        &parent,
                        container,
                        staged,
                        operations,
                        false,
                        format!(
                            "{} was replaced before it could be deleted; nothing was deleted",
                            self.describe()
                        ),
                    );
                }
                Err(error) => {
                    return Err(AppError::MutationUncertain(format!(
                        "{} was moved to {} for deletion, but its identity could not be verified: {error}",
                        self.describe(),
                        self.residue()
                    )));
                }
            }
            let mut captured = Captured {
                operations,
                object: self.version.object,
            };
            // The depth limit bounds the walk; a payload's width is its own.
            let mut unbounded = usize::MAX;
            if let Err(partial) =
                tree_removal::remove(&container, payload, REMOVAL, &mut unbounded, &mut captured)
            {
                return self.restore(
                    &parent,
                    container,
                    staged,
                    operations,
                    partial.removed,
                    format!("Could not delete {}: {}", self.describe(), partial.error),
                );
            }
            drop(container);
            log::info!(
                "Permanently deleted entry (is_dir={})",
                self.version.directory
            );
            let warning = self
                .remove_container(&parent, Some(staged), operations)
                .err()
                .map(|error| {
                    format!(
                        "Deleted, but its empty staging folder {} could not be removed: {error}",
                        self.residue()
                    )
                });
            Ok(TrashSuccess {
                warning,
                ..TrashSuccess::default()
            })
        }

        /// Remove the verified entry at its selected name. The version was
        /// just checked; birth time (where reported) and the walk's depth-1
        /// object admission bind removal to the selected object.
        fn remove_in_place(
            &self,
            parent: &Directory,
            operations: &mut impl Operations,
        ) -> Result<TrashSuccess, AppError> {
            if self.birth.is_some() && birth_at(parent, &self.name)? != self.birth {
                return Err(AppError::Other(format!(
                    "{} was replaced before it could be deleted; nothing was deleted",
                    self.describe()
                )));
            }
            let mut captured = Captured {
                operations,
                object: self.version.object,
            };
            let mut unbounded = usize::MAX;
            if let Err(partial) =
                tree_removal::remove(parent, &self.name, REMOVAL, &mut unbounded, &mut captured)
            {
                return Err(if partial.removed {
                    AppError::MutationUncertain(format!(
                        "Could not delete {}: {}; it was partially deleted and what remains is still there",
                        self.describe(),
                        partial.error
                    ))
                } else {
                    AppError::Other(format!(
                        "Could not delete {}: {}; nothing was deleted",
                        self.describe(),
                        partial.error
                    ))
                });
            }
            log::info!(
                "Permanently deleted entry in place (is_dir={})",
                self.version.directory
            );
            Ok(TrashSuccess::default())
        }

        /// Remove staging that never held the payload; failure to do so is
        /// owned residue and cannot be reported as a clean no-effect failure.
        fn discard_container(
            &self,
            parent: &Directory,
            staged: Option<(u64, u64)>,
            operations: &mut impl Operations,
            error: AppError,
        ) -> Result<TrashSuccess, AppError> {
            match self.remove_container(parent, staged, operations) {
                Ok(()) => Err(error),
                Err(cleanup) => Err(AppError::MutationUncertain(format!(
                    "Could not delete {}: {error}; its empty staging folder {} remains: {cleanup}",
                    self.describe(),
                    self.residue()
                ))),
            }
        }

        /// Return a captured payload (or whatever remains of it) to its name
        /// with a no-replace rename. A clean outcome requires that nothing was
        /// unlinked and the staging directory was removed.
        fn restore(
            &self,
            parent: &Directory,
            container: Directory,
            staged: (u64, u64),
            operations: &mut impl Operations,
            removed: bool,
            failure: String,
        ) -> Result<TrashSuccess, AppError> {
            let payload = OsStr::new(PAYLOAD);
            let restored = match container.entry_exists(payload) {
                Ok(true) => operations.rename(&container, payload, parent, &self.name),
                Ok(false) => Ok(()),
                Err(error) => Err(error),
            };
            drop(container);
            if let Err(error) = restored {
                return Err(AppError::MutationUncertain(format!(
                    "{failure}; the captured item was kept at {} because it could not be returned to {}: {error}",
                    self.residue_payload(),
                    self.describe()
                )));
            }
            if let Err(cleanup) = self.remove_container(parent, Some(staged), operations) {
                return Err(AppError::MutationUncertain(format!(
                    "{failure}; the item was returned to {}, but its staging folder {} remains: {cleanup}",
                    self.describe(),
                    self.residue()
                )));
            }
            if removed {
                return Err(AppError::MutationUncertain(format!(
                    "{failure}; it was partially deleted and what remains is at {}",
                    self.describe()
                )));
            }
            Err(AppError::Other(failure))
        }

        /// Remove the staging name only while it still names the directory
        /// this deletion created; a renamed-and-replaced staging name is not ours.
        fn remove_container(
            &self,
            parent: &Directory,
            staged: Option<(u64, u64)>,
            operations: &mut impl Operations,
        ) -> io::Result<()> {
            if let Some(expected) = staged {
                let stat = parent.stat(&self.container)?;
                #[allow(clippy::unnecessary_cast)] // Darwin dev_t/ino_t differ from Linux.
                if (stat.st_dev as u64, stat.st_ino as u64) != expected {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "the staging name no longer refers to the staging folder",
                    ));
                }
            }
            operations.unlink(parent, &self.container, true)
        }

        fn residue_payload(&self) -> String {
            self.parent
                .join(&self.container)
                .join(PAYLOAD)
                .display()
                .to_string()
        }
    }
}

#[cfg(all(test, unix))]
#[path = "../../test_support/permanent_delete.rs"]
mod tests;
