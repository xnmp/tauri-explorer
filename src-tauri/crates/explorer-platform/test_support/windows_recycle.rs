//! The fast way into the Recycle Bin (#2578), judged by the Shell itself.
//!
//! Windows runs these on a fresh disk where the Shell may not have made the
//! user's bin yet, so each test first lets the Shell recycle something.
use super::*;
use crate::files::{
    trash_artifact::RestoreRequest,
    windows_purge,
    windows_restore::{purge_exact, restore_exact},
};
use std::{os::windows::fs::symlink_dir, process::Command};
use windows::Win32::Storage::FileSystem::{
    SetFileAttributesW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_WRITE,
};

/// A Shell thread with a bin the Shell has made, and a folder to work in.
pub(in crate::files) fn with_recycler(test: impl FnOnce(&mut Recycler, &Path) + Send + 'static) {
    std::thread::spawn(|| {
        let mut recycler = Recycler::new().unwrap();
        let root = tempfile::tempdir().unwrap();
        let root = plain(&fs::canonicalize(root.path()).unwrap());
        let root = Path::new(&root);
        fs::create_dir_all(root).unwrap();
        let first = root.join("first.txt");
        fs::write(&first, "x").unwrap();
        let made = delete_item(&recycler.apartment, &first).unwrap();
        purge_exact(&recycler.apartment, &made.artifact.unwrap()).unwrap();
        test(&mut recycler, root);
        let _ = fs::remove_dir_all(root);
    })
    .join()
    .unwrap();
}

pub(in crate::files) fn payload(success: &TrashSuccess) -> PathBuf {
    match success.artifact.as_deref() {
        Some(TrashArtifact::WindowsShell { parsing_name_utf16 }) => {
            OsString::from_wide(parsing_name_utf16).into()
        }
        other => panic!("no Shell identity: {other:?}"),
    }
}

/// The record that belongs to `payload`.
pub(in crate::files) fn record_of(payload: &Path) -> PathBuf {
    let name = payload.file_name().unwrap().to_str().unwrap();
    payload.with_file_name(name.replacen("$R", "$I", 1))
}

fn request(path: &Path, success: &TrashSuccess) -> RestoreRequest {
    RestoreRequest {
        path: path.to_str().unwrap().into(),
        artifact: success.artifact.clone().unwrap(),
    }
}

/// The bin's records of what was deleted from `root`. Other tests use the
/// same bin meanwhile.
fn records(root: &Path) -> Vec<PathBuf> {
    let bin = Bin::of_drive(drive_letter(root).unwrap()).unwrap();
    let mut records: Vec<_> = fs::read_dir(&bin.path)
        .unwrap()
        .filter_map(|entry| {
            let path = entry.unwrap().path();
            let record = Record::decode(&fs::read(&path).ok()?)?;
            same_path_or_inside(Path::new(&OsString::from_wide(&record.path)), root).then_some(path)
        })
        .collect();
    records.sort();
    records
}

/// A new process asks Explorer's own Recycle Bin folder for the item deleted
/// from `path`, and restores it with the menu's Restore.
fn restore_with_explorer(path: &Path) -> String {
    let script = r#"
$ErrorActionPreference = 'Stop'
$path = $env:RECYCLED_PATH
$folder = Split-Path -Parent $path
$leaf = Split-Path -Leaf $path
$bin = (New-Object -ComObject Shell.Application).Namespace(10)
$found = @($bin.Items() | Where-Object {
    $_.ExtendedProperty('System.Recycle.DeletedFrom') -eq $folder -and
    $_.ExtendedProperty('System.FileName') -eq $leaf
})
if ($found.Count -ne 1) { throw "the Recycle Bin lists $($found.Count) of $path" }
"size=$($found[0].ExtendedProperty('System.Size'))"
"payload=$($found[0].Path)"
"dated=$($null -ne $found[0].ExtendedProperty('System.Recycle.DateDeleted'))"
$found[0].InvokeVerb('undelete')
foreach ($try in 1..100) {
    if (Test-Path -LiteralPath $path) { 'restored'; exit 0 }
    Start-Sleep -Milliseconds 100
}
throw "Restore did not bring $path back"
"#;
    let output = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Sta", "-Command", script])
        .env("RECYCLED_PATH", path)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:#?}");
    String::from_utf8_lossy(&output.stdout).into_owned()
}

