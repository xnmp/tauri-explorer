use super::*;
use std::fs;

#[cfg(unix)]
#[test]
fn publishing_a_read_only_directory_preserves_its_contents_and_final_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let parent = tempfile::tempdir().unwrap();
    let target = parent.path().join("read-only-copy");
    let mut payload_path = None;
    let staged = StagedEntry::prepare(parent.path(), |payload| {
        fs::create_dir(payload)?;
        fs::write(payload.join("content"), "keep")?;
        fs::set_permissions(payload, fs::Permissions::from_mode(0o555))?;
        payload_path = Some(payload.to_owned());
        Ok(())
    })
    .unwrap();

    let result = staged.publish(&target);
    let contents = fs::read_to_string(target.join("content"));
    let mode = fs::metadata(&target).map(|metadata| metadata.permissions().mode() & 0o777);
    // Make only this fixture's copied directories removable even on the
    // failing-before path, where publication leaves retained staging behind.
    for directory in [payload_path.unwrap(), target.clone()] {
        if directory.exists() {
            fs::set_permissions(directory, fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    assert!(
        result.is_ok(),
        "read-only directory publication failed: {result:?}"
    );
    assert_eq!(contents.unwrap(), "keep");
    assert_eq!(mode.unwrap(), 0o555);
    assert_eq!(fs::read_dir(parent.path()).unwrap().count(), 1);
}

#[cfg(unix)]
#[test]
fn unpublished_contents_are_private_to_the_current_user() {
    use std::os::unix::fs::PermissionsExt;
    let parent = tempfile::tempdir().unwrap();
    let staged = StagedEntry::prepare(parent.path(), |payload| {
        let permissions = fs::metadata(payload.parent().unwrap())?.permissions();
        assert_eq!(permissions.mode() & 0o077, 0);
        fs::write(payload, "private")?;
        Ok(())
    })
    .unwrap();
    drop(staged);
    assert_eq!(fs::read_dir(parent.path()).unwrap().count(), 0);
}

#[test]
fn a_partial_write_is_never_published_and_only_its_staging_is_removed() {
    let parent = tempfile::tempdir().unwrap();
    let unrelated = parent.path().join("unrelated");
    fs::write(&unrelated, "keep").unwrap();
    let target = parent.path().join("new.txt");
    let result = StagedEntry::prepare(parent.path(), |payload| {
        fs::write(payload, "partial")?;
        assert!(!target.exists());
        Err(AppError::Other("injected write failure".into()))
    });
    assert!(matches!(result, Err(AppError::Other(message)) if message == "injected write failure"));
    assert!(!target.exists());
    assert_eq!(fs::read_to_string(&unrelated).unwrap(), "keep");
    assert_eq!(fs::read_dir(parent.path()).unwrap().count(), 1);
}

#[test]
fn complete_payload_appears_only_at_publication() {
    let parent = tempfile::tempdir().unwrap();
    let target = parent.path().join("new.txt");
    let staged = StagedEntry::prepare(parent.path(), |payload| {
        fs::write(payload, "complete")?;
        Ok(())
    })
    .unwrap();
    assert!(!target.exists());
    staged.publish(&target).unwrap();
    assert_eq!(fs::read_to_string(&target).unwrap(), "complete");
    assert_eq!(fs::read_dir(parent.path()).unwrap().count(), 1);
}

#[test]
fn racing_creation_survives_failed_publication() {
    let parent = tempfile::tempdir().unwrap();
    let target = parent.path().join("new.txt");
    let staged = StagedEntry::prepare(parent.path(), |payload| {
        fs::write(payload, "ours")?;
        Ok(())
    })
    .unwrap();
    fs::write(&target, "theirs").unwrap();
    assert!(matches!(
        staged.publish(&target),
        Err(AppError::AlreadyExists(_))
    ));
    assert_eq!(fs::read_to_string(&target).unwrap(), "theirs");
    assert_eq!(fs::read_dir(parent.path()).unwrap().count(), 1);
}

#[test]
fn racing_empty_directory_is_not_replaced() {
    let parent = tempfile::tempdir().unwrap();
    let target = parent.path().join("directory");
    let staged = StagedEntry::prepare(parent.path(), |payload| {
        fs::create_dir(payload)?;
        fs::write(payload.join("ours"), "content")?;
        Ok(())
    })
    .unwrap();
    fs::create_dir(&target).unwrap();
    assert!(staged.publish(&target).is_err());
    assert_eq!(fs::read_dir(&target).unwrap().count(), 0);
    assert_eq!(fs::read_dir(parent.path()).unwrap().count(), 1);
}

#[cfg(unix)]
#[test]
fn racing_broken_symlink_survives_publication() {
    let parent = tempfile::tempdir().unwrap();
    let target = parent.path().join("new.txt");
    let staged = StagedEntry::prepare(parent.path(), |payload| {
        fs::write(payload, "ours")?;
        Ok(())
    })
    .unwrap();
    std::os::unix::fs::symlink("missing", &target).unwrap();
    assert!(staged.publish(&target).is_err());
    assert_eq!(fs::read_link(&target).unwrap(), Path::new("missing"));
    assert_eq!(fs::read_dir(parent.path()).unwrap().count(), 1);
}

#[test]
fn concurrent_publishers_have_one_winner_and_preserve_its_bytes() {
    let parent = tempfile::tempdir().unwrap();
    let target = parent.path().join("winner.txt");
    let ready = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        let publish = |contents| {
            let staged = StagedEntry::prepare(parent.path(), |payload| {
                fs::write(payload, contents)?;
                Ok(())
            })
            .unwrap();
            ready.wait();
            staged.publish(&target)
        };
        let first = scope.spawn(move || publish("first"));
        let second = scope.spawn(move || publish("second"));
        let first = first.join().unwrap();
        let second = second.join().unwrap();
        assert_ne!(first.is_ok(), second.is_ok());
        let expected = if first.is_ok() { "first" } else { "second" };
        assert_eq!(fs::read_to_string(&target).unwrap(), expected);
    });
    assert_eq!(fs::read_dir(parent.path()).unwrap().count(), 1);
}

