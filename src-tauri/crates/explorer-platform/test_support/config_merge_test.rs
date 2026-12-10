//! Per-key merge writes (#2093): included from `src/config_merge.rs`.

use super::*;
use serde_json::json;
use std::fs;
use tempfile::tempdir;

fn changes(set: Value, remove: &[&str]) -> ConfigChanges {
    ConfigChanges {
        set: set.as_object().cloned().unwrap_or_default(),
        remove: remove.iter().map(|k| k.to_string()).collect(),
        fill: Map::new(),
    }
}

fn read_json(path: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

fn no_temp_files(dir: &Path) -> bool {
    fs::read_dir(dir)
        .unwrap()
        .filter_map(Result::ok)
        .all(|e| !e.file_name().to_string_lossy().contains(".tmp-"))
}

#[test]
fn issue_2093_a_save_keeps_keys_it_did_not_change() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("settings.json");
    fs::write(&path, r#"{"theme":"nord","showHidden":false}"#).unwrap();

    merge_write_at(&path, &changes(json!({"showHidden": true}), &[])).unwrap();

    assert_eq!(
        read_json(&path),
        json!({"theme": "nord", "showHidden": true})
    );
}

#[test]
fn issue_2093_removes_only_the_named_keys() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("settings.json");
    fs::write(&path, r#"{"geminiApiKey":"k","theme":"nord"}"#).unwrap();

    merge_write_at(&path, &changes(json!({}), &["geminiApiKey"])).unwrap();

    assert_eq!(read_json(&path), json!({"theme": "nord"}));
}

/// The reported race: another writer edits the file after this writer read
/// it and before it renamed its result into place.
#[test]
fn issue_2093_an_edit_between_read_and_rename_survives() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("settings.json");
    fs::write(&path, r#"{"theme":"light"}"#).unwrap();
    let mut edited = false;
    let _hook = hooks::set_before_commit(move |target| {
        if !edited {
            edited = true;
            fs::write(target, r#"{"theme":"light","outside":"kept"}"#).unwrap();
        }
    });

    let written = merge_write_at(&path, &changes(json!({"theme": "nord"}), &[])).unwrap();

    let on_disk = read_json(&path);
    assert_eq!(on_disk, json!({"theme": "nord", "outside": "kept"}));
    assert_eq!(serde_json::from_str::<Value>(&written).unwrap(), on_disk);
    assert!(
        no_temp_files(dir.path()),
        "a discarded attempt left its temp file"
    );
}

#[test]
fn issue_2093_a_file_that_never_settles_is_not_overwritten() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("settings.json");
    fs::write(&path, r#"{"round":0}"#).unwrap();
    let mut round = 0;
    let _hook = hooks::set_before_commit(move |target| {
        round += 1;
        fs::write(target, format!(r#"{{"round":{round}}}"#)).unwrap();
    });

    let result = merge_write_at(&path, &changes(json!({"theme": "nord"}), &[]));

    assert!(matches!(result, Err(MergeError::Contended)), "{result:?}");
    assert_eq!(read_json(&path), json!({"round": MAX_ATTEMPTS}));
    assert!(no_temp_files(dir.path()));
}

#[test]
fn issue_2093_a_missing_file_is_created() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("plugin.demo.json");

    let written = merge_write_at(&path, &changes(json!({"apiKey": "k"}), &[])).unwrap();

    assert_eq!(read_json(&path), json!({"apiKey": "k"}));
    assert_eq!(written, fs::read_to_string(&path).unwrap());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}

#[test]
fn issue_2093_a_no_op_change_does_not_touch_the_file() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let original = "{\"theme\": \"nord\"}\n";
    fs::write(&path, original).unwrap();

    let written = merge_write_at(&path, &changes(json!({"theme": "nord"}), &[])).unwrap();
    assert_eq!(written, original);
    assert_eq!(fs::read_to_string(&path).unwrap(), original);

    let absent = dir.path().join("absent.json");
    assert_eq!(
        merge_write_at(&absent, &changes(json!({}), &["x"])).unwrap(),
        ""
    );
    assert!(!absent.exists());
}

#[test]
fn issue_2093_a_corrupt_file_is_refused_and_left_alone() {
    let dir = tempdir().unwrap();
    for corrupt in ["{\"theme\": \"nord\",", "[1, 2]", "\"text\""] {
        let path = dir.path().join("settings.json");
        fs::write(&path, corrupt).unwrap();

        let result = merge_write_at(&path, &changes(json!({"theme": "light"}), &[]));

        assert!(matches!(result, Err(MergeError::NotAnObject)), "{result:?}");
        assert_eq!(fs::read_to_string(&path).unwrap(), corrupt);
    }
    assert!(no_temp_files(dir.path()));
}

#[test]
fn issue_2093_fill_only_adds_keys_the_file_lacks() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("settings.json");
    fs::write(&path, r#"{"theme":"nord"}"#).unwrap();
    let promote = ConfigChanges {
        fill: json!({"theme": "light", "showHidden": true})
            .as_object()
            .cloned()
            .unwrap(),
        ..ConfigChanges::default()
    };

    merge_write_at(&path, &promote).unwrap();

    assert_eq!(
        read_json(&path),
        json!({"theme": "nord", "showHidden": true})
    );
}

#[test]
fn issue_2093_a_utf8_bom_does_not_block_saves() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("settings.json");
    fs::write(&path, b"\xEF\xBB\xBF{\"theme\":\"nord\"}").unwrap();

    merge_write_at(&path, &changes(json!({"showHidden": true}), &[])).unwrap();

    assert_eq!(
        read_json(&path),
        json!({"theme": "nord", "showHidden": true})
    );
}

/// Policy files merge inside their owner's cross-process lock and keep the
/// keys the change does not name.
#[test]
fn issue_2093_a_policy_file_merge_keeps_other_keys() {
    let root = tempdir().unwrap();
    let _root = crate::config_paths::ConfigRootOverride::new(root.path());
    let dir = root.path().join("tauri-explorer");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("plugin.trace.json"),
        r#"{"outside":1,"model":"a"}"#,
    )
    .unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();

    let written = runtime
        .block_on(crate::config::merge_config_file(
            "plugin.trace.json".into(),
            changes(json!({"model": "b"}), &[]),
        ))
        .unwrap();

    let on_disk = read_json(&dir.join("plugin.trace.json"));
    assert_eq!(on_disk["outside"], json!(1));
    assert_eq!(on_disk["model"], json!("b"));
    assert_eq!(serde_json::from_str::<Value>(&written).unwrap(), on_disk);

    fs::write(dir.join("plugin.trace.json"), "{ broken").unwrap();
    let refused = runtime.block_on(crate::config::merge_config_file(
        "plugin.trace.json".into(),
        changes(json!({"model": "c"}), &[]),
    ));
    assert!(refused.is_err());
    assert_eq!(
        fs::read_to_string(dir.join("plugin.trace.json")).unwrap(),
        "{ broken"
    );
}

