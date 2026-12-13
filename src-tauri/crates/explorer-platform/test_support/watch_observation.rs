//! Native observation contracts (`files/watch_observation.rs`) over the
//! `NativeHarness` test double.
use super::test_doubles::*;
use super::*;
use notify::event::{AccessKind, CreateKind, DataChange, MetadataKind, ModifyKind};
use notify::{Error, Event, RecursiveMode};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Eq)]
enum RecordedNotice {
    Changed { path: PathBuf, names: bool },
    Lost(Vec<PathBuf>),
    Invalidated(Vec<PathBuf>),
    Restored { roots: Vec<PathBuf>, refresh: bool },
    Wake,
}

fn recorded(notice: Notice) -> RecordedNotice {
    match notice {
        Notice::Changed { path, names } => RecordedNotice::Changed { path, names },
        Notice::Lost(mut roots) => {
            roots.sort();
            RecordedNotice::Lost(roots)
        }
        Notice::Invalidated(mut roots) => {
            roots.sort();
            RecordedNotice::Invalidated(roots)
        }
        Notice::Restored { mut roots, refresh } => {
            roots.sort();
            RecordedNotice::Restored { roots, refresh }
        }
        Notice::Wake => RecordedNotice::Wake,
    }
}

struct Fixture {
    observation: Observation,
    native: NativeHarness,
    notices: Arc<Mutex<Vec<RecordedNotice>>>,
}

fn fixture(mode: Mode) -> Fixture {
    let native = NativeHarness::default();
    let notices = Arc::new(Mutex::new(Vec::new()));
    let collector = Arc::clone(&notices);
    let notify: Notify = Arc::new(move |notice| collector.lock().unwrap().push(recorded(notice)));
    Fixture {
        observation: Observation::new(mode, native.factory(), notify),
        native,
        notices,
    }
}

fn take_notices(notices: &Mutex<Vec<RecordedNotice>>) -> Vec<RecordedNotice> {
    std::mem::take(&mut *notices.lock().unwrap())
}

fn create(path: &Path) -> Event {
    Event::new(EventKind::Create(CreateKind::File)).add_path(path.to_path_buf())
}

#[test]
fn windows_modification_preserves_names_but_renames_and_unknown_events_do_not() {
    assert!(!changes_names(EventKind::Modify(ModifyKind::Any), true));
    assert!(changes_names(EventKind::Modify(ModifyKind::Any), false));
    for kind in [
        EventKind::Any,
        EventKind::Other,
        EventKind::Create(CreateKind::Any),
        EventKind::Remove(notify::event::RemoveKind::Any),
        EventKind::Modify(ModifyKind::Name(notify::event::RenameMode::Any)),
    ] {
        assert!(changes_names(kind, true), "{kind:?} must invalidate names");
    }
}

#[cfg(windows)]
#[test]
fn root_modification_received_before_activation_is_delivered_if_activation_wins() {
    for mode in [Mode::Direct, Mode::Recursive] {
        let root = PathBuf::from(r"C:\registration\racing");
        let notices = Arc::new(Mutex::new(Vec::new()));
        let received = Arc::clone(&notices);
        let source = Source::new(
            HashSet::from([root.clone()]),
            Spelled::default(),
            mode,
            Arc::new(move |notice| received.lock().unwrap().push(notice)),
        );
        // The callback captured its receipt state, but activation completed
        // before classification/defer_change. Exercise that exact ordering.
        let receipt_state = source.state.load(Ordering::Acquire);
        assert_eq!(source.activate(), Some(false));
        source.event_received(
            Ok(Event::new(EventKind::Modify(ModifyKind::Any)).add_path(root.clone())),
            receipt_state,
        );
        let delivered = notices.lock().unwrap();
        assert!(
            matches!(delivered.as_slice(), [Notice::Changed { path, names: true }] if path == &root)
        );
        drop(delivered);
        notices.lock().unwrap().clear();
        source.retire();
        source.event_received(
            Ok(Event::new(EventKind::Modify(ModifyKind::Any)).add_path(root)),
            receipt_state,
        );
        assert!(notices.lock().unwrap().is_empty());
    }
}

