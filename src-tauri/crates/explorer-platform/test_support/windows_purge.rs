//! Purging with our own removal (#2599), judged by the Shell, on a real bin.
use super::*;
use crate::files::{
    trash_artifact::{RestoreRequest, TrashArtifact},
    windows_recycle::{
        tests::{payload, record_of, tree, with_recycler},
        Recycler,
    },
    windows_restore::restore_exact,
};
use std::{
    os::windows::{ffi::OsStrExt as _, fs::symlink_dir},
    process::Command,
    sync::Arc,
};
use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;

/// Whether the Shell lists the item in its Recycle Bin.
fn is_listed(item: &Path) -> bool {
    let script = r#"
$ErrorActionPreference = 'Stop'
$bin = (New-Object -ComObject Shell.Application).Namespace(10)
@($bin.Items() | Where-Object { $_.Path -eq $env:BIN_ITEM }).Count"#;
    let output = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Sta", "-Command", script])
        .env("BIN_ITEM", item)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:#?}");
    match String::from_utf8_lossy(&output.stdout).trim() {
        "0" => false,
        "1" => true,
        other => panic!("{other}"),
    }
}

fn recycled(recycler: &mut Recycler, path: &Path) -> (PathBuf, PathBuf) {
    let item = payload(&recycler.rename_into_bin(path).unwrap());
    let record = record_of(&item);
    assert!(item.exists() && record.exists());
    (item, record)
}

fn declines(item: &Path) -> String {
    match purge(item) {
        Err(declined) => declined.to_string(),
        Ok(done) => panic!("{item:?}: {done:?}"),
    }
}

/// The Shell no longer lists what was purged, whether we or the Shell put it
/// there, and still lists the item beside it.
#[test]
fn the_shell_lists_a_purged_item_no_more() {
    with_recycler(|recycler, root| {
        let [folder, file, kept] = ["folder.d", "file.txt", "kept.txt"].map(|n| root.join(n));
        tree(&folder);
        fs::write(&file, "x").unwrap();
        fs::write(&kept, "kept").unwrap();
        let mut read_only = fs::metadata(&file).unwrap().permissions();
        read_only.set_readonly(true);
        fs::set_permissions(&file, read_only).unwrap();
        let (kept, _) = recycled(recycler, &kept);
        for path in [&folder, &file] {
            let (item, record) = recycled(recycler, path);
            assert!(is_listed(&item), "{path:?}");
            purge(&item).unwrap().unwrap();
            assert!(!item.exists() && !record.exists(), "{path:?}");
            assert!(!is_listed(&item), "{path:?}");
        }
        tree(&folder);
        let shells = crate::files::windows_restore::delete_item(&recycler.apartment, &folder);
        let item = payload(&shells.unwrap());
        purge(&item).unwrap().unwrap();
        assert!(!item.exists() && !record_of(&item).exists() && !is_listed(&item));

        assert!(is_listed(&kept));
        purge(&kept).unwrap().unwrap();
    });
}

/// Stopped halfway, by a file in use, the item is still listed: it can be
/// brought back with what is left of it, and purged once the file is let go.
#[test]
fn an_interrupted_purge_leaves_the_item_listed() {
    with_recycler(|recycler, root| {
        let folder = root.join("busy");
        let hold = |item: &Path| {
            fs::OpenOptions::new()
                .read(true)
                .share_mode(FILE_SHARE_READ.0)
                .open(item.join("nested").join("b.bin"))
                .unwrap()
        };
        for restores in [true, false] {
            tree(&folder);
            let (item, record) = recycled(recycler, &folder);
            let held = hold(&item);
            let error = purge(&item).unwrap().unwrap_err();
            assert!(matches!(error, AppError::MutationUncertain(_)), "{error}");
            assert!(item.join("nested").join("b.bin").exists() && record.exists());
            assert!(is_listed(&item));
            drop(held);
            if restores {
                let artifact = TrashArtifact::WindowsShell {
                    parsing_name_utf16: item.as_os_str().encode_wide().collect(),
                };
                let request = RestoreRequest {
                    path: folder.to_str().unwrap().into(),
                    artifact: Arc::new(artifact),
                };
                restore_exact(&recycler.apartment, &request).unwrap();
                assert!(folder.join("nested").join("b.bin").exists());
                fs::remove_dir_all(&folder).unwrap();
            } else {
                purge(&item).unwrap().unwrap();
                assert!(!item.exists() && !record.exists());
            }
        }
    });
}

/// A link in the item is removed, and what it leads to is not touched.
#[test]
fn what_a_link_in_the_item_leads_to_is_kept() {
    with_recycler(|recycler, root| {
        let (folder, target) = (root.join("linked"), root.join("target"));
        tree(&folder);
        tree(&target);
        let junction = Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .args([folder.join("junction"), target.clone()])
            .output()
            .unwrap();
        assert!(junction.status.success(), "{junction:?}");
        // Needs a right that not every account has.
        let _ = symlink_dir(&target, folder.join("nested").join("link"));
        let (item, _) = recycled(recycler, &folder);
        purge(&item).unwrap().unwrap();
        assert!(!item.exists());
        assert_eq!(fs::read_to_string(target.join("a.txt")).unwrap(), "12345");
        assert!(target.join("nested").join("b.bin").exists());
    });
}

/// What is not certainly an item with its record is the Shell's, untouched.
#[test]
fn anything_else_is_left_to_the_shell() {
    with_recycler(|recycler, root| {
        // An item's name outside the bin, with a record beside it.
        let file = root.join("file.txt");
        fs::write(&file, "x").unwrap();
        let (item, record) = recycled(recycler, &file);
        let (posing, beside) = (root.join("$Rposing.txt"), root.join("$Iposing.txt"));
        fs::write(&posing, "mine").unwrap();
        fs::copy(&record, beside).unwrap();
        assert!(declines(&posing).contains("not at the top"));
        assert!(declines(&file).contains("not named"));
        assert_eq!(fs::read_to_string(&posing).unwrap(), "mine");

        // Inside another item.
        let folder = root.join("folder");
        tree(&folder);
        fs::write(folder.join("$Rinner"), "inner").unwrap();
        let (outer, _) = recycled(recycler, &folder);
        assert!(declines(&outer.join("$Rinner")).contains("not at the top"));
        assert!(outer.join("$Rinner").exists());

        // Without a record, and with something that is none.
        let bytes = fs::read(&record).unwrap();
        fs::remove_file(&record).unwrap();
        assert!(declines(&item).contains("record"));
        fs::write(&record, "no record").unwrap();
        assert!(declines(&item).contains("record"));
        assert!(item.exists());
        fs::write(&record, bytes).unwrap();
        purge(&item).unwrap().unwrap();
        assert!(declines(&item).contains("does not open"), "it is gone");

        // A link that was recycled itself.
        let link = root.join("link");
        let made = Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .args([&link, &root.join("away")])
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
        tree(&root.join("away"));
        let shells = crate::files::windows_restore::delete_item(&recycler.apartment, &link);
        let shells = shells.unwrap();
        if let Some(artifact) = &shells.artifact {
            assert!(declines(&payload(&shells)).contains("link"));
            windows_restore::purge_exact(&recycler.apartment, artifact).unwrap();
        }
        assert!(root.join("away").join("a.txt").exists());
        purge(&outer).unwrap().unwrap();
    });
}
