use super::super::resources::{Access, Scope};
use super::*;

fn fixture() -> (tempfile::TempDir, Arc<Coordinator>, PathBuf) {
    let directory = tempfile::tempdir().unwrap();
    let user_path = directory.path().join("user-file");
    fs::write(&user_path, b"original").unwrap();
    let coordinator = Coordinator::open(&directory.path().join("recovery")).unwrap();
    (directory, coordinator, user_path)
}

fn writing(path: &Path) -> Vec<Request> {
    vec![Request {
        path: path.to_owned(),
        access: Access::Write,
        scope: Scope::Subtree,
    }]
}

#[test]
fn leftover_durable_records_fence_admission_without_touching_them() {
    let (directory, coordinator, _) = fixture();
    let catalog_file = directory.path().join("recovery/catalog/legacy.intent");
    fs::create_dir_all(catalog_file.parent().unwrap()).unwrap();
    fs::write(&catalog_file, b"leftover dev intent").unwrap();
    let refused = |directory: &tempfile::TempDir, coordinator: &Arc<Coordinator>| {
        let error = (coordinator.reserve(writing(&directory.path().join("unrelated"))))
            .err()
            .expect("fenced")
            .to_string();
        assert!(error.contains("/recovery holds records"), "{error}");
    };
    refused(&directory, &coordinator);
    assert_eq!(fs::read(&catalog_file).unwrap(), b"leftover dev intent");
    // Moved away, as the message says, and the app restarted.
    drop(coordinator);
    let root = directory.path().join("recovery");
    fs::rename(&root, directory.path().join("kept")).unwrap();
    let coordinator = Coordinator::open(&root).unwrap();
    let after = coordinator.reserve(writing(&directory.path().join("unrelated")));
    after.unwrap().finish().unwrap();

    let (directory, coordinator, _) = fixture();
    coordinator
        .admitted(|inner| {
            inner
                .journal
                .insert("legacy-op", RecordKind::Operation, b"leftover dev op")?;
            Ok(())
        })
        .unwrap();
    refused(&directory, &coordinator);
}

#[test]
fn separate_connections_reject_overlap_but_allow_sibling_work() {
    let (directory, first, path) = fixture();
    let second = Coordinator::open(&directory.path().join("recovery")).unwrap();
    let active = first.reserve(writing(&path)).unwrap();
    assert!(second.reserve(writing(&path)).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"original");
    let sibling = second
        .reserve(writing(&directory.path().join("sibling")))
        .unwrap();
    sibling.finish().unwrap();
    active.finish().unwrap();
    second.reserve(writing(&path)).unwrap().finish().unwrap();
}

#[test]
fn prepared_requests_cannot_keep_an_obsolete_identity_after_another_operation() {
    let (directory, coordinator, path) = fixture();
    let replacement = directory.path().join("replacement");
    let alias = directory.path().join("replacement-alias");
    fs::write(&replacement, b"replacement").unwrap();
    fs::hard_link(&replacement, &alias).unwrap();
    let prepared = writing(&path);
    let mutation = coordinator
        .reserve([writing(&path), writing(&replacement)].concat())
        .unwrap();
    fs::rename(&replacement, &path).unwrap();
    mutation.finish().unwrap();
    let reader = coordinator
        .reserve(vec![Request {
            path: alias,
            access: Access::Read,
            scope: Scope::Subtree,
        }])
        .unwrap();
    assert!(
        coordinator.reserve(prepared).is_err(),
        "current hardlink ownership must win over an obsolete prepared identity"
    );
    reader.finish().unwrap();
}

