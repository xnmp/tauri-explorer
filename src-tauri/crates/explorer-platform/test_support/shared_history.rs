use super::{
    model::{Collection, CommandAccesses, Mutation, RecentEntry, Seed},
    store,
};
use std::{path::Path, process::Command};
fn recent(key: &str, time: f64) -> Mutation {
    Mutation::Recent {
        key: key.into(),
        entry: RecentEntry {
            name: key.into(),
            path: key.into(),
            kind: "file".into(),
            timestamp: time,
            revision: 0,
        },
    }
}
#[test]
fn separate_connections_keep_updates_and_seed_import_is_one_time() {
    let directory = tempfile::tempdir().unwrap();
    let database = directory.path().join("history.sqlite");
    store::access(&database,Some(serde_json::from_str(r#"{"recent":[{"key":"/legacy","entry":{"name":"legacy","path":"/legacy","kind":"file","timestamp":1}}],"frecency":[]}"#).unwrap()),None).unwrap();
    store::access(&database, None, Some(recent("/new", 2.0))).unwrap();
    let snapshot = store::access(&database, Some(Seed::default()), None).unwrap();
    assert_eq!(
        snapshot
            .recent
            .iter()
            .map(|entry| entry.path.as_str())
            .collect::<Vec<_>>(),
        vec!["/new", "/legacy"]
    );
    store::access(
        &database,
        None,
        Some(Mutation::Clear {
            collection: Collection::Recent,
        }),
    )
    .unwrap();
    let stale_seed=serde_json::from_str(r#"{"recent":[{"key":"/legacy","entry":{"name":"legacy","path":"/legacy","kind":"file","timestamp":1}}],"frecency":[]}"#).unwrap();
    assert!(store::access(&database, Some(stale_seed), None)
        .unwrap()
        .recent
        .is_empty());
}
#[test]
fn invalid_operations_roll_back_and_frequency_retains_contracts() {
    let directory = tempfile::tempdir().unwrap();
    let database = directory.path().join("history.sqlite");
    for time in 1..=12 {
        store::access(
            &database,
            None,
            Some(Mutation::Access {
                key: "/dir".into(),
                path: "/dir".into(),
                timestamp: f64::from(time),
            }),
        )
        .unwrap();
    }
    let snapshot = store::access(&database, None, None).unwrap();
    assert_eq!(
        snapshot.frecency[0].accesses,
        (3..=12).map(f64::from).collect::<Vec<_>>()
    );
    assert!(store::access(
        &database,
        None,
        Some(Mutation::Access {
            key: "/bad".into(),
            path: "/bad".into(),
            timestamp: f64::NAN
        })
    )
    .is_err());
    assert_eq!(store::access(&database, None, None).unwrap(), snapshot);
    let snapshot = store::access(
        &database,
        None,
        Some(Mutation::Downvote {
            key: "/dir".into(),
            dismiss: true,
        }),
    )
    .unwrap();
    assert_eq!(snapshot.frecency[0].accesses, vec![3.0, 4.0, 5.0, 6.0, 7.0]);
    assert!(snapshot.frecency[0].dismissed_from_recent);
    let snapshot = store::access(
        &database,
        None,
        Some(Mutation::Access {
            key: "/dir".into(),
            path: "/dir".into(),
            timestamp: 13.0,
        }),
    )
    .unwrap();
    assert!(!snapshot.frecency[0].dismissed_from_recent);
}
#[test]
fn history_bounds_survive_many_writes() {
    let directory = tempfile::tempdir().unwrap();
    let database = directory.path().join("history.sqlite");
    for index in 0..210 {
        let key = format!("/{index}");
        store::access(&database, None, Some(recent(&key, f64::from(index)))).unwrap();
        store::access(
            &database,
            None,
            Some(Mutation::Access {
                key: key.clone(),
                path: key,
                timestamp: f64::from(index),
            }),
        )
        .unwrap();
    }
    let snapshot = store::access(&database, None, None).unwrap();
    assert_eq!(snapshot.recent.len(), 50);
    assert_eq!(snapshot.frecency.len(), 200);
    assert_eq!(snapshot.recent[0].path, "/209");
}
#[test]
#[ignore = "spawned by the cross-process history contract"]
fn process_client() {
    let database = std::env::var("TAURI_HISTORY_TEST_DATABASE").unwrap();
    let mode = std::env::var("TAURI_HISTORY_TEST_MODE").unwrap();
    if mode == "read" {
        println!(
            "HISTORY_SNAPSHOT:{}",
            serde_json::to_string(
                &store::access(Path::new(&database), Some(Seed::default()), None).unwrap()
            )
            .unwrap()
        );
        return;
    }
    for index in 0..10 {
        let key = format!("/{mode}/{index}");
        store::access(
            Path::new(&database),
            None,
            Some(recent(&key, f64::from(index))),
        )
        .unwrap();
        store::access(
            Path::new(&database),
            None,
            Some(Mutation::Access {
                key: key.clone(),
                path: key.clone(),
                timestamp: f64::from(index),
            }),
        )
        .unwrap();
        store::record_command_access(Path::new(&database), key, f64::from(index)).unwrap();
    }
}
#[test]
fn independent_processes_observe_changes_without_losing_concurrent_writes() {
    let directory = tempfile::tempdir().unwrap();
    let database = directory.path().join("history.sqlite");
    store::access(&database, Some(Seed::default()), None).unwrap();
    let mut children = vec![];
    for mode in ["source", "picker"] {
        children.push(
            Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "shared_history::tests::process_client",
                    "--ignored",
                    "--nocapture",
                ])
                .env("TAURI_HISTORY_TEST_DATABASE", &database)
                .env("TAURI_HISTORY_TEST_MODE", mode)
                .spawn()
                .unwrap(),
        );
    }
    for child in &mut children {
        assert!(child.wait().unwrap().success());
    }
    let output = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "shared_history::tests::process_client",
            "--ignored",
            "--nocapture",
        ])
        .env("TAURI_HISTORY_TEST_DATABASE", &database)
        .env("TAURI_HISTORY_TEST_MODE", "read")
        .output()
        .unwrap();
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    let json = text
        .split("HISTORY_SNAPSHOT:")
        .nth(1)
        .unwrap()
        .lines()
        .next()
        .unwrap();
    let snapshot: super::model::Snapshot = serde_json::from_str(json).unwrap();
    assert_eq!(snapshot.recent.len(), 20);
    assert_eq!(snapshot.frecency.len(), 20);
    assert_eq!(
        store::list_command_history(&database, vec![])
            .unwrap()
            .len(),
        20
    );
    for mode in ["source", "picker"] {
        assert!(snapshot
            .recent
            .iter()
            .any(|entry| entry.path == format!("/{mode}/9")));
    }
}