#[cfg(unix)]
#[test]
fn nul_path_is_rejected_without_mutating_source() {
    let parent = tempfile::tempdir().unwrap();
    let source = parent.path().join("source");
    fs::write(&source, "keep").unwrap();
    let error = rename_noreplace(&source, &parent.path().join("bad\0name")).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    assert_eq!(fs::read_to_string(&source).unwrap(), "keep");
}

/// #2108: `rename_checked` stands in where the filesystem has no exclusive
/// rename. It publishes every kind of entry and refuses a taken name.
#[cfg(target_os = "linux")]
#[test]
fn a_checked_rename_publishes_and_refuses_a_taken_name() {
    use crate::files::native_directory::Directory;
    let base = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(base.path()).unwrap();
    let directory = Directory::open(&root).unwrap();
    let rename =
        |from: &str, to: &str| directory.rename_checked(from.as_ref(), &directory, to.as_ref());
    let make = |name: &str| {
        let path = root.join(name);
        match name {
            "file" => fs::write(path, "ours").unwrap(),
            "link" => std::os::unix::fs::symlink("ours", path).unwrap(),
            _ => {
                fs::create_dir(&path).unwrap();
                fs::write(path.join("child"), "ours").unwrap();
            }
        }
    };
    fs::write(root.join("taken-file"), "theirs").unwrap();
    fs::create_dir(root.join("taken-folder")).unwrap();
    fs::write(root.join("taken-folder/child"), "theirs").unwrap();
    fs::create_dir(root.join("taken-empty")).unwrap();
    std::os::unix::fs::symlink("missing", root.join("taken-link")).unwrap();
    for name in ["file", "link", "folder"] {
        make(name);
        for taken in ["taken-file", "taken-folder", "taken-empty", "taken-link"] {
            let error = rename(name, taken).unwrap_err();
            assert_eq!(
                error.kind(),
                io::ErrorKind::AlreadyExists,
                "{name} over {taken}"
            );
        }
        rename(name, &format!("new-{name}")).unwrap();
        assert!(fs::symlink_metadata(root.join(name)).is_err());
    }
    let read = |name: &str| fs::read_to_string(root.join(name)).unwrap();
    assert_eq!(read("new-file"), "ours");
    assert_eq!(read("new-folder/child"), "ours");
    assert_eq!(
        fs::read_link(root.join("new-link")).unwrap(),
        Path::new("ours")
    );
    assert_eq!(read("taken-file"), "theirs");
    assert_eq!(read("taken-folder/child"), "theirs");
    assert_eq!(
        fs::read_link(root.join("taken-link")).unwrap(),
        Path::new("missing")
    );
}