pub(in crate::files) fn tree(at: &Path) {
    fs::create_dir_all(at.join("nested").join("empty")).unwrap();
    fs::write(at.join("a.txt"), "12345").unwrap();
    fs::write(at.join("nested").join("b.bin"), vec![7; 3000]).unwrap();
}

/// The proof the fast way stands on: Explorer lists what it recycled under
/// its name, folder and size, and Explorer's Restore brings it back whole.
#[test]
fn explorer_lists_and_restores_what_was_renamed_into_its_bin() {
    with_recycler(|recycler, root| {
        let file = root.join("report final.txt.txt");
        let bare = root.join("no extension");
        let named = root.join("資料-Élan.tar.gz");
        let folder = root.join("target.release");
        fs::write(&file, "the bytes").unwrap();
        fs::write(&bare, "bare").unwrap();
        fs::write(&named, "名前").unwrap();
        tree(&folder);
        for (path, size) in [(&file, 9), (&bare, 4), (&named, 6), (&folder, 3005)] {
            let success = recycler.rename_into_bin(path).unwrap();
            assert!(!path.exists(), "{path:?} is still there");
            let payload = payload(&success);
            let record = record_of(&payload);
            assert!(payload.exists() && record.exists(), "{payload:?}");

            let seen = restore_with_explorer(path);
            assert!(seen.contains(&format!("size={size}")), "{path:?}: {seen}");
            assert!(seen.contains("dated=True"), "{path:?}: {seen}");
            let shown = seen
                .lines()
                .find_map(|line| line.strip_prefix("payload="))
                .unwrap();
            assert!(
                same_path(Path::new(shown), &payload),
                "{shown} is not {payload:?}"
            );
            assert!(!payload.exists(), "{payload:?} stayed");
        }
        assert_eq!(fs::read_to_string(&file).unwrap(), "the bytes");
        assert_eq!(fs::read_to_string(&bare).unwrap(), "bare");
        assert_eq!(fs::read_to_string(&named).unwrap(), "名前");
        assert_eq!(fs::read_to_string(folder.join("a.txt")).unwrap(), "12345");
        assert_eq!(
            fs::read(folder.join("nested").join("b.bin")).unwrap(),
            vec![7; 3000]
        );
        assert!(folder.join("nested").join("empty").is_dir());
    });
}

/// Undo and the Recycle Bin view use receipts; two deletions of one path keep
/// theirs apart.
#[test]
fn receipts_restore_and_purge_the_exact_item() {
    with_recycler(|recycler, root| {
        let path = root.join("same.txt");
        fs::write(&path, "older").unwrap();
        let older = recycler.rename_into_bin(&path).unwrap();
        fs::write(&path, "newer").unwrap();
        let newer = recycler.rename_into_bin(&path).unwrap();
        fs::write(&path, "newest").unwrap();
        let newest = recycler.rename_into_bin(&path).unwrap();

        restore_exact(&recycler.apartment, &request(&path, &older)).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "older");
        fs::remove_file(&path).unwrap();
        purge_exact(&recycler.apartment, newer.artifact.as_ref().unwrap()).unwrap();
        assert!(!payload(&newer).exists());
        restore_exact(&recycler.apartment, &request(&path, &newest)).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "newest");

        let folder = root.join("folder");
        tree(&folder);
        let success = recycler.rename_into_bin(&folder).unwrap();
        restore_exact(&recycler.apartment, &request(&folder, &success)).unwrap();
        assert_eq!(fs::read_to_string(folder.join("a.txt")).unwrap(), "12345");
    });
}

