use super::*;
use crate::files::copy_state::COPY_BUFFER_BYTES;
use std::{
    ffi::{CString, OsStr},
    fs,
    os::unix::{ffi::OsStrExt, fs::PermissionsExt},
    path::{Path, PathBuf},
};

#[derive(Default)]
struct TestProgress<'a> {
    bytes: u64,
    files: Vec<PathBuf>,
    cancel_before_effect: bool,
    fail_after_first_advance: bool,
    after_first_advance: Option<Box<dyn FnMut() + Send + 'a>>,
    /// The first files take a while each, so that every thread gets to run
    /// however busy the machine is.
    slow_start: bool,
}

impl CopyProgress for TestProgress<'_> {
    fn check_cancelled(&mut self) -> Result<(), AppError> {
        if self.cancel_before_effect {
            return Err(AppError::Other("copy cancelled".into()));
        }
        Ok(())
    }

    fn advance(&mut self, bytes: u64, current_file: &Path) -> Result<(), AppError> {
        self.bytes += bytes;
        self.files.push(current_file.to_path_buf());
        if self.slow_start && self.files.len() < 200 {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        if self.files.len() == 1 {
            if let Some(callback) = self.after_first_advance.as_mut() {
                callback();
            }
            if self.fail_after_first_advance {
                return Err(AppError::Other("copy cancelled".into()));
            }
        }
        Ok(())
    }
}

fn parents(root: &Path) -> (Directory, Directory) {
    fs::create_dir(root.join("source-parent")).unwrap();
    fs::create_dir(root.join("target-parent")).unwrap();
    (
        Directory::open(&root.join("source-parent")).unwrap(),
        Directory::open(&root.join("target-parent")).unwrap(),
    )
}

#[test]
fn regular_file_copy_preserves_bytes_mode_and_reports_the_observed_target() {
    let temporary = tempfile::tempdir().unwrap();
    let (source_parent, target_parent) = parents(temporary.path());
    let source_path = temporary.path().join("source-parent/source");
    let target_path = temporary.path().join("target-parent/target");
    let bytes = vec![0x5a; COPY_BUFFER_BYTES + 17];
    fs::write(&source_path, &bytes).unwrap();
    fs::set_permissions(&source_path, fs::Permissions::from_mode(0o751)).unwrap();
    let expected = version_at(&source_parent, OsStr::new("source")).unwrap();
    let mut progress = TestProgress::default();

    let outcome = copy_entry(
        &source_parent,
        OsStr::new("source"),
        &target_parent,
        OsStr::new("target"),
        &source_path,
        &expected,
        &mut progress,
    )
    .unwrap();

    assert_eq!(fs::read(&target_path).unwrap(), bytes);
    assert_eq!(
        fs::metadata(&target_path).unwrap().permissions().mode() & 0o7777,
        0o751
    );
    assert_eq!(
        outcome.version,
        version_at(&target_parent, OsStr::new("target")).unwrap()
    );
    assert_eq!(outcome.final_mode, None);
    assert_eq!(progress.bytes, (COPY_BUFFER_BYTES + 17) as u64);
    assert!(progress.files.iter().all(|path| path == &source_path));
}

#[test]
fn directory_copy_preserves_nested_modes_and_literal_dangling_and_cycle_links() {
    let temporary = tempfile::tempdir().unwrap();
    let (source_parent, target_parent) = parents(temporary.path());
    let source = temporary.path().join("source-parent/tree");
    fs::create_dir(&source).unwrap();
    fs::create_dir(source.join("nested")).unwrap();
    fs::write(source.join("nested/file"), b"nested bytes").unwrap();
    fs::set_permissions(
        source.join("nested/file"),
        fs::Permissions::from_mode(0o640),
    )
    .unwrap();
    std::os::unix::fs::symlink("missing-target", source.join("dangling")).unwrap();
    std::os::unix::fs::symlink(".", source.join("cycle")).unwrap();
    fs::set_permissions(source.join("nested"), fs::Permissions::from_mode(0o511)).unwrap();
    fs::set_permissions(&source, fs::Permissions::from_mode(0o500)).unwrap();
    let expected = version_at(&source_parent, OsStr::new("tree")).unwrap();
    let mut progress = TestProgress::default();

    let outcome = copy_entry(
        &source_parent,
        OsStr::new("tree"),
        &target_parent,
        OsStr::new("tree-copy"),
        &source,
        &expected,
        &mut progress,
    )
    .unwrap();
    let target = temporary.path().join("target-parent/tree-copy");

    assert_eq!(
        fs::read(target.join("nested/file")).unwrap(),
        b"nested bytes"
    );
    assert_eq!(
        fs::metadata(target.join("nested/file"))
            .unwrap()
            .permissions()
            .mode()
            & 0o7777,
        0o640
    );
    assert_eq!(
        fs::metadata(target.join("nested"))
            .unwrap()
            .permissions()
            .mode()
            & 0o7777,
        0o511
    );
    assert!(fs::symlink_metadata(target.join("dangling"))
        .unwrap()
        .file_type()
        .is_symlink());
    assert_eq!(
        fs::read_link(target.join("dangling")).unwrap(),
        Path::new("missing-target")
    );
    assert_eq!(fs::read_link(target.join("cycle")).unwrap(), Path::new("."));
    assert_eq!(
        fs::metadata(&target).unwrap().permissions().mode() & 0o7777,
        0o700
    );
    assert_eq!(outcome.final_mode, Some(0o500));
    assert_eq!(
        outcome.version,
        version_at(&target_parent, OsStr::new("tree-copy")).unwrap()
    );
}

