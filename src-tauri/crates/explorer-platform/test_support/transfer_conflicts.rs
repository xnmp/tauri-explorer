//! What Replace, Merge and Keep Both do to the files on both sides of a
//! conflict, and what one Undo then puts back (#2485). Real files, the real
//! service and its history.
use crate::files::admission;
use crate::files::copy_session::{Choice, Conflict, Control, Decision, Event, Replaced};
use crate::{
    file_history::{
        model::Direction,
        service::{transfer_outcome, MutationService, Transfer, TransferMode, TransferOutcome},
    },
    lifetime::Owner,
};
use std::{
    collections::BTreeMap,
    fs,
    path::Path,
    sync::{Arc, Mutex},
};

const CLIENT: u64 = 1;
const MODES: [TransferMode; 2] = [TransferMode::Copy, TransferMode::Move];

struct Fixture {
    root: tempfile::TempDir,
    service: Arc<MutationService>,
    /// "item of total" as the last transfer's items completed.
    counted: Arc<Mutex<Vec<(usize, usize)>>>,
}

impl Fixture {
    /// `files` are paths below the root and their contents.
    fn new(files: &[(&str, &str)]) -> Self {
        let root = tempfile::tempdir().unwrap();
        for folder in ["from", "to"] {
            fs::create_dir(root.path().join(folder)).unwrap();
        }
        for (path, text) in files {
            let path = root.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        let service = MutationService::new(admission::Runtime::new(root.path().join("recovery")));
        service.register(CLIENT);
        Self {
            root,
            service,
            counted: Arc::default(),
        }
    }

    /// Every file and empty folder under `from` and `to`.
    fn tree(&self) -> BTreeMap<String, String> {
        fn walk(root: &Path, path: &Path, tree: &mut BTreeMap<String, String>) {
            let entries: Vec<_> = fs::read_dir(path).unwrap().map(|e| e.unwrap()).collect();
            if entries.is_empty() {
                let path = path.strip_prefix(root).unwrap().display().to_string();
                tree.insert(format!("{path}/"), String::new());
            }
            for path in entries.iter().map(fs::DirEntry::path) {
                if path.is_dir() {
                    walk(root, &path, tree);
                } else {
                    let name = path.strip_prefix(root).unwrap().display().to_string();
                    tree.insert(name.replace('\\', "/"), fs::read_to_string(path).unwrap());
                }
            }
        }
        let mut tree = BTreeMap::new();
        for folder in ["from", "to"] {
            walk(self.root.path(), &self.root.path().join(folder), &mut tree);
        }
        tree
    }

    /// Transfers `sources` (names in `from`) into `to`, answering each prompt with
    /// `answer`. Returns the prompts too.
    fn transfer(
        &self,
        mode: TransferMode,
        sources: &[&str],
        answer: impl Fn(&Conflict) -> Decision + Send + Sync + 'static,
    ) -> (TransferOutcome, Vec<Conflict>) {
        let wire = |path: &Path| path.to_string_lossy().into_owned();
        let sources: Vec<_> = sources
            .iter()
            .map(|name| wire(&self.root.path().join("from").join(name)))
            .collect();
        let destination = wire(&self.root.path().join("to"));
        let owner = Owner::default();
        let control = Arc::new(Control::new(owner.clone()));
        let prompts = Arc::new(Mutex::new(Vec::new()));
        let (seen, session) = (prompts.clone(), control.clone());
        let counted = self.counted.clone();
        counted.lock().unwrap().clear();
        let request = Transfer {
            mode,
            sources: sources.clone(),
            destination: destination.clone(),
            shared: false,
        };
        let forward = crate::executor::block_on(self.service.transfer(
            CLIENT,
            request,
            control,
            move |event| {
                match event {
                    Event::Conflict {
                        item,
                        nonce,
                        conflict,
                    } => {
                        let decision = answer(&conflict);
                        seen.lock().unwrap().push(conflict);
                        session.resolve(&owner, item, &nonce, decision).unwrap();
                    }
                    Event::Completed { item, total, .. } => {
                        counted.lock().unwrap().push((item + 1, total));
                    }
                    _ => {}
                }
                true
            },
        ));
        let outcome = transfer_outcome(forward, &sources, &destination, mode);
        let prompts = std::mem::take(&mut *prompts.lock().unwrap());
        (outcome, prompts)
    }

    fn history(&self, direction: Direction) {
        let reply = crate::executor::block_on(self.service.execute(CLIENT, direction));
        assert_eq!(reply.error, None, "{direction:?}: {:?}", reply.warnings);
    }

    /// One Undo gives `before` back, Redo the result, and so on.
    fn assert_undoes_to(&self, before: &BTreeMap<String, String>, trashed: bool) {
        let after = self.tree();
        for _ in 0..2 {
            self.history(Direction::Undo);
            assert_eq!(&self.tree(), before);
            self.history(Direction::Redo);
            assert_eq!(self.tree(), after);
        }
        #[cfg(not(target_os = "linux"))]
        let _ = trashed;
        #[cfg(target_os = "linux")]
        if trashed {
            crate::test_sandbox::assert_trashed_privately(self.root.path());
        }
    }
}

fn once(choice: Choice) -> Decision {
    Decision {
        choice,
        apply_to_all: false,
    }
}

fn for_all(choice: Choice) -> Decision {
    Decision {
        choice,
        apply_to_all: true,
    }
}

fn tree(entries: &[(&str, &str)]) -> BTreeMap<String, String> {
    entries
        .iter()
        .map(|(path, text)| (path.to_string(), text.to_string()))
        .collect()
}

#[test]
fn replacing_keeps_the_old_file_or_folder_where_one_undo_finds_it() {
    for mode in MODES {
        for name in ["photo.txt", "album"] {
            let old = [("photo.txt", "to/photo.txt"), ("album", "to/album/old.txt")]
                .iter()
                .find(|(kind, _)| *kind == name)
                .unwrap()
                .1;
            let new = old.replace("to/", "from/").replace("old", "new");
            let fixture = Fixture::new(&[(old, "old"), (&new, "new")]);
            let before = fixture.tree();
            let (outcome, prompts) = fixture.transfer(mode, &[name], |_| once(Choice::Overwrite));
            assert_eq!(outcome.first_error(), None);
            assert_eq!(prompts.len(), 1);
            assert_eq!(
                (prompts[0].source_is_dir, prompts[0].dest_is_dir),
                (name == "album", name == "album")
            );
            let arrived = new.replace("from/", "to/");
            assert_eq!(fixture.tree()[&arrived], "new");
            if old != arrived {
                assert!(!fixture.tree().contains_key(old));
            }
            fixture.assert_undoes_to(&before, true);
        }
    }
}

#[test]
fn merging_adds_to_the_folder_and_asks_about_each_file_in_both() {
    for mode in MODES {
        let fixture = Fixture::new(&[
            ("from/album/new.txt", "new"),
            ("from/album/both.txt", "incoming"),
            ("from/album/deep/both.txt", "incoming deep"),
            ("from/album/deep/new.txt", "new deep"),
            ("to/album/old.txt", "old"),
            ("to/album/both.txt", "existing"),
            ("to/album/deep/both.txt", "existing deep"),
        ]);
        let before = fixture.tree();
        let (outcome, prompts) = fixture.transfer(mode, &["album"], |conflict| {
            once(if conflict.folders() {
                Choice::Merge
            } else {
                Choice::Overwrite
            })
        });
        assert_eq!(outcome.first_error(), None);
        assert_eq!((outcome.done, outcome.skipped), (4, 0));
        // The folder, then its files; the folder inside it needs no answer.
        assert_eq!(prompts.len(), 3);
        let mut expected = vec![
            ("to/album/new.txt", "new"),
            ("to/album/both.txt", "incoming"),
            ("to/album/deep/both.txt", "incoming deep"),
            ("to/album/deep/new.txt", "new deep"),
            ("to/album/old.txt", "old"),
        ];
        match mode {
            TransferMode::Copy => expected.extend([
                ("from/album/new.txt", "new"),
                ("from/album/both.txt", "incoming"),
                ("from/album/deep/both.txt", "incoming deep"),
                ("from/album/deep/new.txt", "new deep"),
            ]),
            TransferMode::Move => {
                expected.push(("from/", ""));
                assert_eq!(outcome.moved_sources.len(), 1);
                assert_eq!(outcome.moved.len(), 4);
            }
        }
        assert_eq!(fixture.tree(), tree(&expected));
        fixture.assert_undoes_to(&before, true);
    }
}

#[test]
fn a_merged_move_leaves_what_was_skipped_in_its_folder() {
    let fixture = Fixture::new(&[
        ("from/album/both.txt", "incoming"),
        ("from/album/new.txt", "new"),
        ("to/album/both.txt", "existing"),
    ]);
    let before = fixture.tree();
    let (outcome, _) = fixture.transfer(TransferMode::Move, &["album"], |conflict| {
        once(if conflict.folders() {
            Choice::Merge
        } else {
            Choice::Skip
        })
    });
    assert_eq!((outcome.done, outcome.skipped), (1, 1));
    assert!(outcome.failures.is_empty() && outcome.warnings.is_empty());
    // It is still at its old path, so a cut stays on the clipboard.
    assert!(outcome.moved_sources.is_empty());
    assert_eq!(
        fixture.tree(),
        tree(&[
            ("from/album/both.txt", "incoming"),
            ("to/album/both.txt", "existing"),
            ("to/album/new.txt", "new"),
        ])
    );
    fixture.assert_undoes_to(&before, false);
}

#[test]
fn keeping_both_changes_neither_and_undoes() {
    for mode in MODES {
        let fixture = Fixture::new(&[
            ("from/photo.txt", "incoming"),
            ("from/album/a.txt", "incoming"),
            ("to/photo.txt", "existing"),
            ("to/album/a.txt", "existing"),
        ]);
        let before = fixture.tree();
        let (outcome, prompts) =
            fixture.transfer(mode, &["photo.txt", "album"], |_| once(Choice::KeepBoth));
        assert_eq!(outcome.first_error(), None);
        assert_eq!((outcome.done, prompts.len()), (2, 2));
        let after = fixture.tree();
        assert_eq!(after["to/photo.txt"], "existing");
        assert_eq!(after["to/album/a.txt"], "existing");
        assert_eq!(after["to/photo - Copy.txt"], "incoming");
        assert_eq!(after["to/album - Copy/a.txt"], "incoming");
        assert_eq!(
            after.contains_key("from/photo.txt"),
            mode == TransferMode::Copy
        );
        fixture.assert_undoes_to(&before, false);
    }
}

/// Moved beside an entry of its name, an item goes straight back to its own
/// name, whatever else in its folder is called what it was given.
#[test]
fn undoing_a_kept_both_move_needs_only_the_old_name_free() {
    for sources in [&["a.txt"][..], &["a.txt", "a - Copy.txt"]] {
        let fixture = Fixture::new(&[
            ("from/a.txt", "a"),
            ("from/a - Copy.txt", "copy"),
            ("to/a.txt", "old"),
        ]);
        let before = fixture.tree();
        let (outcome, _) =
            fixture.transfer(TransferMode::Move, sources, |_| for_all(Choice::KeepBoth));
        assert_eq!(outcome.done, sources.len(), "{outcome:?}");
        fixture.assert_undoes_to(&before, false);
    }
}

#[test]
fn a_merged_move_with_something_left_has_not_moved_its_folder() {
    let fixture = Fixture::new(&[
        ("from/album/a.txt", "new"),
        ("from/album/deep/b.txt", "b"),
        ("to/album/a.txt", "old"),
        ("to/album/deep/c.txt", "c"),
    ]);
    let (outcome, _) = fixture.transfer(TransferMode::Move, &["album"], |conflict| {
        once(if conflict.folders() {
            Choice::Merge
        } else {
            Choice::Skip
        })
    });
    assert_eq!((outcome.done, outcome.skipped), (1, 1), "{outcome:?}");
    assert!(fixture.root.path().join("from/album/a.txt").exists());
    assert_eq!(outcome.moved_sources, Vec::<String>::new());
    // The folders are not items of their own.
    assert_eq!(*fixture.counted.lock().unwrap(), [(2, 2)]);
}

/// The folders asked about are the folders merged, wherever a link in their
/// paths points by the time of the answer.
#[cfg(unix)]
#[test]
fn a_link_changed_during_the_prompt_does_not_redirect_a_merge() {
    use std::os::unix::fs::symlink;
    let fixture = Fixture::new(&[
        ("a/from/album/new.txt", "new"),
        ("a/to/album/old.txt", "old"),
        ("b/to/album/other.txt", "other"),
    ]);
    let root = fixture.root.path().to_owned();
    fs::create_dir_all(root.join("b/from/album")).unwrap();
    let point = move |at: &str| {
        for folder in ["from", "to"] {
            let link = root.join(folder);
            let _ = fs::remove_file(&link).or_else(|_| fs::remove_dir(&link));
            symlink(root.join(at).join(folder), link).unwrap();
        }
    };
    point("a");
    let (outcome, _) = fixture.transfer(TransferMode::Move, &["album"], move |_| {
        point("b");
        once(Choice::Merge)
    });
    assert_eq!(outcome.done, 1, "{outcome:?}");
    let exists = |path: &str| fixture.root.path().join(path).exists();
    assert!(exists("a/to/album/new.txt") && !exists("b/to/album/new.txt"));
    assert!(exists("b/from/album") && !exists("a/from/album"));
}

/// A link to a folder is asked about as a file, and named as one.
#[cfg(unix)]
#[test]
fn a_kept_link_to_a_folder_keeps_its_extension() {
    for mode in MODES {
        let fixture = Fixture::new(&[("to/link.txt", "old"), ("folder/a", "a")]);
        let root = fixture.root.path();
        std::os::unix::fs::symlink(root.join("folder"), root.join("from/link.txt")).unwrap();
        let (outcome, _) = fixture.transfer(mode, &["link.txt"], |_| once(Choice::KeepBoth));
        assert_eq!(outcome.done, 1, "{outcome:?}");
        assert!(fs::symlink_metadata(root.join("to/link - Copy.txt")).is_ok());
    }
}

#[test]
fn an_answer_for_all_files_leaves_folders_to_their_own_question() {
    let fixture = Fixture::new(&[
        ("from/a.txt", "new"),
        ("from/album/new.txt", "new"),
        ("from/b.txt", "new"),
        ("from/c", "a file"),
        ("to/a.txt", "old"),
        ("to/album/old.txt", "old"),
        ("to/b.txt", "old"),
        ("to/c/old.txt", "a folder"),
    ]);
    let (outcome, prompts) =
        fixture.transfer(TransferMode::Copy, &["a.txt", "album", "b.txt", "c"], |c| {
            if c.dest_is_dir {
                once(Choice::Skip)
            } else {
                for_all(Choice::Overwrite)
            }
        });
    let asked: Vec<_> = prompts.iter().map(|c| c.file_name.as_str()).collect();
    assert_eq!(asked, ["a.txt", "album", "c"]);
    assert_eq!((outcome.done, outcome.skipped), (2, 2));
    assert_eq!(fixture.tree()["to/album/old.txt"], "old");
    assert_eq!(fixture.tree()["to/c/old.txt"], "a folder");
}

#[test]
fn a_move_never_replaces_the_folder_it_comes_from() {
    let fixture = Fixture::new(&[("to/album/album/photo.txt", "photo"), ("to/album/x", "x")]);
    let before = fixture.tree();
    let inner = fixture.root.path().join("to/album/album");
    let (outcome, _) = fixture.transfer(TransferMode::Move, &[&inner.to_string_lossy()], |_| {
        once(Choice::Overwrite)
    });
    let error = outcome.first_error().expect("refused");
    assert!(
        error.contains("inside the folder it would replace"),
        "{error}"
    );
    assert_eq!(fixture.tree(), before);
}

#[cfg(unix)]
#[test]
fn a_failed_item_is_named_and_can_run_again() {
    use std::os::unix::fs::PermissionsExt as _;
    let fixture = Fixture::new(&[
        ("from/a.txt", "a"),
        ("from/album/locked.txt", "secret"),
        ("from/album/new.txt", "new"),
        ("to/album/old.txt", "old"),
    ]);
    let locked = fixture.root.path().join("from/album/locked.txt");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::read(&locked).is_ok() {
        return; // root reads anything
    }
    let (outcome, _) = fixture.transfer(TransferMode::Copy, &["gone", "album", "a.txt"], |_| {
        once(Choice::Merge)
    });
    assert_eq!(outcome.done, 2);
    let failed: Vec<_> = outcome
        .failures
        .iter()
        .map(|f| {
            let short = |path: &str| {
                let root = fixture.root.path().to_string_lossy().into_owned();
                path.replace(&format!("{root}/"), "")
            };
            (short(&f.source), short(&f.destination), f.retryable)
        })
        .collect();
    assert_eq!(
        failed,
        [
            ("from/gone".to_owned(), "to".to_owned(), true),
            (
                "from/album/locked.txt".to_owned(),
                "to/album".to_owned(),
                true
            ),
        ]
    );
}

#[test]
fn a_replacement_that_cannot_land_puts_the_old_file_back() {
    use crate::files::replacement::{replace, Displace};
    let fixture = Fixture::new(&[("to/photo.txt", "old")]);
    let target = fixture.root.path().join("to/photo.txt");
    let error = replace(&target, Displace::Trash, || -> Result<(), _> {
        Err(crate::error::AppError::Other("no room".into()))
    })
    .err()
    .unwrap();
    assert_eq!(error.to_string(), "no room");
    assert_eq!(fixture.tree()["to/photo.txt"], "old");
}

/// A volume that turns out to have no trash only once Replace needs one: the
/// item is asked about again, now as a deletion.
#[test]
fn a_missing_trash_asks_again_before_anything_is_deleted() {
    use crate::files::{
        copy_session::{run, Inspection, ItemOutcome, Request, Resolution, Work},
        mutation::FileMutationReceipt,
        replacement::Displace,
        WorkerCompletion,
    };
    struct NoTrash(Arc<Mutex<Vec<Resolution>>>);
    impl Work for NoTrash {
        async fn inspect(
            &self,
            source: String,
            destination: String,
            _: usize,
        ) -> Result<Inspection, crate::error::AppError> {
            Ok(Inspection {
                source,
                presentation: destination.clone(),
                destination,
                conflict: Some(Conflict::default()),
                bytes: 0,
                #[cfg(target_os = "linux")]
                observation: None,
            })
        }
        async fn apply(
            &self,
            inspection: Inspection,
            resolution: Resolution,
            _: Arc<Control>,
            _: Arc<dyn Fn(crate::progress::ByteProgress) + Send + Sync>,
        ) -> WorkerCompletion<FileMutationReceipt> {
            self.0.lock().unwrap().push(resolution);
            let result = if resolution == Resolution::Replace(Displace::Trash) {
                Err(crate::error::AppError::TrashUnavailable("none".into()))
            } else {
                Ok(FileMutationReceipt::committed(Path::new(
                    &inspection.source,
                )))
            };
            WorkerCompletion {
                result,
                warning: None,
            }
        }
    }
    let applied = Arc::new(Mutex::new(Vec::new()));
    let owner = Owner::default();
    let control = Arc::new(Control::new(owner.clone()));
    let session = control.clone();
    let asked = Arc::new(Mutex::new(Vec::new()));
    let seen = asked.clone();
    let root = tempfile::tempdir().unwrap();
    let path = |name: &str| root.path().join(name).to_string_lossy().into_owned();
    let outcome = crate::executor::block_on(run(
        Request::new(vec![path("a"), path("b")], path("to")).unwrap(),
        control,
        NoTrash(applied.clone()),
        move |event| {
            if let Event::Conflict {
                item,
                nonce,
                conflict,
            } = event
            {
                seen.lock().unwrap().push((item, conflict.replaced));
                session
                    .resolve(&owner, item, &nonce, for_all(Choice::Overwrite))
                    .unwrap();
            }
            true
        },
    ));
    assert!(outcome
        .items
        .iter()
        .all(|item| matches!(item, ItemOutcome::Succeeded { .. })));
    assert_eq!(
        *asked.lock().unwrap(),
        [(0, Replaced::Trash), (0, Replaced::Permanent)]
    );
    // The trash is still tried first for the second item.
    assert_eq!(
        *applied.lock().unwrap(),
        [
            Displace::Trash,
            Displace::Delete,
            Displace::Trash,
            Displace::Delete
        ]
        .map(Resolution::Replace)
    );
}