/// #2329: a write waits out another process's hold on a slow disk instead of
/// being lost as "database is locked".
#[test]
fn a_write_waits_for_a_lock_held_for_seconds() {
    let directory = tempfile::tempdir().unwrap();
    let database = directory.path().join("history.sqlite");
    store::access(&database, Some(Seed::default()), None).unwrap();
    let holder = rusqlite::Connection::open(&database).unwrap();
    holder.execute_batch("BEGIN IMMEDIATE").unwrap();
    let release = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(2500));
        holder.execute_batch("COMMIT").unwrap();
    });
    let written = store::access(&database, None, Some(recent("/file", 1.0)));
    release.join().unwrap();
    assert_eq!(written.unwrap().recent[0].path, "/file");
}

#[test]
fn stale_pruning_does_not_remove_reused_paths_even_with_the_same_timestamp() {
    let directory = tempfile::tempdir().unwrap();
    let database = directory.path().join("history.sqlite");
    let old = store::access(&database, None, Some(recent("/file", 1.0))).unwrap();
    let fresh = store::access(&database, None, Some(recent("/file", 1.0))).unwrap();
    assert_ne!(old.recent[0].revision, fresh.recent[0].revision);
    let snapshot = store::access(
        &database,
        None,
        Some(Mutation::Prune {
            collection: Collection::Recent,
            entries: vec![super::model::ObservedEntry {
                key: "/file".into(),
                revision: old.recent[0].revision,
            }],
        }),
    )
    .unwrap();
    assert_eq!(snapshot.recent, fresh.recent);
    let snapshot = store::access(
        &database,
        None,
        Some(Mutation::Prune {
            collection: Collection::Recent,
            entries: vec![super::model::ObservedEntry {
                key: "/file".into(),
                revision: fresh.recent[0].revision,
            }],
        }),
    )
    .unwrap();
    assert!(snapshot.recent.is_empty());
}
#[test]
fn database_path_lives_in_an_app_folder_that_access_creates() {
    let data = tempfile::tempdir().unwrap();
    let database = store::path_in(Some(data.path().join("missing").join("data"))).unwrap();
    assert_eq!(
        database,
        data.path()
            .join("missing")
            .join("data")
            .join("tauri-explorer")
            .join("history.sqlite")
    );
    assert!(database.parent().unwrap().is_dir());
    store::access(&database, None, Some(recent("/kept", 1.0))).unwrap();
    assert_eq!(
        store::access(&database, None, None).unwrap().recent[0].path,
        "/kept"
    );
    assert!(store::path_in(None).is_err());
}