#[test]
fn cancellation_before_the_first_effect_leaves_the_target_absent() {
    let temporary = tempfile::tempdir().unwrap();
    let (source_parent, target_parent) = parents(temporary.path());
    let source = temporary.path().join("source-parent/source");
    fs::write(&source, b"source remains").unwrap();
    let expected = version_at(&source_parent, OsStr::new("source")).unwrap();
    let mut progress = TestProgress {
        cancel_before_effect: true,
        ..TestProgress::default()
    };

    assert!(copy_entry(
        &source_parent,
        OsStr::new("source"),
        &target_parent,
        OsStr::new("target"),
        &source,
        &expected,
        &mut progress,
    )
    .is_err());
    assert_eq!(fs::read(&source).unwrap(), b"source remains");
    assert!(!temporary.path().join("target-parent/target").exists());
}

#[test]
fn mid_copy_cancellation_retains_the_partial_private_output() {
    let temporary = tempfile::tempdir().unwrap();
    let (source_parent, target_parent) = parents(temporary.path());
    let source = temporary.path().join("source-parent/source");
    let bytes = vec![0x39; COPY_BUFFER_BYTES * 2 + 9];
    fs::write(&source, &bytes).unwrap();
    let expected = version_at(&source_parent, OsStr::new("source")).unwrap();
    let mut progress = TestProgress {
        fail_after_first_advance: true,
        ..TestProgress::default()
    };

    assert!(copy_entry(
        &source_parent,
        OsStr::new("source"),
        &target_parent,
        OsStr::new("target"),
        &source,
        &expected,
        &mut progress,
    )
    .is_err());
    assert_eq!(fs::read(&source).unwrap(), bytes);
    assert_eq!(
        fs::read(temporary.path().join("target-parent/target")).unwrap(),
        &bytes[..COPY_BUFFER_BYTES]
    );
}

#[test]
fn source_growth_during_copy_is_rejected_and_partial_output_is_retained() {
    let temporary = tempfile::tempdir().unwrap();
    let (source_parent, target_parent) = parents(temporary.path());
    let source = temporary.path().join("source-parent/source");
    let original = vec![0x61; COPY_BUFFER_BYTES + 7];
    fs::write(&source, &original).unwrap();
    let expected = version_at(&source_parent, OsStr::new("source")).unwrap();
    let mutate = source.clone();
    let mut progress = TestProgress {
        after_first_advance: Some(Box::new(move || {
            use std::io::Write as _;
            fs::OpenOptions::new()
                .append(true)
                .open(&mutate)
                .unwrap()
                .write_all(b"growth")
                .unwrap();
        })),
        ..TestProgress::default()
    };

    assert!(copy_entry(
        &source_parent,
        OsStr::new("source"),
        &target_parent,
        OsStr::new("target"),
        &source,
        &expected,
        &mut progress,
    )
    .is_err());
    assert_eq!(
        fs::metadata(&source).unwrap().len(),
        original.len() as u64 + 6
    );
    assert_eq!(
        fs::read(temporary.path().join("target-parent/target")).unwrap(),
        original
    );
}