/// The Shell's own record of the same item is the reference.
#[test]
fn records_match_the_ones_the_shell_writes() {
    with_recycler(|recycler, root| {
        for name in [
            "one.tar.gz",
            ".gitignore",
            "1. some title",
            "a.b c",
            "none",
            "資料.Élan",
            "folder.d",
            "2. folder",
        ] {
            let path = root.join(name);
            let make = || match name {
                "folder.d" | "2. folder" => tree(&path),
                _ => fs::write(&path, "123").unwrap(),
            };
            make();
            let shell = payload(&delete_item(&recycler.apartment, &path).unwrap());
            make();
            let ours = payload(&recycler.rename_into_bin(&path).unwrap());
            let read = |payload: &Path| {
                Record::decode(&fs::read(record_of(payload)).unwrap())
                    .unwrap_or_else(|| panic!("no version 2 record for {payload:?}"))
            };
            let (theirs, mine) = (read(&shell), read(&ours));
            assert_eq!(mine.path, theirs.path);
            assert_eq!(mine.size, theirs.size, "{name}");
            let apart = mine.deleted_at.abs_diff(theirs.deleted_at);
            assert!(apart < 60 * 10_000_000, "{apart}");
            // `$R`, six characters of its own, and what follows from the name.
            let ending = |payload: &Path| {
                let name = payload.file_name().unwrap().to_str().unwrap().to_owned();
                name[8..].to_owned()
            };
            assert_eq!(ending(&shell), ending(&ours), "{name}");
            assert!(same_path(shell.parent().unwrap(), ours.parent().unwrap()));
        }
    });
}

/// Asserts that the fast way leaves `path` to the Shell, and the bin as it was.
fn declines(recycler: &mut Recycler, root: &Path, path: &Path) -> String {
    let before = records(root);
    let reason = recycler
        .rename_into_bin(path)
        .err()
        .unwrap_or_else(|| panic!("{path:?} was taken"))
        .reason;
    assert!(path.symlink_metadata().is_ok(), "{path:?} is gone");
    assert_eq!(records(root), before, "{reason}");
    reason
}

fn attributes(path: &Path, attributes: FILE_FLAGS_AND_ATTRIBUTES) {
    let name = shell_filesystem_name(path);
    unsafe { SetFileAttributesW(PCWSTR(name.as_ptr()), attributes) }.unwrap();
}

#[test]
fn what_is_in_use_stays_and_leaves_no_record() {
    with_recycler(|recycler, root| {
        let open = |path: &Path| {
            OpenOptions::new()
                .read(true)
                .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE).0)
                .open(path)
                .unwrap()
        };
        let file = root.join("in use.txt");
        fs::write(&file, "kept").unwrap();
        let held = open(&file);
        let reason = declines(recycler, root, &file);
        assert!(reason.contains("renamed"), "{reason}");
        drop(held);

        // An open file inside holds the whole folder in place.
        let folder = root.join("folder");
        tree(&folder);
        let inside = folder.join("nested").join("b.bin");
        let held = open(&inside);
        let reason = declines(recycler, root, &folder);
        assert!(
            reason.contains(&format!("{} is in use", inside.display())),
            "{reason}"
        );
        // The Shell is not asked, so nothing in the folder changes (#2606).
        let error = recycler.delete(&folder).unwrap_err().to_string();
        assert!(error.contains("Nothing was deleted"), "{error}");
        assert!(error.contains("b.bin is in use"), "{error}");
        assert_eq!(fs::read_to_string(folder.join("a.txt")).unwrap(), "12345");
        assert!(folder.join("nested").join("empty").is_dir());
        assert!(inside.exists());
        drop(held);
        recycler.rename_into_bin(&folder).unwrap();
        recycler.rename_into_bin(&file).unwrap();
    });
}