#[cfg(windows)]
#[test]
fn windows_root_modification_during_registration_preserves_coverage_and_catches_up() {
    let root = PathBuf::from(r"C:\registration\quiet");
    let mut fixture = fixture(Mode::Direct);
    fixture.native.event_during_watch_once(
        root.parent().unwrap(),
        Event::new(EventKind::Modify(ModifyKind::Any)).add_path(root.clone()),
    );
    fixture.observation.add(&root, true).unwrap();
    assert!(fixture.observation.healthy(&root));
    assert_eq!(
        take_notices(&fixture.notices),
        vec![
            RecordedNotice::Invalidated(vec![root.clone()]),
            RecordedNotice::Restored {
                roots: vec![root.clone()],
                refresh: true
            },
        ]
    );

    let generation = fixture.native.latest_generation();
    fixture.native.emit(
        generation,
        Ok(Event::new(EventKind::Modify(ModifyKind::Any)).add_path(root.clone())),
    );
    assert!(take_notices(&fixture.notices).is_empty());
    assert!(fixture.observation.healthy(&root));
    fixture.native.emit(
        generation,
        Ok(Event::new(EventKind::Modify(ModifyKind::Any)).add_path(root.join("file.txt"))),
    );
    assert_eq!(
        take_notices(&fixture.notices),
        vec![RecordedNotice::Changed {
            path: root.clone(),
            names: false
        },]
    );
    fixture.native.emit(
        generation,
        Ok(Event::new(EventKind::Modify(ModifyKind::Name(
            notify::event::RenameMode::From,
        )))
        .add_path(root.clone())),
    );
    assert_eq!(
        take_notices(&fixture.notices),
        vec![RecordedNotice::Lost(vec![root]), RecordedNotice::Wake,]
    );
}

#[test]
fn errors_pathless_events_and_rescans_fail_closed_recover_and_ignore_stale_callbacks() {
    let root = PathBuf::from("/watched");
    let mut fixture = fixture(Mode::Direct);
    fixture.observation.add(&root, true).unwrap();
    take_notices(&fixture.notices);

    let faults = [
        Err(Error::generic("native callback failed")),
        Ok(Event::new(EventKind::Other)),
        Ok(Event::new(EventKind::Any)
            .add_path(root.join("rescan"))
            .set_flag(notify::event::Flag::Rescan)),
    ];
    for fault in faults {
        let stale_generation = fixture.native.latest_generation();
        fixture.native.emit(stale_generation, fault);
        assert!(!fixture.observation.healthy(&root));
        assert!(fixture.observation.needs_work());
        assert_eq!(
            take_notices(&fixture.notices),
            vec![
                RecordedNotice::Lost(vec![root.clone()]),
                RecordedNotice::Wake
            ]
        );

        fixture
            .observation
            .maintain(Instant::now() + Duration::from_secs(60));
        assert!(fixture.observation.healthy(&root));
        assert_eq!(
            take_notices(&fixture.notices),
            vec![
                RecordedNotice::Invalidated(vec![root.clone()]),
                RecordedNotice::Restored {
                    roots: vec![root.clone()],
                    refresh: true,
                },
            ]
        );

        fixture
            .native
            .emit(stale_generation, Ok(create(&root.join("stale"))));
        assert!(take_notices(&fixture.notices).is_empty());
    }
}

#[test]
fn callback_fault_during_registration_rejects_coverage_then_recovers() {
    let root = PathBuf::from("/registration/root");
    let mut fixture = fixture(Mode::Direct);
    fixture
        .native
        .error_during_watch_once(root.parent().unwrap());

    assert!(fixture.observation.add(&root, true).is_err());
    assert!(!fixture.observation.healthy(&root));
    assert!(fixture.observation.needs_work());
    let stale_generation = fixture.native.latest_generation();
    assert!(fixture.native.registrations(stale_generation).is_empty());
    assert_eq!(take_notices(&fixture.notices), vec![RecordedNotice::Wake]);

    fixture
        .observation
        .maintain(Instant::now() + Duration::from_secs(60));
    assert!(fixture.observation.healthy(&root));
    assert_eq!(
        take_notices(&fixture.notices),
        vec![
            RecordedNotice::Invalidated(vec![root.clone()]),
            RecordedNotice::Restored {
                roots: vec![root.clone()],
                refresh: true,
            },
        ]
    );
    fixture
        .native
        .emit(stale_generation, Ok(create(&root.join("stale"))));
    assert!(take_notices(&fixture.notices).is_empty());
}

#[test]
fn relevant_callback_during_initial_registration_requires_a_refresh() {
    let root = PathBuf::from("/registration/dirty");
    let mut fixture = fixture(Mode::Direct);
    fixture
        .native
        .event_during_watch_once(&root, create(&root.join("created-during-watch")));

    fixture.observation.add(&root, true).unwrap();
    assert!(fixture.observation.healthy(&root));
    assert!(take_notices(&fixture.notices).iter().any(|notice| {
        matches!(notice, RecordedNotice::Restored { roots, refresh: true } if roots == &vec![root.clone()])
    }));
}