#[test]
fn source_name_replacement_is_rejected_without_redirecting_the_open_reader() {
    let temporary = tempfile::tempdir().unwrap();
    let (source_parent, target_parent) = parents(temporary.path());
    let source = temporary.path().join("source-parent/source");
    let held = temporary.path().join("source-parent/held");
    let original = vec![0x62; COPY_BUFFER_BYTES + 3];
    fs::write(&source, &original).unwrap();
    let expected = version_at(&source_parent, OsStr::new("source")).unwrap();
    let replace_source = source.clone();
    let replace_held = held.clone();
    let mut progress = TestProgress {
        after_first_advance: Some(Box::new(move || {
            fs::rename(&replace_source, &replace_held).unwrap();
            fs::write(&replace_source, b"replacement").unwrap();
        })),
        ..TestProgress::default()
    };

    assert!(copy_entry(
        &source_parent,
        OsStr::new("source"),
        &target_parent,
        OsStr::new("target"),
        &source,
        &expected,
        &mut progress,
    )
    .is_err());
    assert_eq!(fs::read(&source).unwrap(), b"replacement");
    assert_eq!(fs::read(&held).unwrap(), original);
    assert_eq!(
        fs::read(temporary.path().join("target-parent/target")).unwrap(),
        original
    );
}

#[test]
fn target_name_replacement_is_not_adopted_as_the_copy_result() {
    let temporary = tempfile::tempdir().unwrap();
    let (source_parent, target_parent) = parents(temporary.path());
    let source = temporary.path().join("source-parent/source");
    let target = temporary.path().join("target-parent/target");
    let displaced = temporary.path().join("target-parent/displaced");
    let original = vec![0x63; COPY_BUFFER_BYTES + 3];
    fs::write(&source, &original).unwrap();
    let expected = version_at(&source_parent, OsStr::new("source")).unwrap();
    let replace_target = target.clone();
    let replace_displaced = displaced.clone();
    let mut progress = TestProgress {
        after_first_advance: Some(Box::new(move || {
            fs::rename(&replace_target, &replace_displaced).unwrap();
            fs::write(&replace_target, b"racer").unwrap();
        })),
        ..TestProgress::default()
    };

    assert!(copy_entry(
        &source_parent,
        OsStr::new("source"),
        &target_parent,
        OsStr::new("target"),
        &source,
        &expected,
        &mut progress,
    )
    .is_err());
    assert_eq!(fs::read(&target).unwrap(), b"racer");
    assert_eq!(fs::read(&displaced).unwrap(), original);
}

#[test]
fn symlink_replacement_during_progress_is_rejected_after_preserving_both_links() {
    let temporary = tempfile::tempdir().unwrap();
    let (source_parent, target_parent) = parents(temporary.path());
    let source = temporary.path().join("source-parent/source");
    let target = temporary.path().join("target-parent/target");
    let displaced = temporary.path().join("target-parent/displaced");
    std::os::unix::fs::symlink("literal-source", &source).unwrap();
    let expected = version_at(&source_parent, OsStr::new("source")).unwrap();
    let replace_target = target.clone();
    let replace_displaced = displaced.clone();
    let mut progress = TestProgress {
        after_first_advance: Some(Box::new(move || {
            fs::rename(&replace_target, &replace_displaced).unwrap();
            std::os::unix::fs::symlink("racer", &replace_target).unwrap();
        })),
        ..TestProgress::default()
    };

    assert!(copy_entry(
        &source_parent,
        OsStr::new("source"),
        &target_parent,
        OsStr::new("target"),
        &source,
        &expected,
        &mut progress,
    )
    .is_err());
    assert_eq!(fs::read_link(&target).unwrap(), Path::new("racer"));
    assert_eq!(
        fs::read_link(&displaced).unwrap(),
        Path::new("literal-source")
    );
}

#[test]
fn special_source_is_rejected_before_creating_a_target() {
    let temporary = tempfile::tempdir().unwrap();
    let (source_parent, target_parent) = parents(temporary.path());
    let source = temporary.path().join("source-parent/fifo");
    let native = CString::new(source.as_os_str().as_bytes()).unwrap();
    // SAFETY: the absolute path is terminated and points into this test's directory.
    assert_eq!(unsafe { libc::mkfifo(native.as_ptr(), 0o600) }, 0);
    let expected = version_at(&source_parent, OsStr::new("fifo")).unwrap();
    let mut progress = TestProgress::default();

    assert!(matches!(
        copy_entry(
            &source_parent,
            OsStr::new("fifo"),
            &target_parent,
            OsStr::new("target"),
            &source,
            &expected,
            &mut progress,
        ),
        Err(AppError::InvalidPath(_))
    ));
    assert!(source.exists());
    assert!(!temporary.path().join("target-parent/target").exists());
}