#[test]
fn links_cloud_files_and_special_folders_are_left_to_the_shell() {
    with_recycler(|recycler, root| {
        let target = root.join("target");
        tree(&target);
        let link = root.join("link");
        symlink_dir(&target, &link).unwrap();
        let reason = declines(recycler, root, &link);
        assert!(reason.contains("a link"), "{reason}");
        let reason = declines(recycler, root, &link.join("a.txt"));
        assert!(reason.contains("does not open plainly"), "{reason}");

        // What an online-only file says of itself.
        let cloud = root.join("holds a cloud file");
        tree(&cloud);
        attributes(&cloud.join("nested").join("b.bin"), FILE_ATTRIBUTE_OFFLINE);
        let reason = declines(recycler, root, &cloud);
        assert!(reason.contains("cloud"), "{reason}");
        let reason = declines(recycler, root, &cloud.join("nested").join("b.bin"));
        assert!(reason.contains("cloud"), "{reason}");

        let known = root.join("known folder");
        fs::create_dir(&known).unwrap();
        attributes(&known, FILE_ATTRIBUTE_READONLY);
        let reason = declines(recycler, root, &known);
        assert!(reason.contains("system"), "{reason}");
        // The Shell asks before it deletes one of these.
        let system = root.join("system.txt");
        fs::write(&system, "x").unwrap();
        attributes(&system, FILE_ATTRIBUTE_SYSTEM);
        let reason = declines(recycler, root, &system);
        assert!(reason.contains("system"), "{reason}");
        let around = root.join("holds a known folder");
        fs::create_dir(&around).unwrap();
        let inside = around.join("known folder");
        fs::rename(&known, &inside).unwrap();
        let reason = declines(recycler, root, &around);
        assert!(reason.contains("a system folder"), "{reason}");
        attributes(&inside, FILE_FLAGS_AND_ATTRIBUTES(0x80));

        // A link inside goes along, and what it leads to stays.
        let holds_link = root.join("holds a link");
        tree(&holds_link);
        symlink_dir(&target, holds_link.join("link")).unwrap();
        let success = recycler.rename_into_bin(&holds_link).unwrap();
        assert!(target.join("a.txt").exists());
        restore_exact(&recycler.apartment, &request(&holds_link, &success)).unwrap();
        assert!(holds_link.join("link").join("a.txt").exists());
    });
}

#[test]
fn a_bin_too_small_or_a_drive_without_one_is_left_to_the_shell() {
    with_recycler(|recycler, root| {
        let letter = drive_letter(root).unwrap();
        let folder = root.join("folder");
        tree(&folder);
        let mut small = Bin::of_drive(letter).unwrap();
        small.capacity = small.used + 3004;
        recycler.bins.insert(letter, Ok(small));
        let error = recycler.rename_into_bin(&folder).unwrap_err().reason;
        assert!(error.contains("holds"), "{error}");
        assert!(folder.join("a.txt").exists());

        let share = root.to_str().unwrap().replacen(':', "$", 1);
        let share = PathBuf::from(format!(r"\\localhost\{share}")).join("folder");
        let reason = recycler.rename_into_bin(&share).unwrap_err().reason;
        assert_eq!(reason, "not on a drive");
        let drive = PathBuf::from(format!("{}:\\", letter as char));
        let reason = recycler.rename_into_bin(&drive).unwrap_err().reason;
        assert!(reason.contains("root"), "{reason}");
    });
    assert!(registry::admitted(Some(1), Some(50_000)).is_err());
    assert!(registry::admitted(None, Some(50_000)).is_err());
    assert!(registry::admitted(Some(0), None).is_err());
    assert_eq!(registry::admitted(Some(0), Some(2)), Ok(2 << 20));
}

/// Items already in the bin are purged by other means, never renamed again.
#[test]
fn an_item_in_the_bin_is_not_recycled_again() {
    with_recycler(|recycler, root| {
        let path = root.join("once.txt");
        fs::write(&path, "once").unwrap();
        let success = recycler.rename_into_bin(&path).unwrap();
        let reason = declines(recycler, root, &payload(&success));
        assert!(reason.contains("already"), "{reason}");
    });
}