#[test]
fn issue_2093_a_blank_file_reads_as_empty() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("settings.json");
    fs::write(&path, "  \n").unwrap();

    merge_write_at(&path, &changes(json!({"theme": "nord"}), &[])).unwrap();

    assert_eq!(read_json(&path), json!({"theme": "nord"}));
}

#[test]
fn issue_2093_an_oversized_file_is_refused() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let big = format!("{{\"pad\":\"{}\"}}", "a".repeat(MAX_CONFIG_BYTES as usize));
    fs::write(&path, &big).unwrap();

    let result = merge_write_at(&path, &changes(json!({"theme": "nord"}), &[]));

    assert!(matches!(result, Err(MergeError::TooLarge)), "{result:?}");
    assert_eq!(fs::metadata(&path).unwrap().len(), big.len() as u64);
}

#[cfg(unix)]
#[test]
fn issue_2093_a_symlinked_config_writes_its_target() {
    use std::os::unix::fs::symlink;
    let dir = tempdir().unwrap();
    let dotfiles = dir.path().join("dotfiles");
    fs::create_dir(&dotfiles).unwrap();
    let target = dotfiles.join("settings.json");
    fs::write(&target, r#"{"theme":"nord"}"#).unwrap();
    let link = dir.path().join("settings.json");
    symlink(&target, &link).unwrap();

    merge_write_at(&link, &changes(json!({"showHidden": true}), &[])).unwrap();

    assert!(fs::symlink_metadata(&link)
        .unwrap()
        .file_type()
        .is_symlink());
    assert_eq!(
        read_json(&target),
        json!({"theme": "nord", "showHidden": true})
    );
    assert!(no_temp_files(dir.path()) && no_temp_files(&dotfiles));
}

#[cfg(unix)]
#[test]
fn issue_2093_a_dangling_symlink_creates_its_target() {
    use std::os::unix::fs::symlink;
    let dir = tempdir().unwrap();
    let target = dir.path().join("managed.json");
    let link = dir.path().join("settings.json");
    symlink("managed.json", &link).unwrap();

    merge_write_at(&link, &changes(json!({"theme": "nord"}), &[])).unwrap();

    assert!(fs::symlink_metadata(&link)
        .unwrap()
        .file_type()
        .is_symlink());
    assert_eq!(read_json(&target), json!({"theme": "nord"}));
}

/// The shell entry point: the config root override keeps the test out of
/// the user's profile; the in-process lock serializes these writers, so
/// every key lands. (Cross-process interleavings are covered by the hook
/// test above, since this one passes on the lock alone.)
#[test]
fn issue_2093_concurrent_merges_through_the_config_dir_keep_every_key() {
    let root = tempdir().unwrap();
    let _root = crate::config_paths::ConfigRootOverride::new(root.path());
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let mut writes = tokio::task::JoinSet::new();
        for i in 0..16 {
            writes.spawn(crate::config::merge_config_file(
                "settings.json".into(),
                changes(json!({ format!("key{i}"): i }), &[]),
            ));
        }
        while let Some(result) = writes.join_next().await {
            result.unwrap().unwrap();
        }
    });
    let on_disk = read_json(&root.path().join("tauri-explorer").join("settings.json"));
    for i in 0..16 {
        assert_eq!(on_disk[format!("key{i}")], json!(i));
    }
}

#[test]
fn issue_2093_merge_config_file_rejects_path_names() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let result = runtime.block_on(crate::config::merge_config_file(
        "../escape.json".into(),
        changes(json!({"a": 1}), &[]),
    ));
    assert!(result.is_err());
}

#[test]
fn issue_2093_write_atomic_at_writes_an_explicit_path() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("explicit.json");
    crate::config::write_atomic_at(&path, b"{\"a\":1}").unwrap();
    crate::config::write_atomic_at(&path, b"{\"a\":2}").unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "{\"a\":2}");
    assert!(no_temp_files(dir.path()));
}