#[test]
fn occupied_target_is_preserved() {
    let temporary = tempfile::tempdir().unwrap();
    let (source_parent, target_parent) = parents(temporary.path());
    let source = temporary.path().join("source-parent/source");
    let target = temporary.path().join("target-parent/target");
    fs::write(&source, b"source").unwrap();
    fs::write(&target, b"occupied").unwrap();
    let expected = version_at(&source_parent, OsStr::new("source")).unwrap();
    let mut progress = TestProgress::default();

    assert!(copy_entry(
        &source_parent,
        OsStr::new("source"),
        &target_parent,
        OsStr::new("target"),
        &source,
        &expected,
        &mut progress,
    )
    .is_err());
    assert_eq!(fs::read(&source).unwrap(), b"source");
    assert_eq!(fs::read(&target).unwrap(), b"occupied");
}

#[test]
fn excessive_directory_depth_is_bounded_and_retains_created_private_ancestors() {
    let temporary = tempfile::tempdir().unwrap();
    let (source_parent, target_parent) = parents(temporary.path());
    let source = temporary.path().join("source-parent/tree");
    fs::create_dir(&source).unwrap();
    let mut leaf = source.clone();
    for _ in 0..MAX_DEPTH {
        leaf.push("d");
        fs::create_dir(&leaf).unwrap();
    }
    let expected = version_at(&source_parent, OsStr::new("tree")).unwrap();
    let mut progress = TestProgress::default();

    assert!(matches!(
        copy_entry(
            &source_parent,
            OsStr::new("tree"),
            &target_parent,
            OsStr::new("target"),
            &source,
            &expected,
            &mut progress,
        ),
        Err(AppError::InvalidPath(_))
    ));
    assert!(source.exists());
    assert!(temporary.path().join("target-parent/target").is_dir());
}

/// gvfsd-fuse answers every chmod with ENOTSUP when its backend (Google Drive,
/// #1507) has no `unix::mode`; Linux reports the same code as EOPNOTSUPP.
fn mode_unsupported(_: &fs::File, _: u32) -> std::io::Result<()> {
    Err(std::io::Error::from_raw_os_error(libc::EOPNOTSUPP))
}

fn mode_denied(_: &fs::File, _: u32) -> std::io::Result<()> {
    Err(std::io::Error::from_raw_os_error(libc::EPERM))
}