/// Why the Shell is not asked for a folder with a file in use (#2606): what it
/// does with one on its own.
#[test]
fn the_shell_alone_fails_on_a_folder_with_a_file_in_use() {
    with_recycler(|recycler, root| {
        let folder = root.join("large");
        for group in 0..20 {
            let group = folder.join(format!("{group:02}"));
            fs::create_dir_all(&group).unwrap();
            for file in 0..50 {
                fs::write(group.join(format!("{file:02}.txt")), "kept").unwrap();
            }
        }
        let held = OpenOptions::new()
            .read(true)
            .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE).0)
            .open(folder.join("10").join("25.txt"))
            .unwrap();
        let outcome = delete_item(&recycler.apartment, &folder);
        let left = (0..20)
            .filter_map(|group| fs::read_dir(folder.join(format!("{group:02}"))).ok())
            .map(Iterator::count)
            .sum::<usize>();
        drop(held);
        eprintln!("the Shell left {left} of 1000 files: {outcome:?}");
        assert!(outcome.is_err(), "{left} left: {outcome:?}");
    });
}

/// `delete` gives the same receipt whichever way it took.
#[test]
fn delete_falls_back_to_the_shell_and_still_gives_a_receipt() {
    with_recycler(|recycler, root| {
        let path = root.join("offline.txt");
        fs::write(&path, "bytes").unwrap();
        attributes(&path, FILE_ATTRIBUTE_OFFLINE);
        let reason = declines(recycler, root, &path);
        assert!(reason.contains("cloud"), "{reason}");
        let letter = drive_letter(root).unwrap();
        recycler.bins.insert(letter, Bin::of_drive(letter));
        let used = |recycler: &Recycler| recycler.bins[&letter].as_ref().unwrap().used;
        let before = used(recycler);
        let success = recycler.delete(&path).unwrap();
        assert!(!path.exists());
        assert_eq!(used(recycler), before + 5, "what the Shell added counts");
        restore_exact(&recycler.apartment, &request(&path, &success)).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "bytes");
        attributes(&path, FILE_FLAGS_AND_ATTRIBUTES(0x80));

        let read_only = root.join("read-only.txt");
        fs::write(&read_only, "locked").unwrap();
        attributes(&read_only, FILE_ATTRIBUTE_READONLY);
        let success = recycler.rename_into_bin(&read_only).unwrap();
        restore_exact(&recycler.apartment, &request(&read_only, &success)).unwrap();
        assert_eq!(fs::read_to_string(&read_only).unwrap(), "locked");
        assert!(read_only.metadata().unwrap().permissions().readonly());
        attributes(&read_only, FILE_FLAGS_AND_ATTRIBUTES(0x80));
    });
}

/// Ended between its two steps, a delete leaves the item where it was. The
/// record without an item is not listed, and the next delete works.
#[test]
fn an_interrupted_delete_leaves_the_item_in_its_place() {
    with_recycler(|recycler, root| {
        let path = root.join("interrupted.txt");
        fs::write(&path, "whole").unwrap();
        let bin = Bin::of_drive(drive_letter(root).unwrap()).unwrap();
        let record = Record {
            size: 5,
            deleted_at: filetime(SystemTime::now()),
            path: path.as_os_str().encode_wide().collect(),
        };
        let written = bin.write_record(&record.encode().unwrap(), OsStr::new(".txt"));
        let (_, entry) = written.unwrap();
        let orphan = entry.path.clone();
        drop(entry);
        assert_eq!(fs::read_to_string(&path).unwrap(), "whole");

        recycler.rename_into_bin(&path).unwrap();
        // Fails if Explorer lists two of it.
        restore_with_explorer(&path);
        assert_eq!(fs::read_to_string(&path).unwrap(), "whole");
        let _ = fs::remove_file(orphan);
    });
}