/// Copies, text writes and renames on a real filesystem without exclusive
/// rename. Run it on an rclone mount, which needs no account:
/// `rclone mount /some/folder /mnt --daemon --vfs-cache-mode writes`, then
/// `NO_EXCLUSIVE_RENAME=/mnt cargo test -p explorer-platform -- --ignored exclusive_rename`.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "needs a mount without exclusive rename in NO_EXCLUSIVE_RENAME"]
fn copies_and_renames_work_without_exclusive_rename() {
    use crate::files::file_ops;
    let mount =
        PathBuf::from(std::env::var_os("NO_EXCLUSIVE_RENAME").expect("NO_EXCLUSIVE_RENAME"));
    let base = tempfile::tempdir_in(&mount).unwrap();
    let local = tempfile::tempdir().unwrap();
    let text = |path: &Path| path.to_string_lossy().into_owned();
    let read = |name: &str| fs::read_to_string(base.path().join(name)).unwrap();

    let staged =
        StagedEntry::prepare(base.path(), |payload| Ok(fs::write(payload, "first")?)).unwrap();
    staged.publish_observed(&base.path().join("a.txt")).unwrap();
    assert_eq!(read("a.txt"), "first");
    let staged =
        StagedEntry::prepare(base.path(), |payload| Ok(fs::write(payload, "second")?)).unwrap();
    assert!(staged.publish_observed(&base.path().join("a.txt")).is_err());
    assert_eq!(read("a.txt"), "first");

    fs::create_dir(local.path().join("folder")).unwrap();
    fs::write(local.path().join("folder/b.txt"), "inside").unwrap();
    for source in ["folder", "folder/b.txt"] {
        let source = local.path().join(source);
        file_ops::ordinary_copy_for_test(text(&source), text(base.path()), None).unwrap();
    }
    assert_eq!(read("b.txt"), "inside");
    // rclone cannot read the files of a renamed folder until it has uploaded
    // them, some seconds later.
    let uploaded = (0..20).any(|_| {
        let content = fs::read_to_string(base.path().join("folder/b.txt"));
        content.is_ok_and(|content| content == "inside") || {
            std::thread::sleep(std::time::Duration::from_secs(1));
            false
        }
    });
    assert!(uploaded, "the copied folder's file is readable");

    rename_noreplace(&base.path().join("b.txt"), &base.path().join("c.txt")).unwrap();
    assert_eq!(read("c.txt"), "inside");
    assert!(rename_noreplace(&base.path().join("c.txt"), &base.path().join("a.txt")).is_err());
    assert_eq!(read("a.txt"), "first");
}

/// #2370: Google Drive on Windows answers a hard link with "Incorrect
/// function". The crop goes on with the payload itself as the evidence.
#[test]
fn a_drive_without_hard_links_anchors_the_payload_itself() {
    let parent = tempfile::tempdir().unwrap();
    let staged =
        StagedEntry::prepare(parent.path(), |payload| Ok(fs::write(payload, "crop")?)).unwrap();
    #[cfg(unix)]
    let (unsupported, refused) = ([libc::EPERM, libc::ENOTSUP], libc::EACCES);
    #[cfg(windows)]
    let (unsupported, refused) = ([1, 50], 5);
    for code in unsupported {
        let anchor = staged
            .trace_anchor_with(|_, _| Err(io::Error::from_raw_os_error(code)))
            .unwrap();
        assert_eq!(anchor, staged.payload, "error {code}");
        assert_eq!(anchor.file_name().unwrap(), "payload");
    }
    let error = staged
        .trace_anchor_with(|_, _| Err(io::Error::from_raw_os_error(refused)))
        .unwrap_err();
    assert_eq!(error.raw_os_error(), Some(refused));

    let anchor = staged.trace_anchor().unwrap();
    assert_eq!(anchor.file_name().unwrap(), "trace-anchor");
    assert_eq!(fs::read_to_string(anchor).unwrap(), "crop");
}