#[test]
fn a_commit_during_capture_retries_before_granting_physical_ownership() {
    let (directory, coordinator, path) = fixture();
    let replacement = directory.path().join("replacement");
    let alias = directory.path().join("replacement-alias");
    fs::write(&replacement, b"replacement").unwrap();
    fs::hard_link(&replacement, &alias).unwrap();
    let mut reader = None;
    let result = coordinator.reserve_with(writing(&path), || {
        if reader.is_some() {
            return;
        }
        let mutation = coordinator
            .reserve([writing(&path), writing(&replacement)].concat())
            .unwrap();
        fs::rename(&replacement, &path).unwrap();
        mutation.finish().unwrap();
        reader = Some(
            coordinator
                .reserve(vec![Request {
                    path: alias.clone(),
                    access: Access::Read,
                    scope: Scope::Subtree,
                }])
                .unwrap(),
        );
    });
    assert!(
        result.is_err(),
        "the replacement is now owned through its hardlink"
    );
    reader.unwrap().finish().unwrap();
}

#[test]
fn repeated_capture_invalidation_fails_without_leaking_ownership() {
    let (directory, coordinator, path) = fixture();
    let sibling = directory.path().join("sibling");
    let result = coordinator.reserve_with(writing(&path), || {
        coordinator
            .reserve(writing(&sibling))
            .unwrap()
            .finish()
            .unwrap();
    });
    assert!(result.is_err());
    coordinator
        .reserve(writing(&path))
        .unwrap()
        .finish()
        .unwrap();
    assert!(fs::read_dir(directory.path().join("recovery/locks"))
        .unwrap()
        .next()
        .is_none());
    assert_eq!(fs::read(path).unwrap(), b"original");
}

#[test]
fn dropped_worker_reservations_are_reclaimed_using_their_exact_os_lock() {
    let (directory, coordinator, path) = fixture();
    let abandoned = coordinator.reserve(writing(&path)).unwrap();
    drop(abandoned);
    drop(coordinator);
    let restarted = Coordinator::open(&directory.path().join("recovery")).unwrap();
    restarted.reserve(writing(&path)).unwrap().finish().unwrap();
    assert!(fs::read_dir(directory.path().join("recovery/locks"))
        .unwrap()
        .next()
        .is_none());
    assert_eq!(fs::read(path).unwrap(), b"original");
}

#[test]
fn completed_reservations_do_not_accumulate_rows_or_owner_files() {
    let (directory, coordinator, path) = fixture();
    for _ in 0..(MAX_RECORDS + 1) {
        coordinator
            .reserve(writing(&path))
            .unwrap()
            .finish()
            .unwrap();
    }
    let inner = coordinator.inner.lock().unwrap();
    assert!(inner.journal.records().unwrap().is_empty());
    assert!(fs::read_dir(directory.path().join("recovery/locks"))
        .unwrap()
        .next()
        .is_none());
}

#[test]
fn a_missing_owner_is_uncertain_not_abandoned() {
    let (directory, coordinator, path) = fixture();
    let active = coordinator.reserve(writing(&path)).unwrap();
    let name = active.owner.identity.name.clone();
    fs::remove_file(directory.path().join("recovery/locks").join(name)).unwrap();
    drop(active);
    assert!(coordinator.reserve(writing(&path)).is_err());
    assert_eq!(fs::read(path).unwrap(), b"original");
}

#[test]
fn replaced_storage_poisoning_never_switches_to_the_new_namespace() {
    let (directory, coordinator, path) = fixture();
    let original = directory.path().join("recovery");
    fs::rename(&original, directory.path().join("retained-storage")).unwrap();
    let replacement = Coordinator::open(&original).unwrap();
    assert!(coordinator.reserve(writing(&path)).is_err());
    // Even restoring the original name does not clear an unknown journal outcome.
    drop(replacement);
    fs::rename(&original, directory.path().join("replacement-storage")).unwrap();
    fs::rename(directory.path().join("retained-storage"), &original).unwrap();
    assert!(coordinator.reserve(writing(&path)).is_err());
    assert_eq!(fs::read(path).unwrap(), b"original");
}