/// The Shell cannot bring back what it cannot name, inside a folder either.
#[test]
fn names_and_paths_beyond_the_shell_are_left_to_it() {
    with_recycler(|recycler, root| {
        let verbatim = |path: &Path| PathBuf::from(format!(r"\\?\{}", path.display()));
        for name in ["ends in a dot.", "ends in a space "] {
            let file = root.join(name);
            fs::write(verbatim(&file), "x").unwrap();
            let reason = recycler.rename_into_bin(&file).unwrap_err().reason;
            assert!(reason.contains("a name"), "{reason}");
            let folder = root.join("holds a name");
            fs::create_dir_all(&folder).unwrap();
            fs::rename(verbatim(&file), verbatim(&folder.join(name))).unwrap();
            let reason = declines(recycler, root, &folder);
            assert!(reason.contains("a name in it"), "{reason}");
            fs::remove_dir_all(verbatim(&folder)).unwrap();
        }

        let folder = root.join("holds a device's name");
        fs::create_dir(&folder).unwrap();
        fs::write(verbatim(&folder.join("nul")), "x").unwrap();
        let reason = declines(recycler, root, &folder);
        assert!(reason.contains("a name in it"), "{reason}");
        fs::remove_dir_all(verbatim(&folder)).unwrap();

        // The path fits where it is, but not below the longer bin's.
        let folder = root.join("f");
        fs::create_dir(&folder).unwrap();
        let room = |folder: &Path| MAX_PATH - 1 - units(folder.as_os_str()) - 1;
        let bin = Bin::of_drive(drive_letter(root).unwrap()).unwrap();
        let fits = room(&bin.path.join("$RABCDEF")).min(room(&folder));
        let deep = |length: usize| {
            let above = folder.join("d".repeat(100));
            fs::create_dir_all(&above).unwrap();
            let file = above.join("f".repeat(length - 101));
            fs::write(verbatim(&file), "deep").unwrap();
            file
        };
        let file = deep(fits + 1);
        let reason = declines(recycler, root, &folder);
        assert!(reason.contains("too long"), "{reason}");
        fs::remove_file(verbatim(&file)).unwrap();
        let file = deep(fits);
        recycler.rename_into_bin(&folder).unwrap();
        restore_with_explorer(&folder);
        assert_eq!(fs::read_to_string(verbatim(&file)).unwrap(), "deep");
    });
}

/// Windows renames a program that runs, also with the folder it is in, and
/// the Shell does not delete it.
#[test]
fn a_running_program_is_left_to_the_shell() {
    with_recycler(|recycler, root| {
        let folder = root.join("application");
        fs::create_dir(&folder).unwrap();
        let program = folder.join("running.exe");
        let system = std::env::var_os("SystemRoot").unwrap();
        let ping = Path::new(&system).join("System32").join("ping.exe");
        fs::write(&program, fs::read(ping).unwrap()).unwrap();
        let mut running = Command::new(&program)
            .args(["-n", "120", "127.0.0.1"])
            .current_dir(root)
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let reason = declines(recycler, root, &program);
        let around = declines(recycler, root, &folder);
        attributes(&program, FILE_ATTRIBUTE_READONLY);
        let read_only = declines(recycler, root, &program);
        attributes(&program, FILE_FLAGS_AND_ATTRIBUTES(0x80));
        let shell = delete_item(&recycler.apartment, &program);
        running.kill().unwrap();
        running.wait().unwrap();
        assert!(reason.contains("as a program"), "{reason}");
        assert!(around.contains("running.exe is in use"), "{around}");
        assert!(read_only.contains("as a program"), "{read_only}");
        assert!(shell.is_err(), "{shell:?}");
        assert!(program.exists());
        recycler.rename_into_bin(&folder).unwrap();
    });
}

/// Something else that took the item's place is not deleted, by the Shell
/// either.
#[test]
fn an_item_that_took_the_place_of_the_chosen_one_is_kept() {
    with_recycler(|recycler, root| {
        let path = root.join("chosen.txt");
        fs::write(&path, "chosen").unwrap();
        let chosen = Item::seen(&path).unwrap();
        fs::rename(&path, root.join("moved.txt")).unwrap();
        fs::write(&path, "another").unwrap();
        let mut bin = Bin::of_drive(drive_letter(root).unwrap()).unwrap();
        let before = records(root);
        assert!(bin.take(chosen).unwrap_err().settled);
        assert_eq!(fs::read_to_string(&path).unwrap(), "another");
        assert_eq!(records(root), before, "its record is gone");
        recycler.rename_into_bin(&path).unwrap();
    });
}

