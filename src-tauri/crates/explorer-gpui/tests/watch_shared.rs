//! WATCH-1: the production watcher's folder watches share one native
//! watcher per filesystem, so the OS watch budget (Linux allows 128 inotify
//! instances per user by default) does not limit how many folders the
//! shell can watch. Its own test binary: the inotify instances, watches and
//! threads it counts in `/proc/self` are this file's alone, and its tests
//! take turns.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use explorer_gpui::model::watch::{Changes, DirWatcher, NotifyWatcher};

static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> std::sync::MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(|e| e.into_inner())
}

/// This process's inotify instances and, across them, native watches.
#[cfg(target_os = "linux")]
fn inotify() -> (usize, usize) {
    let mut instances = 0;
    let mut watches = 0;
    for fd in std::fs::read_dir("/proc/self/fd").unwrap().flatten() {
        let is_inotify = std::fs::read_link(fd.path())
            .is_ok_and(|target| target.as_os_str() == "anon_inode:inotify");
        if !is_inotify {
            continue;
        }
        instances += 1;
        let info = Path::new("/proc/self/fdinfo").join(fd.file_name());
        watches += std::fs::read_to_string(info)
            .unwrap_or_default()
            .lines()
            .filter(|line| line.starts_with("inotify wd:"))
            .count();
    }
    (instances, watches)
}