#[test]
fn direct_roots_share_the_parent_role_and_final_release_cleans_every_registration() {
    let left = PathBuf::from("/shared/left");
    let right = PathBuf::from("/shared/right");
    let parent = PathBuf::from("/shared");
    let lone = PathBuf::from("/other/only");
    let lone_parent = PathBuf::from("/other");
    let mut fixture = fixture(Mode::Direct);
    fixture.observation.add(&left, true).unwrap();
    fixture.observation.add(&right, true).unwrap();
    fixture.observation.add(&lone, true).unwrap();
    let generation = fixture.native.latest_generation();

    assert_eq!(
        fixture.native.registrations(generation),
        HashMap::from([
            (parent.clone(), RecursiveMode::NonRecursive),
            (left.clone(), RecursiveMode::NonRecursive),
            (right.clone(), RecursiveMode::NonRecursive),
            (lone_parent.clone(), RecursiveMode::NonRecursive),
            (lone.clone(), RecursiveMode::NonRecursive),
        ])
    );
    assert_eq!(
        fixture
            .native
            .operations()
            .iter()
            .filter(|operation| {
                **operation
                    == NativeOperation::Watch(
                        generation,
                        parent.clone(),
                        RecursiveMode::NonRecursive,
                    )
            })
            .count(),
        1
    );

    fixture.observation.remove(&lone).unwrap();
    let registrations = fixture.native.registrations(generation);
    assert!(!registrations.contains_key(&lone));
    assert!(!registrations.contains_key(&lone_parent));
    assert!(registrations.contains_key(&left));
    assert!(registrations.contains_key(&right));
    assert!(registrations.contains_key(&parent));

    fixture.observation.remove(&left).unwrap();
    assert_eq!(
        fixture
            .native
            .registrations(generation)
            .keys()
            .cloned()
            .collect::<HashSet<_>>(),
        HashSet::from([parent, right.clone()])
    );
    fixture.observation.remove(&right).unwrap();
    assert!(fixture.native.registrations(generation).is_empty());
    assert!(fixture
        .native
        .operations()
        .contains(&NativeOperation::Drop(generation)));
    assert!(!fixture.observation.needs_work());
}

#[test]
fn missing_direct_root_recovers_without_disabling_its_healthy_sibling() {
    let healthy = PathBuf::from("/roots/healthy");
    let missing = PathBuf::from("/roots/missing");
    let mut fixture = fixture(Mode::Direct);
    fixture.observation.add(&healthy, true).unwrap();
    fixture.native.fail_watch_once(&missing, Failure::Missing);
    let start = Instant::now();

    assert!(fixture.observation.add(&missing, true).is_err());
    assert!(fixture.observation.healthy(&healthy));
    assert!(!fixture.observation.healthy(&missing));
    assert!(fixture.observation.needs_work());
    take_notices(&fixture.notices);
    let generation = fixture.native.latest_generation();
    fixture.native.emit(
        generation,
        Ok(
            Event::new(EventKind::Modify(ModifyKind::Data(DataChange::Any)))
                .add_path(healthy.join("file")),
        ),
    );
    assert_eq!(
        take_notices(&fixture.notices),
        vec![RecordedNotice::Changed {
            path: healthy.clone(),
            names: false,
        }]
    );

    fixture.observation.maintain(start);
    assert!(!fixture.observation.healthy(&missing));
    fixture
        .observation
        .maintain(start + Duration::from_secs(60));
    assert!(fixture.observation.healthy(&healthy));
    assert!(fixture.observation.healthy(&missing));
    assert_eq!(fixture.native.latest_generation(), generation);
    assert_eq!(
        take_notices(&fixture.notices),
        vec![
            RecordedNotice::Invalidated(vec![missing.clone()]),
            RecordedNotice::Restored {
                roots: vec![missing],
                refresh: true,
            },
        ]
    );
}