/// A drive letter that stands for a folder has no bin, and its files are
/// recorded under their real path by nobody.
#[test]
fn a_substituted_drive_is_left_to_the_shell() {
    with_recycler(|recycler, root| {
        let subst = |arguments: &[&OsStr]| {
            let done = Command::new("subst.exe").args(arguments).status().unwrap();
            assert!(done.success());
        };
        let letter = ('G'..='Z')
            .find(|letter| !Path::new(&format!(r"{letter}:\")).exists())
            .unwrap();
        let drive = format!("{letter}:");
        fs::write(root.join("kept.txt"), "kept").unwrap();
        subst(&[drive.as_ref(), root.as_os_str()]);
        let there = PathBuf::from(format!(r"{drive}\kept.txt"));
        let reason = recycler.rename_into_bin(&there);
        subst(&[drive.as_ref(), "/D".as_ref()]);
        assert!(reason.is_err());
        assert_eq!(fs::read_to_string(root.join("kept.txt")).unwrap(), "kept");
    });
}

/// A real sync root: its files are cloud placeholders, as OneDrive's are,
/// though their content is on the disk.
#[test]
fn a_sync_providers_files_are_left_to_the_shell() {
    use windows::Win32::Storage::CloudFilters::{
        CfConvertToPlaceholder, CfRegisterSyncRoot, CfUnregisterSyncRoot, CF_CONVERT_FLAG_NONE,
        CF_HYDRATION_POLICY_FULL, CF_POPULATION_POLICY_ALWAYS_FULL, CF_REGISTER_FLAG_NONE,
        CF_SYNC_POLICIES, CF_SYNC_REGISTRATION,
    };
    with_recycler(|recycler, root| {
        let cloud = root.join("sync root");
        tree(&cloud);
        let name = shell_filesystem_name(&cloud);
        let identity = [1u8; 4];
        let registration = CF_SYNC_REGISTRATION {
            StructSize: size_of::<CF_SYNC_REGISTRATION>() as u32,
            ProviderName: w!("Explorer test"),
            ProviderVersion: w!("1"),
            SyncRootIdentity: identity.as_ptr().cast(),
            SyncRootIdentityLength: 4,
            ..Default::default()
        };
        let mut policies = CF_SYNC_POLICIES {
            StructSize: size_of::<CF_SYNC_POLICIES>() as u32,
            ..Default::default()
        };
        policies.Hydration.Primary = CF_HYDRATION_POLICY_FULL;
        policies.Population.Primary = CF_POPULATION_POLICY_ALWAYS_FULL;
        let cloud_name = PCWSTR(name.as_ptr());
        unsafe { CfRegisterSyncRoot(cloud_name, &registration, &policies, CF_REGISTER_FLAG_NONE) }
            .unwrap();
        let nested = cloud.join("nested");
        let file = nested.join("b.bin");
        let opened = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&file)
            .unwrap();
        let converted = unsafe {
            CfConvertToPlaceholder(
                HANDLE(opened.as_raw_handle()),
                Some(identity.as_ptr().cast()),
                4,
                CF_CONVERT_FLAG_NONE,
                None,
                None,
            )
        };
        drop(opened);
        let reasons = [&file, &nested, &cloud].map(|path| recycler.rename_into_bin(path));
        unsafe { CfUnregisterSyncRoot(cloud_name) }.unwrap();
        converted.unwrap();
        for reason in reasons {
            let reason = reason.unwrap_err().reason;
            assert!(
                reason.contains("cloud") || reason.contains("does not open plainly"),
                "{reason}"
            );
        }
        assert_eq!(fs::read(&file).unwrap(), vec![7; 3000]);
    });
}

/// The workflow attaches a FAT32 volume and names it.
#[test]
#[ignore = "needs TAURI_FAT32_ROOT"]
fn a_drive_that_is_not_ntfs_is_left_to_the_shell() {
    let root = PathBuf::from(std::env::var_os("TAURI_FAT32_ROOT").expect("a FAT32 volume"));
    std::thread::spawn(move || {
        let path = root.join("kept.txt");
        fs::write(&path, "kept").unwrap();
        let mut recycler = Recycler::new().unwrap();
        assert!(recycler.rename_into_bin(&path).is_err());
        let bin = Bin::of_drive(drive_letter(&path).unwrap());
        let reason = bin.err().expect("no bin to rename into").reason;
        assert!(reason.contains("NTFS"), "{reason}");
        assert_eq!(fs::read_to_string(&path).unwrap(), "kept");
        fs::remove_file(&path).unwrap();
    })
    .join()
    .unwrap();
}

/// What each way of deleting and of bringing back costs, for
/// `docs/windows-file-operations.md`:
/// `cargo test -p explorer-platform --lib recycle_speed -- --ignored --nocapture`
#[test]
#[ignore = "a measurement"]
fn recycle_speed() {
    fn timed<T>(what: &str, work: impl FnOnce() -> T) -> T {
        let started = std::time::Instant::now();
        let done = work();
        println!("{what}\t{:.0} ms", started.elapsed().as_secs_f64() * 1e3);
        done
    }
    fn files(at: &Path, count: usize) -> Vec<PathBuf> {
        let file = |i: usize| {
            let folder = at.join(format!("d{:03}", i / 100));
            if i.is_multiple_of(100) {
                fs::create_dir_all(&folder).unwrap();
            }
            let path = folder.join(format!("f{i}"));
            fs::write(&path, [7; 2000]).unwrap();
            path
        };
        (0..count).map(file).collect()
    }
    with_recycler(|recycler, root| {
        let tree = root.join("tree");
        for _ in 0..3 {
            files(&tree, 17_000);
            let fast = timed("folder of 17,000: recycle, rename", || {
                recycler.rename_into_bin(&tree).unwrap()
            });
            timed("folder of 17,000: restore, Shell", || {
                restore_exact(&recycler.apartment, &request(&tree, &fast)).unwrap()
            });
            let slow = timed("folder of 17,000: recycle, Shell", || {
                delete_item(&recycler.apartment, &tree).unwrap()
            });
            timed("folder of 17,000: purge, Shell", || {
                purge_exact(&recycler.apartment, slow.artifact.as_ref().unwrap()).unwrap()
            });
            files(&tree, 17_000);
            let again = recycler.rename_into_bin(&tree).unwrap();
            timed("folder of 17,000: purge, ours", || {
                windows_purge::purge_exact(&recycler.apartment, again.artifact.as_ref().unwrap())
                    .unwrap()
            });
            files(&tree, 17_000);
            timed("folder of 17,000: delete for good", || {
                crate::files::windows_removal::remove_tree(&tree).unwrap()
            });
            let many = files(&tree, 200);
            timed("200 files: recycle, rename", || {
                for path in &many {
                    recycler.rename_into_bin(path).unwrap();
                }
            });
            let many = files(&tree, 200);
            let gone = timed("200 files: recycle, Shell", || {
                let delete = |path: &PathBuf| delete_item(&recycler.apartment, path).unwrap();
                many.iter().map(delete).collect::<Vec<_>>()
            });
            timed("200 files: purge, Shell", || {
                for item in &gone {
                    purge_exact(&recycler.apartment, item.artifact.as_ref().unwrap()).unwrap();
                }
            });
            let many = files(&tree, 200);
            let gone: Vec<_> = (many.iter())
                .map(|path| recycler.rename_into_bin(path).unwrap())
                .collect();
            timed("200 files: purge, ours", || {
                for item in &gone {
                    windows_purge::purge_exact(
                        &recycler.apartment,
                        item.artifact.as_ref().unwrap(),
                    )
                    .unwrap();
                }
            });
            fs::remove_dir_all(&tree).unwrap();
        }
    });
}