/// Waits up to 5 s for `done`.
fn eventually(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !done() {
        assert!(Instant::now() < deadline, "{what}: not within 5 s");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Writes in `dir` until `rx` hears it, then drains.
fn heard(rx: &mut Changes, dir: &Path, what: &str) {
    let mut n = 0;
    eventually(what, || {
        std::fs::write(dir.join("probe.txt"), n.to_string()).unwrap();
        n += 1;
        std::thread::sleep(Duration::from_millis(50));
        rx.try_recv().is_ok()
    });
    std::thread::sleep(Duration::from_millis(100));
    while rx.try_recv().is_ok() {}
}

#[test]
fn three_hundred_folder_watches_all_hear_changes_through_one_native_watcher() {
    let _serial = serial();
    let base = tempfile::tempdir().unwrap();
    let dirs: Vec<PathBuf> = (0..300)
        .map(|i| {
            let dir = base.path().join(format!("folder-{i}"));
            std::fs::create_dir(&dir).unwrap();
            dir
        })
        .collect();
    #[cfg(target_os = "linux")]
    let (instances_before, _) = inotify();

    let mut watches: Vec<_> = dirs
        .iter()
        .map(|dir| {
            NotifyWatcher
                .watch(dir)
                .unwrap_or_else(|| panic!("{} was refused", dir.display()))
        })
        .collect();
    #[cfg(target_os = "linux")]
    {
        let (instances, _) = inotify();
        assert!(
            instances <= instances_before + 1,
            "300 folder watches made {} inotify instances",
            instances - instances_before
        );
    }

    // Registered before `watch` returned: one write each is heard.
    for dir in &dirs {
        std::fs::write(dir.join("new.txt"), "x").unwrap();
    }
    let mut deaf: Vec<usize> = (0..dirs.len()).collect();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !deaf.is_empty() {
        deaf.retain(|&i| watches[i].1.try_recv().is_err());
        assert!(
            Instant::now() < deadline,
            "{} of 300 watches heard nothing, first {}",
            deaf.len(),
            deaf.first().map_or(0, |&i| i)
        );
        std::thread::sleep(Duration::from_millis(20));
    }

    drop(watches);
    #[cfg(target_os = "linux")]
    eventually("the last watch closing the shared native watcher", || {
        inotify().0 == instances_before
    });
}

#[test]
fn views_on_one_folder_share_its_native_watch_until_the_last_goes() {
    let _serial = serial();
    let base = tempfile::tempdir().unwrap();
    let dir = base.path().join("shown");
    std::fs::create_dir(&dir).unwrap();
    #[cfg(target_os = "linux")]
    let before = inotify();

    let (first, a) = NotifyWatcher.watch(&dir).expect("first view");
    #[cfg(target_os = "linux")]
    let one = inotify();
    let (second, mut b) = NotifyWatcher.watch(&dir).expect("second view");
    #[cfg(target_os = "linux")]
    assert_eq!(
        inotify(),
        one,
        "a second view on a folder adds nothing native"
    );

    drop((first, a));
    heard(&mut b, &dir, "the surviving view");
    // The first view's release has been reconciled by now; still heard.
    std::thread::sleep(Duration::from_millis(200));
    heard(
        &mut b,
        &dir,
        "the surviving view, after the release settled",
    );

    drop(second);
    #[cfg(target_os = "linux")]
    eventually("the last view's drop removing the native watch", || {
        inotify() == before
    });

    // Repositories are shared per root the same way.
    let repo = base.path().join("repo");
    std::fs::create_dir_all(repo.join("src")).unwrap();
    let (first, mut a) = NotifyWatcher.watch_repo(&repo).expect("first repo view");
    // Its recursive registration runs on the watch's own thread.
    heard(&mut a, &repo.join("src"), "the first repository view");
    #[cfg(target_os = "linux")]
    let one = inotify().0;
    let (second, mut b) = NotifyWatcher.watch_repo(&repo).expect("second repo view");
    #[cfg(target_os = "linux")]
    assert_eq!(
        inotify().0,
        one,
        "a second view on a repository adds no watcher"
    );
    drop((first, a));
    heard(&mut b, &repo.join("src"), "the surviving repository view");
    drop(second);
    #[cfg(target_os = "linux")]
    eventually(
        "the last repository view's drop closing its watcher",
        || inotify() == before,
    );
}

/// A folder open in one view and, through a symlink, in another: inotify
/// keeps one watch per inode in an instance, so both spellings must be one
/// watch, or only the spelling registered last hears.
#[cfg(unix)]
#[test]
fn a_folder_and_a_symlink_to_it_both_hear_changes() {
    let _serial = serial();
    let base = tempfile::tempdir().unwrap();
    let real = base.path().join("real");
    std::fs::create_dir(&real).unwrap();
    let link = base.path().join("link");
    std::os::unix::fs::symlink(&real, &link).unwrap();

    let (_real_guard, mut real_rx) = NotifyWatcher.watch(&real).expect("real");
    let (_link_guard, mut link_rx) = NotifyWatcher.watch(&link).expect("link");
    heard(&mut real_rx, &real, "the view on the folder");
    heard(&mut link_rx, &real, "the view through the symlink");
}

/// Closing the symlink's view must not remove the watch the folder's own
/// view hears through (one inode, one native watch).
#[cfg(unix)]
#[test]
fn closing_a_symlink_view_keeps_the_real_folders_view_hearing() {
    let _serial = serial();
    let base = tempfile::tempdir().unwrap();
    let real = base.path().join("real");
    std::fs::create_dir(&real).unwrap();
    let link = base.path().join("link");
    std::os::unix::fs::symlink(&real, &link).unwrap();

    let link_view = NotifyWatcher.watch(&link).expect("link");
    let (_real_guard, mut real_rx) = NotifyWatcher.watch(&real).expect("real");
    heard(&mut real_rx, &real, "the folder's view, before");
    drop(link_view);
    std::thread::sleep(Duration::from_millis(300));
    heard(
        &mut real_rx,
        &real,
        "the folder's view, after the symlink's closed",
    );
}

/// This process's threads named `name`.
#[cfg(target_os = "linux")]
fn threads(name: &str) -> usize {
    let tasks = std::fs::read_dir("/proc/self/task").unwrap().flatten();
    tasks
        .filter(|task| {
            std::fs::read_to_string(task.path().join("comm")).is_ok_and(|comm| comm.trim() == name)
        })
        .count()
}

/// A filesystem's registry worker lasts only while it watches something:
/// one per filesystem ever watched (every FUSE, NFS or USB mount gets a new
/// device number) would accumulate for the process.
#[cfg(target_os = "linux")]
#[test]
fn a_filesystems_worker_ends_once_it_watches_nothing() {
    let _serial = serial();
    eventually("earlier tests' workers ending", || {
        threads("dir-watch") == 0
    });
    let dir = tempfile::tempdir().unwrap();
    let view = NotifyWatcher.watch(dir.path()).expect("watch");
    assert_eq!(threads("dir-watch"), 1, "one worker for the filesystem");
    drop(view);
    eventually("the worker ending with the last view", || {
        threads("dir-watch") == 0
    });
    let (_view, mut rx) = NotifyWatcher.watch(dir.path()).expect("watch again");
    heard(&mut rx, dir.path(), "a view on the filesystem watched anew");
}

/// Known limit (WATCH-1 row): a directory is keyed by its canonical path
/// when registered, so a view on a symlink that is then retargeted
/// (`ln -sfn b link`) keeps watching the old target, though its re-reads
/// list the new one.
#[cfg(unix)]
#[test]
#[ignore = "known limit: a retargeted symlink keeps its old target's watch"]
fn a_view_on_a_retargeted_symlink_hears_its_new_target() {
    let _serial = serial();
    let base = tempfile::tempdir().unwrap();
    let (a, b) = (base.path().join("a"), base.path().join("b"));
    std::fs::create_dir(&a).unwrap();
    std::fs::create_dir(&b).unwrap();
    let link = base.path().join("link");
    std::os::unix::fs::symlink(&a, &link).unwrap();
    let (_view, mut rx) = NotifyWatcher.watch(&link).expect("link");
    heard(&mut rx, &link, "the view through the link");

    let next = base.path().join("link.next");
    std::os::unix::fs::symlink(&b, &next).unwrap();
    std::fs::rename(&next, &link).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    while rx.try_recv().is_ok() {}
    heard(&mut rx, &b, "the view, in the link's new target");
}

/// Mounts tmpfs over `dir`, or unmounts it: only inside a private user and
/// mount namespace (see [`a_view_hears_a_filesystem_mounted_over_its_folder`]).
#[cfg(target_os = "linux")]
fn mount(args: &[&str], dir: &Path) {
    let status = std::process::Command::new(args[0])
        .args(&args[1..])
        .arg(dir)
        .status()
        .unwrap();
    assert!(status.success(), "{args:?} {}", dir.display());
}

/// A filesystem mounted over a watched folder: the path now names the new
/// filesystem's root, whose changes reach the view. Needs a private mount
/// namespace, so it is ignored in a plain run; run it (no root needed) as
/// `unshare -Urm <the watch_shared test binary> --ignored --test-threads=1 mounted`.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "mounts: run inside `unshare -Urm`"]
fn a_view_hears_a_filesystem_mounted_over_its_folder() {
    let _serial = serial();
    let base = tempfile::tempdir().unwrap();
    let dir = base.path().join("mnt");
    std::fs::create_dir(&dir).unwrap();
    let (view, mut rx) = NotifyWatcher.watch(&dir).expect("dir");
    heard(&mut rx, &dir, "the view before the mount");
    mount(&["mount", "-t", "tmpfs", "watch-test"], &dir);
    std::thread::sleep(Duration::from_millis(800));
    while rx.try_recv().is_ok() {}
    heard(
        &mut rx,
        &dir,
        "the view, on the filesystem mounted over its folder",
    );
    drop(view);
    mount(&["umount"], &dir);
}

/// The watched folder is a mount point and is unmounted: the path names
/// the directory underneath, whose changes reach the view. Run as
/// [`a_view_hears_a_filesystem_mounted_over_its_folder`] says.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "mounts: run inside `unshare -Urm`"]
fn a_view_hears_the_folder_under_an_unmounted_mount_point() {
    let _serial = serial();
    let base = tempfile::tempdir().unwrap();
    let dir = base.path().join("mnt");
    std::fs::create_dir(&dir).unwrap();
    mount(&["mount", "-t", "tmpfs", "watch-test"], &dir);
    let (_view, mut rx) = NotifyWatcher.watch(&dir).expect("dir");
    heard(&mut rx, &dir, "the view on the mount");
    mount(&["umount"], &dir);
    std::thread::sleep(Duration::from_millis(800));
    while rx.try_recv().is_ok() {}
    heard(
        &mut rx,
        &dir,
        "the view, on the folder under the unmounted mount point",
    );
}