#[test]
fn recursive_watch_failures_recover_siblings_then_retry_only_the_failed_root() {
    for failure in [Failure::Generic, Failure::Missing] {
        let healthy = PathBuf::from("/recursive/healthy");
        let failed = PathBuf::from("/recursive/failed");
        let mut fixture = fixture(Mode::Recursive);
        fixture.observation.add(&healthy, true).unwrap();
        fixture.native.fail_watch_once(&failed, failure);
        fixture.native.fail_watch_once(&failed, failure);
        let start = Instant::now();

        assert!(fixture.observation.add(&failed, true).is_err());
        assert!(!fixture.observation.healthy(&healthy));
        fixture
            .observation
            .maintain(start + Duration::from_secs(60));
        assert!(fixture.observation.healthy(&healthy));
        assert!(!fixture.observation.healthy(&failed));
        assert!(fixture.observation.needs_work());
        let partial_generation = fixture.native.latest_generation();
        take_notices(&fixture.notices);

        fixture
            .observation
            .maintain(start + Duration::from_secs(120));
        assert!(fixture.observation.healthy(&healthy));
        assert!(fixture.observation.healthy(&failed));
        assert_eq!(fixture.native.latest_generation(), partial_generation);
        let retry_notices = take_notices(&fixture.notices);
        assert!(retry_notices.iter().any(|notice| {
            matches!(notice, RecordedNotice::Restored { roots, refresh: true } if roots == &vec![failed.clone()])
        }));
        assert!(!retry_notices.iter().any(|notice| {
            matches!(notice, RecordedNotice::Lost(_))
                || matches!(notice, RecordedNotice::Restored { roots, .. } if roots.contains(&healthy))
        }));
    }
}

#[test]
fn recursive_recovery_excludes_multiple_failed_roots_without_rewalking_healthy_trees() {
    let healthy = [
        PathBuf::from("/recursive-many/a-healthy"),
        PathBuf::from("/recursive-many/c-healthy"),
    ];
    let failed = [
        PathBuf::from("/recursive-many/b-failed"),
        PathBuf::from("/recursive-many/d-failed"),
    ];
    let mut fixture = fixture(Mode::Recursive);
    for root in healthy.iter().chain(failed.iter()) {
        fixture.observation.add(root, true).unwrap();
    }
    let old_generation = fixture.native.latest_generation();
    take_notices(&fixture.notices);
    for root in &failed {
        fixture.native.fail_watch_once(root, Failure::Generic);
    }

    fixture.native.emit(
        old_generation,
        Err(Error::generic("force multi-root recovery")),
    );
    take_notices(&fixture.notices);
    let operation_start = fixture.native.operations().len();
    fixture
        .observation
        .maintain(Instant::now() + Duration::from_secs(60));

    for root in &healthy {
        assert!(fixture.observation.healthy(root));
    }
    for root in &failed {
        assert!(!fixture.observation.healthy(root));
    }
    assert_eq!(
        take_notices(&fixture.notices),
        vec![
            RecordedNotice::Invalidated(healthy.to_vec()),
            RecordedNotice::Restored {
                roots: healthy.to_vec(),
                refresh: true,
            },
            RecordedNotice::Wake,
        ]
    );

    let operations = fixture.native.operations();
    let recovery = &operations[operation_start..];
    for root in &healthy {
        let attempts = recovery
            .iter()
            .filter(|operation| {
                matches!(operation, NativeOperation::Watch(_, path, RecursiveMode::Recursive) if path == root)
            })
            .count();
        assert!((1..=2).contains(&attempts));
    }
    assert!(!recovery
        .iter()
        .any(|operation| matches!(operation, NativeOperation::Unwatch(_, _))));

    let final_generation = fixture.native.latest_generation();
    let discarded: Vec<_> = recovery
        .iter()
        .filter_map(|operation| match operation {
            NativeOperation::Factory(generation) if *generation != final_generation => {
                Some(*generation)
            }
            _ => None,
        })
        .collect();
    assert_eq!(discarded.len(), failed.len());
    for generation in &discarded {
        assert!(recovery.contains(&NativeOperation::Drop(*generation)));
        fixture
            .native
            .emit(*generation, Err(Error::generic("late discarded error")));
    }
    assert!(take_notices(&fixture.notices).is_empty());
    for root in &healthy {
        assert!(fixture.observation.healthy(root));
    }
}

#[test]
fn factory_failure_obeys_backoff_and_recovers_without_accepting_stale_callbacks() {
    let root = PathBuf::from("/factory/root");
    let mut fixture = fixture(Mode::Direct);
    fixture.native.fail_factory_once(Failure::Generic);
    assert!(fixture.observation.add(&root, true).is_err());
    assert_eq!(fixture.native.generation_count(), 1);
    assert!(!fixture.observation.healthy(&root));
    let observed = Instant::now();
    let deadline = fixture.observation.next_work_at(observed).unwrap();
    assert!(deadline > observed);
    fixture
        .observation
        .maintain(deadline.checked_sub(Duration::from_nanos(1)).unwrap());
    assert_eq!(fixture.native.generation_count(), 1);

    fixture.observation.maintain(deadline);
    assert_eq!(fixture.native.generation_count(), 2);
    assert!(fixture.observation.healthy(&root));
    take_notices(&fixture.notices);
    fixture.native.emit(0, Ok(create(&root.join("stale"))));
    assert!(take_notices(&fixture.notices).is_empty());
}