fn command(id: &str, accesses: &[f64]) -> CommandAccesses {
    CommandAccesses {
        id: id.into(),
        accesses: accesses.to_vec(),
    }
}
#[test]
fn command_history_keeps_the_latest_ten_accesses_of_the_hundred_best_commands() {
    let directory = tempfile::tempdir().unwrap();
    let database = directory.path().join("history.sqlite");
    for time in 1..=12 {
        store::record_command_access(&database, "view.toggle".into(), f64::from(time)).unwrap();
    }
    assert_eq!(
        store::list_command_history(&database, vec![]).unwrap(),
        vec![command(
            "view.toggle",
            &(3..=12).map(f64::from).collect::<Vec<_>>()
        )]
    );
    const HOUR: f64 = 3_600_000.0;
    for index in 1..=100 {
        store::record_command_access(&database, format!("cmd.{index}"), f64::from(index) * HOUR)
            .unwrap();
    }
    let history = store::list_command_history(&database, vec![]).unwrap();
    assert_eq!(history.len(), 100);
    // Judged at t=100h, ten accesses at t~0 (score 10/101) outrank the single
    // access at t=1h (1/100), the lowest-scoring command, which is evicted.
    assert!(history.iter().any(|entry| entry.id == "view.toggle"));
    assert!(!history.iter().any(|entry| entry.id == "cmd.1"));
    assert!(history.iter().any(|entry| entry.id == "cmd.2"));
}
#[test]
fn invalid_command_accesses_roll_back() {
    let directory = tempfile::tempdir().unwrap();
    let database = directory.path().join("history.sqlite");
    store::record_command_access(&database, "kept".into(), 1.0).unwrap();
    for (id, time) in [
        ("", 2.0),
        ("bad\0id", 2.0),
        ("nan", f64::NAN),
        ("negative", -1.0),
    ] {
        assert!(store::record_command_access(&database, id.into(), time).is_err());
    }
    assert!(store::record_command_access(&database, "x".repeat(4097), 2.0).is_err());
    assert_eq!(
        store::list_command_history(&database, vec![]).unwrap(),
        vec![command("kept", &[1.0])]
    );
}
#[test]
fn legacy_command_history_imports_once_and_only_into_an_empty_store() {
    let directory = tempfile::tempdir().unwrap();
    let database = directory.path().join("history.sqlite");
    let mut legacy = vec![
        command("a", &(1..=12).map(f64::from).collect::<Vec<_>>()),
        command("", &[1.0]),
        command("no-valid-time", &[f64::INFINITY, -5.0]),
        command("b", &[f64::NAN, 4.0]),
    ];
    legacy.extend((0..120).map(|index| command(&format!("bulk.{index}"), &[1.0])));
    let imported = store::list_command_history(&database, legacy).unwrap();
    assert_eq!(imported.len(), 98);
    assert!(imported.contains(&command("a", &(3..=12).map(f64::from).collect::<Vec<_>>())));
    assert!(imported.contains(&command("b", &[4.0])));
    assert!(!imported
        .iter()
        .any(|entry| entry.id.is_empty() || entry.id == "no-valid-time"));
    // A second shell's legacy history arrives after the store has commands.
    assert_eq!(
        store::list_command_history(&database, vec![command("other", &[9.0])]).unwrap(),
        imported
    );
    // Recent-file and folder writes leave the command table alone.
    store::access(&database, None, Some(recent("/file", 1.0))).unwrap();
    assert_eq!(
        store::list_command_history(&database, vec![]).unwrap(),
        imported
    );
}
#[test]
fn a_store_with_command_history_ignores_any_seed() {
    let directory = tempfile::tempdir().unwrap();
    let database = directory.path().join("history.sqlite");
    store::record_command_access(&database, "native".into(), 5.0).unwrap();
    assert_eq!(
        store::list_command_history(&database, vec![command("legacy", &[1.0])]).unwrap(),
        vec![command("native", &[5.0])]
    );
}