/// #2415: on a remote mount a file is staged as a hidden file, with no
/// directory made or removed, and keeps what staging promises.
#[test]
fn a_bare_file_is_staged_without_a_directory() {
    let parent = tempfile::tempdir().unwrap();
    let names = || {
        let mut names: Vec<_> = fs::read_dir(parent.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    };
    let stage = |text: &'static str| {
        StagedEntry::prepare_bare_file(parent.path(), |payload| {
            let mut file = fs::File::create_new(payload)?;
            io::Write::write_all(&mut file, text.as_bytes())?;
            Ok(())
        })
    };
    let target = parent.path().join("a.txt");

    let staged = stage("first").unwrap();
    assert!(matches!(names().as_slice(), [only] if only.starts_with(STAGE_PREFIX)));
    assert!(staged.payload.is_file());
    #[cfg(target_os = "linux")]
    assert_eq!(staged.publish_observed(&target).unwrap().path, target);
    #[cfg(not(target_os = "linux"))]
    staged.publish(&target).unwrap();
    assert_eq!(names(), ["a.txt"]);

    // An existing destination stays, and a failed or dropped copy leaves
    // nothing behind.
    assert!(stage("second").unwrap().publish(&target).is_err());
    #[cfg(target_os = "linux")]
    assert!(stage("second").unwrap().publish_observed(&target).is_err());
    let failed = StagedEntry::prepare_bare_file(parent.path(), |payload| {
        fs::write(payload, "part")?;
        Err(AppError::Other("cancelled".into()))
    });
    assert_eq!(failed.err().unwrap().to_string(), "cancelled");
    assert!(StagedEntry::prepare_bare_file(parent.path(), |_| {
        Err(AppError::Other("never written".into()))
    })
    .is_err());
    drop(stage("dropped").unwrap());
    assert_eq!(names(), ["a.txt"]);
    assert_eq!(fs::read_to_string(&target).unwrap(), "first");
}

/// A copy that fails after its folder was moved says that its file is left.
#[cfg(unix)]
#[test]
fn a_bare_file_left_in_a_moved_folder_is_reported() {
    let parent = tempfile::tempdir().unwrap();
    let folder = parent.path().join("folder");
    fs::create_dir(&folder).unwrap();
    let failed = StagedEntry::prepare_bare_file(&folder, |payload| {
        fs::write(payload, "part")?;
        fs::rename(&folder, parent.path().join("moved"))?;
        Err(AppError::Other("cancelled".into()))
    });
    let message = failed.err().unwrap().to_string();
    assert!(message.starts_with("cancelled; unfinished staging data remains"));
}

/// A local copy keeps its private directory.
#[test]
fn a_local_file_is_staged_in_a_private_directory() {
    let parent = tempfile::tempdir().unwrap();
    let staged =
        StagedEntry::prepare_file(parent.path(), |payload| Ok(fs::write(payload, "local")?))
            .unwrap();
    assert_ne!(staged.directory(), fs::canonicalize(parent.path()).unwrap());
    assert_eq!(staged.payload.file_name().unwrap(), "payload");
}

/// #2415, on a real rclone mount: copying many files makes no directory, and
/// each reaches the backend whole. With a local folder as the backend:
/// `rclone mount /backend /mnt --daemon --vfs-cache-mode full -vv --log-file /log`, then
/// `RCLONE_MOUNT=/mnt RCLONE_BACKEND=/backend cargo test -p explorer-platform -- --ignored rclone_uploads`,
/// and look in the log for `Mkdir` and `Rmdir`.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "needs an rclone mount in RCLONE_MOUNT and its backend in RCLONE_BACKEND"]
fn rclone_uploads_every_copied_file_whole() {
    use crate::files::file_ops;
    let var = |name: &str| PathBuf::from(std::env::var_os(name).expect(name));
    let (mount, backend) = (var("RCLONE_MOUNT"), var("RCLONE_BACKEND"));
    assert!(crate::files::is_remote_mount(&mount));
    let local = tempfile::tempdir().unwrap();
    let text = |path: &Path| path.to_string_lossy().into_owned();
    let body = |i: usize| format!("{i} ").repeat(1 + i * 97);
    for i in 0..150 {
        let source = local.path().join(format!("f{i}.txt"));
        fs::write(&source, body(i)).unwrap();
        file_ops::ordinary_copy_for_test(text(&source), text(&mount), None).unwrap();
    }
    let missing = || {
        (0..150)
            .filter(|i| {
                fs::read_to_string(backend.join(format!("f{i}.txt"))).ok() != Some(body(*i))
            })
            .count()
    };
    for _ in 0..60 {
        if missing() == 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
    assert_eq!(missing(), 0, "files not whole on the backend");
    assert_eq!(
        fs::read_dir(&backend).unwrap().count(),
        150,
        "nothing else is there"
    );
}