#[test]
fn removing_an_overlapping_recursive_root_rebuilds_survivors_with_a_fresh_generation() {
    let parent = PathBuf::from("/recursive");
    let child = parent.join("child");
    let mut fixture = fixture(Mode::Recursive);
    fixture.observation.add(&parent, true).unwrap();
    fixture.observation.add(&child, true).unwrap();
    let old_generation = fixture.native.latest_generation();
    take_notices(&fixture.notices);

    fixture.observation.remove(&parent).unwrap();
    let new_generation = fixture.native.latest_generation();
    assert_ne!(old_generation, new_generation);
    assert!(fixture.native.registrations(old_generation).is_empty());
    assert_eq!(
        fixture.native.registrations(new_generation),
        HashMap::from([(child.clone(), RecursiveMode::Recursive)])
    );
    assert_eq!(
        take_notices(&fixture.notices),
        vec![
            RecordedNotice::Lost(vec![child.clone()]),
            RecordedNotice::Wake,
            RecordedNotice::Invalidated(vec![child.clone()]),
            RecordedNotice::Restored {
                roots: vec![child.clone()],
                refresh: false,
            },
        ]
    );

    fixture
        .native
        .emit(old_generation, Ok(create(&child.join("stale"))));
    assert!(take_notices(&fixture.notices).is_empty());
    let fresh = child.join("fresh");
    fixture.native.emit(new_generation, Ok(create(&fresh)));
    assert_eq!(
        take_notices(&fixture.notices),
        vec![RecordedNotice::Changed {
            path: fresh,
            names: true,
        }]
    );
}

#[test]
fn incremental_recursive_add_does_not_invalidate_unchanged_coverage() {
    let root = PathBuf::from("/recursive/root");
    let added = root.join("nested");
    let mut fixture = fixture(Mode::Recursive);
    fixture.observation.add(&root, true).unwrap();
    let generation = fixture.native.latest_generation();
    take_notices(&fixture.notices);

    fixture.observation.add(&added, true).unwrap();
    assert_eq!(fixture.native.latest_generation(), generation);
    assert!(fixture.observation.healthy(&root));
    assert!(fixture.observation.healthy(&added));
    assert_eq!(
        take_notices(&fixture.notices),
        vec![
            RecordedNotice::Invalidated(vec![added.clone()]),
            RecordedNotice::Restored {
                roots: vec![added],
                refresh: false,
            },
        ]
    );
}

#[test]
fn final_recursive_release_retires_callbacks_and_drops_native_state() {
    let root = PathBuf::from("/recursive/final");
    let mut fixture = fixture(Mode::Recursive);
    fixture.observation.add(&root, true).unwrap();
    let generation = fixture.native.latest_generation();
    take_notices(&fixture.notices);

    fixture.observation.remove(&root).unwrap();
    assert!(!fixture.observation.healthy(&root));
    assert!(!fixture.observation.needs_work());
    assert!(fixture.native.registrations(generation).is_empty());
    fixture
        .native
        .emit(generation, Ok(create(&root.join("stale"))));
    assert!(take_notices(&fixture.notices).is_empty());
}

#[test]
fn direct_data_and_metadata_changes_refresh_while_access_is_ignored() {
    let root = PathBuf::from("/direct");
    let file = root.join("file");
    let mut fixture = fixture(Mode::Direct);
    fixture.observation.add(&root, true).unwrap();
    let generation = fixture.native.latest_generation();
    take_notices(&fixture.notices);

    fixture.native.emit(
        generation,
        Ok(
            Event::new(EventKind::Modify(ModifyKind::Data(DataChange::Content)))
                .add_path(file.clone()),
        ),
    );
    fixture.native.emit(
        generation,
        Ok(Event::new(EventKind::Modify(ModifyKind::Metadata(
            MetadataKind::WriteTime,
        )))
        .add_path(file.clone())),
    );
    fixture.native.emit(
        generation,
        Ok(Event::new(EventKind::Access(AccessKind::Read)).add_path(file)),
    );
    assert_eq!(
        take_notices(&fixture.notices),
        vec![
            RecordedNotice::Changed {
                path: root.clone(),
                names: false,
            },
            RecordedNotice::Changed {
                path: root,
                names: false,
            },
        ]
    );
}