#[test]
fn missing_or_replaced_gate_fences_the_connection_even_after_the_original_returns() {
    for replacement in [false, true] {
        let (directory, coordinator, path) = fixture();
        let gate = directory.path().join("recovery/admission.lock");
        let retained = directory.path().join("held-gate");
        fs::rename(&gate, &retained).unwrap();
        if replacement {
            fs::write(&gate, b"").unwrap();
            fs::set_permissions(&gate, std::os::unix::fs::PermissionsExt::from_mode(0o600))
                .unwrap();
        }
        assert!(coordinator.reserve(writing(&path)).is_err());
        if replacement {
            fs::remove_file(&gate).unwrap();
        }
        fs::rename(retained, gate).unwrap();
        assert!(
            coordinator.reserve(writing(&path)).is_err(),
            "restoring gate spelling must not clear detected authority loss"
        );
        assert_eq!(fs::read(path).unwrap(), b"original");
    }
}

#[test]
fn unknown_catalog_data_fences_even_unrelated_mutations() {
    let (directory, coordinator, path) = fixture();
    coordinator
        .admitted(|inner| {
            inner
                .catalog
                .publish("unknown", b"undecodable affected resources")?;
            Ok(())
        })
        .unwrap();
    assert!(coordinator.reserve(writing(&path)).is_err());
    assert!(coordinator
        .reserve(writing(&directory.path().join("unrelated")))
        .is_err());
    assert_eq!(fs::read(path).unwrap(), b"original");
}

#[test]
fn missing_admission_lock_does_not_recreate_authority_over_existing_evidence() {
    let (directory, coordinator, _path) = fixture();
    drop(coordinator);
    fs::remove_file(directory.path().join("recovery/admission.lock")).unwrap();
    assert!(Coordinator::open(&directory.path().join("recovery")).is_err());
    assert!(!directory.path().join("recovery/admission.lock").exists());
    assert!(directory.path().join("recovery/recovery.sqlite3").is_file());
}

#[test]
fn initializer_published_after_gate_miss_is_reopened_without_enumerating_storage() {
    let directory = tempfile::tempdir().unwrap();
    let storage = directory.path().join("recovery");
    let first_path = directory.path().join("first");
    let second_path = directory.path().join("second");
    let mut competing_owner = None;

    let coordinator = Coordinator::open_after_gate_miss(&storage, || {
        let competing = Coordinator::open(&storage).unwrap();
        let owner = competing.reserve(writing(&first_path)).unwrap();
        competing_owner = Some((competing, owner));
    })
    .unwrap();
    let second_owner = coordinator.reserve(writing(&second_path)).unwrap();
    let observer = Coordinator::open(&storage).unwrap();

    let first_conflict = observer
        .reserve(writing(&first_path))
        .err()
        .expect("first path is owned by the competing initializer");
    assert!(
        first_conflict.to_string().contains("owns these files"),
        "{first_conflict}"
    );
    let second_conflict = observer
        .reserve(writing(&second_path))
        .err()
        .expect("second path is owned by this coordinator");
    assert!(
        second_conflict.to_string().contains("owns these files"),
        "{second_conflict}"
    );

    second_owner.finish().unwrap();
    let (competing, first_owner) = competing_owner.unwrap();
    first_owner.finish().unwrap();
    drop(competing);
}

#[test]
fn populated_root_without_gate_fails_closed_with_the_missing_lock_message() {
    // Root has entries but never got a gate published (unlike the empty-probe
    // path, which creates one). The bounded emptiness probe rejects a root
    // this populated before the gate is even considered, and the retried
    // gate open must still report the standard missing-lock message rather
    // than leaking the probe's raw "entry limit" error.
    let directory = tempfile::tempdir().unwrap();
    let storage = directory.path().join("recovery");
    fs::create_dir(&storage).unwrap();
    fs::set_permissions(
        &storage,
        std::os::unix::fs::PermissionsExt::from_mode(0o700),
    )
    .unwrap();
    fs::write(storage.join("one"), b"").unwrap();
    fs::write(storage.join("two"), b"").unwrap();

    let error = Coordinator::open(&storage)
        .err()
        .expect("a populated root with no gate must fail closed");
    assert!(
        error
            .to_string()
            .contains("Recovery admission lock is missing"),
        "{error}"
    );
}