#[test]
fn filesystem_without_settable_modes_still_receives_the_copied_tree() {
    let temporary = tempfile::tempdir().unwrap();
    let (source_parent, target_parent) = parents(temporary.path());
    let source = temporary.path().join("source-parent/tree");
    fs::create_dir(&source).unwrap();
    fs::create_dir(source.join("nested")).unwrap();
    fs::write(source.join("nested/file"), b"drive bytes").unwrap();
    fs::set_permissions(
        source.join("nested/file"),
        fs::Permissions::from_mode(0o644),
    )
    .unwrap();
    let expected = version_at(&source_parent, OsStr::new("tree")).unwrap();
    let mut progress = TestProgress::default();

    let outcome = copy_with(
        Source {
            parent: &source_parent,
            name: OsStr::new("tree"),
            display_path: &source,
            expected: &expected,
        },
        Target {
            parent: &target_parent,
            name: OsStr::new("tree-copy"),
        },
        &mut progress,
        false,
        None,
        mode_unsupported,
    )
    .unwrap();
    let target = temporary.path().join("target-parent/tree-copy");

    assert_eq!(
        fs::read(target.join("nested/file")).unwrap(),
        b"drive bytes"
    );
    // The destination keeps its own creation mode; the observed version is
    // taken after the refused change, so it describes the real payload.
    assert_eq!(
        fs::metadata(target.join("nested/file"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    assert_eq!(
        outcome.version,
        version_at(&target_parent, OsStr::new("tree-copy")).unwrap()
    );
    assert_eq!(progress.bytes, b"drive bytes".len() as u64);
}

#[test]
fn a_refused_mode_change_on_a_permission_model_still_fails_the_copy() {
    let temporary = tempfile::tempdir().unwrap();
    let (source_parent, target_parent) = parents(temporary.path());
    let source_path = temporary.path().join("source-parent/source");
    fs::write(&source_path, b"bytes").unwrap();
    let expected = version_at(&source_parent, OsStr::new("source")).unwrap();

    let error = copy_with(
        Source {
            parent: &source_parent,
            name: OsStr::new("source"),
            display_path: &source_path,
            expected: &expected,
        },
        Target {
            parent: &target_parent,
            name: OsStr::new("target"),
        },
        &mut TestProgress::default(),
        false,
        None,
        mode_denied,
    )
    .unwrap_err();

    assert!(
        error.to_string().contains("Operation not permitted"),
        "{error}"
    );
    // Partial private output remains evidence for the staging owner.
    assert!(temporary.path().join("target-parent/target").exists());
}

#[test]
fn only_unsupported_mode_errors_are_tolerated() {
    let path = Path::new("payload");
    for code in [libc::ENOTSUP, libc::EOPNOTSUPP] {
        apply_copied_mode(Err(std::io::Error::from_raw_os_error(code)), path).unwrap();
    }
    for code in [
        libc::EPERM,
        libc::EACCES,
        libc::EROFS,
        libc::EIO,
        libc::ENOSYS,
    ] {
        assert_eq!(
            apply_copied_mode(Err(std::io::Error::from_raw_os_error(code)), path)
                .unwrap_err()
                .raw_os_error(),
            Some(code)
        );
    }
}

/// A folder with 12 folders of 3 folders of 10 files, each its own bytes.
fn forest(at: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for outer in 0..12 {
        for inner in 0..3 {
            let folder = PathBuf::from(format!("{outer}/{inner}"));
            fs::create_dir_all(at.join(&folder)).unwrap();
            for file in 0..10 {
                let file = folder.join(format!("file-{file}"));
                fs::write(at.join(&file), file.to_str().unwrap()).unwrap();
                files.push(file);
            }
        }
    }
    files
}

fn copy_on_threads(
    parents: &(Directory, Directory),
    source: &Path,
    progress: &mut TestProgress<'_>,
) -> Result<CopyOutcome, AppError> {
    let expected = version_at(&parents.0, OsStr::new("tree")).unwrap();
    copy_with(
        Source {
            parent: &parents.0,
            name: OsStr::new("tree"),
            display_path: source,
            expected: &expected,
        },
        Target {
            parent: &parents.1,
            name: OsStr::new("copy"),
        },
        progress,
        false,
        Some(FanOut::for_tests()),
        set_native_mode,
    )
}

#[test]
fn a_copy_on_several_threads_is_the_same_tree_and_the_same_progress() {
    let temporary = tempfile::tempdir().unwrap();
    let parents = parents(temporary.path());
    let source = temporary.path().join("source-parent/tree");
    let files = forest(&source);
    fs::write(source.join("large"), vec![7; COPY_BUFFER_BYTES * 2 + 3]).unwrap();
    fs::set_permissions(source.join("3/1"), fs::Permissions::from_mode(0o500)).unwrap();
    fs::set_permissions(source.join("4/1/file-2"), fs::Permissions::from_mode(0o741)).unwrap();
    std::os::unix::fs::symlink("missing", source.join("5/link")).unwrap();
    let mut progress = TestProgress::default();

    let outcome = copy_on_threads(&parents, &source, &mut progress).unwrap();

    let copy = temporary.path().join("target-parent/copy");
    for file in &files {
        assert_eq!(
            fs::read_to_string(copy.join(file)).unwrap(),
            file.to_str().unwrap()
        );
    }
    assert_eq!(
        fs::read(copy.join("large")).unwrap(),
        fs::read(source.join("large")).unwrap()
    );
    let mode = |path: &str| fs::metadata(copy.join(path)).unwrap().permissions().mode() & 0o7777;
    assert_eq!((mode("3/1"), mode("4/1/file-2")), (0o500, 0o741));
    assert_eq!(
        fs::read_link(copy.join("5/link")).unwrap(),
        Path::new("missing")
    );
    assert_eq!(
        outcome.version,
        version_at(&parents.1, OsStr::new("copy")).unwrap()
    );
    let bytes: usize = files.iter().map(|f| f.to_str().unwrap().len()).sum();
    assert_eq!(
        progress.bytes as usize,
        bytes + COPY_BUFFER_BYTES * 2 + 3 + "missing".len()
    );
    // So the fixture can be removed.
    for tree in [&source, &copy] {
        fs::set_permissions(tree.join("3/1"), fs::Permissions::from_mode(0o700)).unwrap();
    }
}

/// Folders many levels deep, side by side, keep the open files of a threaded
/// copy near what one thread needs: the whole app shares a limit of 1,024.
#[cfg(target_os = "linux")]
#[test]
fn deep_folders_side_by_side_do_not_run_out_of_open_files() {
    let temporary = tempfile::tempdir().unwrap();
    let parents = parents(temporary.path());
    let source = temporary.path().join("source-parent/tree");
    let chain: PathBuf = std::iter::repeat_n("d", 200).collect();
    for branch in 0..16 {
        let bottom = source.join(branch.to_string()).join(&chain);
        fs::create_dir_all(&bottom).unwrap();
        for file in 0..20 {
            fs::write(bottom.join(format!("file-{file}")), b"x").unwrap();
        }
    }
    // Only this copy's: other tests may run in this process.
    let open_now = || {
        let open = fs::read_dir("/proc/self/fd").unwrap().flatten();
        open.filter_map(|fd| fs::read_link(fd.path()).ok())
            .filter(|file| file.starts_with(temporary.path()))
            .count()
    };
    let copying = std::sync::atomic::AtomicBool::new(true);

    let most = std::thread::scope(|scope| {
        let most = scope.spawn(|| {
            let mut most = 0;
            while copying.load(std::sync::atomic::Ordering::Relaxed) {
                most = most.max(open_now());
            }
            most
        });
        let copied = copy_on_threads(&parents, &source, &mut TestProgress::default());
        copying.store(false, std::sync::atomic::Ordering::Relaxed);
        copied.unwrap();
        most.join().unwrap()
    });

    assert!(most < 800, "{most} files were open");
}

#[test]
fn cancelling_a_copy_on_several_threads_ends_it() {
    let temporary = tempfile::tempdir().unwrap();
    let parents = parents(temporary.path());
    let source = temporary.path().join("source-parent/tree");
    let files = forest(&source);
    let mut progress = TestProgress {
        fail_after_first_advance: true,
        ..Default::default()
    };

    let error = copy_on_threads(&parents, &source, &mut progress).unwrap_err();

    assert!(error.to_string().contains("copy cancelled"), "{error}");
    assert!(
        progress.files.len() < files.len() / 2,
        "{} of {} files were copied",
        progress.files.len(),
        files.len()
    );
}

/// One of the folders the threads are in has files that cannot be read: the
/// error must not wait for the others (#2444).
#[test]
fn a_file_that_fails_ends_the_copy_of_the_folders_beside_it() {
    let temporary = tempfile::tempdir().unwrap();
    let parents = parents(temporary.path());
    let source = temporary.path().join("source-parent/tree");
    for folder in 0..4 {
        let big = source.join(folder.to_string());
        fs::create_dir_all(&big).unwrap();
        for file in 0..2000 {
            let path = big.join(file.to_string());
            fs::write(&path, "x").unwrap();
            if folder == 0 && file % 10 == 0 {
                fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
            }
        }
    }
    if fs::File::open(source.join("0/0")).is_ok() {
        return; // root reads everything
    }
    let mut progress = TestProgress {
        slow_start: true,
        ..Default::default()
    };

    let error = copy_on_threads(&parents, &source, &mut progress).unwrap_err();

    assert!(matches!(error, AppError::PermissionDenied(_)), "{error:?}");
    let copied = progress.files.len();
    assert!(copied < 1500, "{copied} files were copied");
}

/// A file written to while the folder is copied fails the copy, whichever
/// thread had it.
#[test]
fn a_copy_on_several_threads_refuses_a_source_that_changes() {
    let temporary = tempfile::tempdir().unwrap();
    let parents = parents(temporary.path());
    let source = temporary.path().join("source-parent/tree");
    let files = forest(&source);
    let mut progress = TestProgress {
        after_first_advance: Some(Box::new(|| {
            for file in &files {
                fs::write(source.join(file), "changed to something longer").unwrap();
                fs::write(source.join(file).with_extension("new"), "new").unwrap();
            }
        })),
        ..Default::default()
    };

    let error = copy_on_threads(&parents, &source, &mut progress).unwrap_err();

    // Which check meets the change first depends on the thread.
    let error = error.to_string();
    assert!(error.contains("Copy source"), "{error}");
}