#[test]
fn callbacks_complete_while_the_outer_observation_lock_is_held() {
    let root = PathBuf::from("/nonblocking");
    let native = NativeHarness::default();
    let (send, receive) = mpsc::channel();
    let notify: Notify = Arc::new(move |notice| {
        let _ = send.send(recorded(notice));
    });
    let observation = Arc::new(Mutex::new(Observation::new(
        Mode::Direct,
        native.factory(),
        notify,
    )));
    observation.lock().unwrap().add(&root, true).unwrap();
    while receive.try_recv().is_ok() {}
    let generation = native.latest_generation();

    let guard = observation.lock().unwrap();
    let callback = native.0.lock().unwrap().callbacks[&generation].clone();
    let changed = root.clone();
    let thread = std::thread::spawn(move || {
        (callback.lock().unwrap())(Ok(create(&changed.join("file"))));
    });
    assert_eq!(
        receive.recv_timeout(Duration::from_secs(1)).unwrap(),
        RecordedNotice::Changed {
            path: root,
            names: true,
        }
    );
    thread.join().unwrap();
    drop(guard);
}

#[test]
fn native_receipts_acknowledge_only_paths_whose_invalidation_was_delivered() {
    let root = PathBuf::from("/receipt-multi-path");
    let a = root.join("a");
    let b = root.join("b");
    let receipt_a = subscribe_changes(&a, Mode::Recursive);
    let receipt_b = subscribe_changes(&b, Mode::Recursive);
    let delivered = Arc::new(Mutex::new(Vec::new()));
    let output = delivered.clone();
    let source_slot = Arc::new(Mutex::new(std::sync::Weak::<Source>::new()));
    let slot = source_slot.clone();
    let source = Source::new(
        HashSet::from([root]),
        Spelled::default(),
        Mode::Recursive,
        Arc::new(move |notice| {
            if let Notice::Changed { path, .. } = notice {
                output.lock().unwrap().push(path);
                // Another native callback can fault this source between deliveries.
                slot.lock().unwrap().upgrade().unwrap().fault();
            }
        }),
    );
    *source_slot.lock().unwrap() = Arc::downgrade(&source);
    source.activate().unwrap();
    source.event(Ok(Event::new(EventKind::Create(CreateKind::File))
        .add_path(a.clone())
        .add_path(b.clone())));
    let delivered = delivered.lock().unwrap();
    assert_eq!(delivered.len(), 1);
    assert_eq!(
        receipt_a.receiver.try_recv().is_ok(),
        delivered.contains(&a)
    );
    assert_eq!(
        receipt_b.receiver.try_recv().is_ok(),
        delivered.contains(&b)
    );
}

#[test]
fn native_receipts_reject_unrelated_paths_modes_and_pre_write_observations() {
    let path = PathBuf::from("/receipt-specific-write/file");
    let receipt = subscribe_changes(&path, Mode::Recursive);
    let earlier = Instant::now();
    record_change(Mode::Direct, std::slice::from_ref(&path), earlier);
    record_change(
        Mode::Recursive,
        &[path.with_file_name("unrelated")],
        earlier,
    );
    assert!(receipt.receiver.try_recv().is_err());
    record_change(Mode::Recursive, std::slice::from_ref(&path), earlier);
    let write_started = Instant::now();
    record_change(Mode::Recursive, std::slice::from_ref(&path), write_started);
    receipt.wait_after(write_started);
    assert!(
        receipt.receiver.try_recv().is_err(),
        "the stale receipt must have been discarded before accepting the specific write"
    );
}

#[test]
fn acknowledgement_wait_returns_on_the_first_observation_at_or_after_the_write() {
    let (sender, receiver) = mpsc::channel();
    let write_started = Instant::now() + Duration::from_secs(1);
    sender
        .send(Instant::now())
        .expect("stale observation delivered");
    sender
        .send(write_started)
        .expect("fresh observation delivered");
    wait_for_acknowledgement(&receiver, write_started, Duration::from_millis(50));
}

#[test]
#[should_panic(
    expected = "specific filesystem write was not acknowledged by recursive observation"
)]
fn acknowledgement_wait_ignores_pre_write_observations_until_the_hang_guard() {
    let (sender, receiver) = mpsc::channel();
    let write_started = Instant::now() + Duration::from_secs(1);
    sender
        .send(Instant::now())
        .expect("stale observation delivered");
    wait_for_acknowledgement(&receiver, write_started, Duration::from_millis(50));
}