#[test]
fn managed_mutations_cannot_modify_storage_or_its_ancestors() {
    let (directory, coordinator, _path) = fixture();
    let storage = directory.path().join("recovery");
    assert!(coordinator.reserve(writing(&storage)).is_err());
    assert!(coordinator
        .reserve(writing(&storage.join("recovery.sqlite3")))
        .is_err());
    assert!(coordinator.reserve(writing(directory.path())).is_err());
    coordinator
        .reserve(vec![Request {
            path: storage,
            access: Access::Read,
            scope: Scope::Subtree,
        }])
        .unwrap()
        .finish()
        .unwrap();
}

#[test]
fn native_process_death_releases_conflicts_without_blocking_unrelated_work() {
    use std::{
        process::{Command, Stdio},
        time::{Duration, Instant},
    };
    let (directory, coordinator, path) = fixture();
    let ready = directory.path().join("child-owned");
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "files::recovery::coordinator::tests::subprocess_reservation_holder",
            "--ignored",
            "--nocapture",
        ])
        .env("EXPLORER_RECOVERY_COORDINATOR_TEST", directory.path())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !ready.exists() {
        if child.try_wait().unwrap().is_some() || Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("child did not acquire its filesystem resource");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let overlap = coordinator.reserve(writing(&path));
    let unrelated = coordinator.reserve(writing(&directory.path().join("sibling")));
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(overlap.is_err());
    unrelated.unwrap().finish().unwrap();
    let reclaimed = coordinator.reserve(writing(&path)).unwrap();
    fs::write(&path, b"operation after dead owner").unwrap();
    reclaimed.finish().unwrap();
    assert_eq!(fs::read(path).unwrap(), b"operation after dead owner");
}

#[test]
#[ignore = "controlled helper for native_process_death_releases_conflicts_without_blocking_unrelated_work"]
fn subprocess_reservation_holder() {
    let directory = PathBuf::from(
        std::env::var_os("EXPLORER_RECOVERY_COORDINATOR_TEST").expect("parent fixture"),
    );
    let coordinator = Coordinator::open(&directory.join("recovery")).unwrap();
    let _held = coordinator
        .reserve(writing(&directory.join("user-file")))
        .unwrap();
    fs::write(directory.join("child-owned"), b"resources owned").unwrap();
    loop {
        std::thread::park();
    }
}

/// #798: a case-only rename admits its own target and source (the order
/// `EntryPlan::resources` requests) without conflicting with itself. Where the
/// volume folds case both claims capture the one existing object, so another
/// operation naming a third spelling is excluded; where it does not, the target
/// is a new name and a third spelling is unrelated work.
#[test]
fn case_variant_claims_capture_one_object_only_where_the_volume_folds_case() {
    use crate::files::case_only_rename_tests::{folds_case, report};
    let directory = tempfile::tempdir().unwrap();
    let parent = fs::canonicalize(directory.path()).unwrap().join("fixture");
    fs::create_dir(&parent).unwrap();
    let folds = folds_case(&parent);
    let source = parent.join("readme.txt");
    fs::write(&source, b"original").unwrap();
    let storage = directory.path().join("recovery");
    let (coordinator, peer) = (
        Coordinator::open(&storage).unwrap(),
        Coordinator::open(&storage).unwrap(),
    );

    let rename = coordinator
        .reserve([writing(&parent.join("README.txt")), writing(&source)].concat())
        .expect("a case-only rename does not conflict with itself");
    assert!(peer.reserve(writing(&source)).is_err());
    let third_spelling = peer.reserve(writing(&parent.join("ReadMe.TXT")));
    if folds {
        assert!(
            third_spelling.is_err(),
            "another spelling names the object this rename owns"
        );
    } else {
        third_spelling
            .expect("an unrelated name on a case-sensitive volume")
            .finish()
            .unwrap();
    }
    rename.finish().unwrap();
    peer.reserve(writing(&parent.join("ReadMe.TXT")))
        .unwrap()
        .finish()
        .unwrap();
    report(
        "case_variant_claims",
        folds,
        if folds {
            "a third spelling was excluded until the original reservation finished"
        } else {
            "the target was a new name; a third spelling was independent"
        },
    );
}