#[test]
#[should_panic(
    expected = "specific filesystem write was not acknowledged by recursive observation"
)]
fn never_acknowledged_write_panics_at_the_hang_guard() {
    let (_sender, receiver) = mpsc::channel::<Instant>();
    wait_for_acknowledgement(&receiver, Instant::now(), Duration::from_millis(10));
}

#[test]
fn wait_after_accepts_an_acknowledgement_delayed_past_the_old_five_second_guard() {
    let path = PathBuf::from("/receipt-delayed-acknowledgement");
    let receipt = subscribe_changes(&path, Mode::Recursive);
    let write_started = Instant::now();
    let delayed = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(6));
        record_change(Mode::Recursive, std::slice::from_ref(&path), Instant::now());
    });
    receipt.wait_after(write_started);
    delayed.join().expect("delayed observation thread");
}

#[test]
fn recursive_failed_install_rebuild_respects_retry_deadline() {
    let healthy = PathBuf::from("/retry/healthy");
    let failed = PathBuf::from("/retry/failed");
    let mut fixture = fixture(Mode::Recursive);
    fixture.observation.add(&healthy, true).unwrap();
    fixture.native.exhaust_watch_limit_once(&failed);
    assert!(fixture.observation.add(&failed, true).is_err());
    let now = Instant::now();
    fixture.observation.maintain(now);
    assert!(fixture.observation.healthy(&healthy));
    assert!(!fixture.observation.healthy(&failed));
    assert_eq!(
        fixture.native.watch_count(&failed),
        1,
        "discarding partial coverage must not bypass the failed root's backoff"
    );
    fixture.observation.maintain(now + Duration::from_secs(60));
    assert!(fixture.observation.healthy(&failed));
    assert_eq!(fixture.native.watch_count(&failed), 2);
}

/// PLAT-2: inotify keeps one watch per inode in an instance. A folder and a
/// symlink to it, registered as two spellings, shared one watch: only the
/// spelling added last heard, and removing either ended the other's watch.
#[cfg(target_os = "linux")]
mod aliased_spellings {
    use super::*;

    fn real_watcher() -> Factory {
        Box::new(|callback| {
            Ok(Box::new(notify::recommended_watcher(callback)?) as Box<dyn notify::Watcher + Send>)
        })
    }

    /// Waits until every `spelling` hears a change.
    fn heard(changes: &mpsc::Receiver<PathBuf>, spellings: &[&Path], what: &str) {
        let mut waiting: HashSet<&Path> = spellings.iter().copied().collect();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !waiting.is_empty() {
            let left = deadline.saturating_duration_since(Instant::now());
            match changes.recv_timeout(left) {
                Ok(path) => {
                    waiting.remove(path.as_path());
                }
                Err(_) => panic!("{what}: {waiting:?} heard nothing"),
            }
        }
    }

    #[test]
    fn a_folder_and_a_symlink_to_it_both_hear_changes_and_outlive_each_other() {
        for drop_link_first in [true, false] {
            let base = tempfile::tempdir().unwrap();
            let real = base.path().join("real");
            std::fs::create_dir(&real).unwrap();
            let link = base.path().join("link");
            std::os::unix::fs::symlink(&real, &link).unwrap();
            let (sender, changes) = mpsc::channel();
            let sender = Mutex::new(sender);
            let notify: Notify = Arc::new(move |notice| {
                if let Notice::Changed { path, .. } = notice {
                    let _ = sender.lock().unwrap().send(path);
                }
            });
            let mut observation = Observation::new(Mode::Direct, real_watcher(), notify);
            observation.add(&real, false).unwrap();
            observation.add(&link, false).unwrap();
            assert!(observation.healthy(&real) && observation.healthy(&link));

            std::fs::write(real.join("first"), b"1").unwrap();
            heard(&changes, &[&real, &link], "both spellings");

            let (dropped, kept) = if drop_link_first {
                (&link, &real)
            } else {
                (&real, &link)
            };
            observation.remove(dropped).unwrap();
            assert!(!observation.healthy(dropped) && observation.healthy(kept));
            while changes.try_recv().is_ok() {}
            std::fs::write(real.join("second"), b"2").unwrap();
            heard(&changes, &[kept.as_path()], "the spelling still registered");
        }
    }

    /// The symlink's own name lives in its parent, not at its target: its
    /// removal must still be reported for the spelling through it.
    #[test]
    fn removing_a_symlink_root_is_reported_for_its_spelling() {
        let base = tempfile::tempdir().unwrap();
        let real = base.path().join("real");
        std::fs::create_dir(&real).unwrap();
        let link = base.path().join("elsewhere").join("link");
        std::fs::create_dir(link.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let (sender, lost) = mpsc::channel();
        let sender = Mutex::new(sender);
        let notify: Notify = Arc::new(move |notice| {
            if let Notice::Lost(roots) = notice {
                let _ = sender.lock().unwrap().send(roots);
            }
        });
        let mut observation = Observation::new(Mode::Direct, real_watcher(), notify);
        observation.add(&real, false).unwrap();
        observation.add(&link, false).unwrap();

        std::fs::remove_file(&link).unwrap();
        let roots = lost
            .recv_timeout(Duration::from_secs(5))
            .expect("the symlink's removal was not reported");
        assert!(roots.contains(&link), "{roots:?}");
    }

    enum Heard {
        Changed(PathBuf),
        Lost(Vec<PathBuf>),
        Restored(Vec<PathBuf>),
        Other,
    }

    fn observe_direct(root: &Path) -> (Observation, mpsc::Receiver<Heard>) {
        let (sender, heard) = mpsc::channel();
        let sender = Mutex::new(sender);
        let notify: Notify = Arc::new(move |notice| {
            let heard = match notice {
                Notice::Changed { path, .. } => Heard::Changed(path),
                Notice::Restored { roots, .. } => Heard::Restored(roots),
                Notice::Lost(roots) => Heard::Lost(roots),
                _ => Heard::Other,
            };
            let _ = sender.lock().unwrap().send(heard);
        });
        let mut observation = Observation::new(Mode::Direct, real_watcher(), notify);
        observation.add(root, false).unwrap();
        while heard.try_recv().is_ok() {} // the registration's own notices
        (observation, heard)
    }

    /// Drives `maintain` (the app's flush thread does on Wake) until the
    /// fault raised by the link's own entry has been rebuilt.
    fn recover(observation: &mut Observation, heard: &mpsc::Receiver<Heard>, root: &Path) {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut lost = false;
        loop {
            observation.maintain(Instant::now());
            while let Ok(notice) = heard.try_recv() {
                match notice {
                    Heard::Lost(roots) => lost |= roots.iter().any(|r| r == root),
                    Heard::Restored(roots) if lost && roots.iter().any(|r| r == root) => {
                        std::thread::sleep(Duration::from_millis(200));
                        while heard.try_recv().is_ok() {}
                        return;
                    }
                    _ => {}
                }
            }
            assert!(
                Instant::now() < deadline,
                "no rebuild after the link changed"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// #2140: the key was resolved once, so a retargeted link kept watching
    /// its old target.
    #[test]
    fn a_retargeted_symlink_root_hears_its_new_target() {
        let base = tempfile::tempdir().unwrap();
        let (old, new) = (base.path().join("old"), base.path().join("new"));
        std::fs::create_dir(&old).unwrap();
        std::fs::create_dir(&new).unwrap();
        let link = base.path().join("link");
        std::os::unix::fs::symlink(&old, &link).unwrap();
        let (mut observation, heard) = observe_direct(&link);

        // `ln -sfn new link`: a new link renamed over the old one.
        let staged = base.path().join("link.tmp");
        std::os::unix::fs::symlink(&new, &staged).unwrap();
        std::fs::rename(&staged, &link).unwrap();
        recover(&mut observation, &heard, &link);

        std::fs::write(new.join("file"), b"1").unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match heard.recv_timeout(left) {
                Ok(Heard::Changed(path)) if path == link => return,
                Ok(_) => {}
                Err(_) => panic!("a change in the link's new target was never reported"),
            }
        }
    }

    /// #2140: the frozen key (the still-existing target) was installed again,
    /// so a deleted link stayed covered.
    #[test]
    fn a_deleted_symlink_root_is_not_still_covered_after_rebuild() {
        let base = tempfile::tempdir().unwrap();
        let real = base.path().join("real");
        std::fs::create_dir(&real).unwrap();
        let link = base.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let (mut observation, heard) = observe_direct(&link);
        std::fs::remove_file(&link).unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            observation.maintain(Instant::now());
            while heard.try_recv().is_ok() {}
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(
            !observation.healthy(&link),
            "a deleted symlink root is still reported healthy"
        );
    }
}
