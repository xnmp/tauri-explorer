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
    // A thread names itself once it runs, which may be after `watch` returns.
    eventually("one worker for the filesystem", || {
        threads("dir-watch") == 1
    });
    drop(view);
    eventually("the worker ending with the last view", || {
        threads("dir-watch") == 0
    });
    let (_view, mut rx) = NotifyWatcher.watch(dir.path()).expect("watch again");
    heard(&mut rx, dir.path(), "a view on the filesystem watched anew");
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

/// A filesystem mounted over a watched folder leaves the old filesystem's
/// native watcher: the folder registers again on the new filesystem's, so
/// a network mount there that dies later hangs only its own registrations
/// (DV2-R2). Run as [`a_view_hears_a_filesystem_mounted_over_its_folder`]
/// says.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "mounts: run inside `unshare -Urm`"]
fn a_folder_mounted_over_leaves_its_old_filesystems_watcher() {
    use std::os::unix::fs::MetadataExt as _;
    let _serial = serial();
    let base = tempfile::tempdir().unwrap();
    let (local, point) = (base.path().join("local"), base.path().join("point"));
    std::fs::create_dir(&local).unwrap();
    std::fs::create_dir(&point).unwrap();
    let inode = |path: &Path| format!("ino:{:x} ", std::fs::metadata(path).unwrap().ino());
    let local_ino = inode(&local);
    let _local_view = NotifyWatcher.watch(&local).expect("local");
    let (_view, mut rx) = NotifyWatcher.watch(&point).expect("point");
    mount(&["mount", "-t", "tmpfs", "watch-test"], &point);
    let mounted_ino = inode(&point);
    std::thread::sleep(Duration::from_millis(800));
    heard(
        &mut rx,
        &point,
        "the view, on the filesystem mounted over its folder",
    );
    // The instance watching the local folder: none of its watches is on the
    // mounted filesystem's root.
    let mixed = std::fs::read_dir("/proc/self/fd")
        .unwrap()
        .flatten()
        .any(|fd| {
            let info = std::fs::read_to_string(Path::new("/proc/self/fdinfo").join(fd.file_name()))
                .unwrap_or_default();
            let watches: Vec<&str> = info
                .lines()
                .filter(|l| l.starts_with("inotify wd:"))
                .collect();
            let sdev = |line: &str| {
                line.split_whitespace()
                    .find(|w| w.starts_with("sdev:"))
                    .map(str::to_owned)
            };
            let local_dev = watches
                .iter()
                .find(|l| l.contains(&local_ino))
                .and_then(|l| sdev(l));
            local_dev.is_some_and(|dev| {
                watches
                    .iter()
                    .any(|l| l.contains(&mounted_ino) && sdev(l).as_ref() != Some(&dev))
            })
        });
    drop((_view, rx));
    std::thread::sleep(Duration::from_millis(300));
    mount(&["umount"], &point);
    assert!(
        !mixed,
        "the local filesystem's watcher registered the mounted root"
    );
}

/// A mount elsewhere (a USB stick, an AppImage's FUSE mount) changes no
/// watched folder, so no view hears anything. Run as
/// [`a_view_hears_a_filesystem_mounted_over_its_folder`] says.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "mounts: run inside `unshare -Urm`"]
fn an_unrelated_mount_wakes_no_view() {
    let _serial = serial();
    let base = tempfile::tempdir().unwrap();
    let elsewhere = base.path().join("elsewhere");
    std::fs::create_dir(&elsewhere).unwrap();
    let mut views: Vec<_> = (0..20)
        .map(|i| {
            let dir = base.path().join(format!("f{i}"));
            std::fs::create_dir(&dir).unwrap();
            NotifyWatcher.watch(&dir).expect("watch")
        })
        .collect();
    std::thread::sleep(Duration::from_millis(300));
    let drain = |rx: &mut Changes| std::iter::from_fn(|| rx.try_recv().ok()).count();
    views.iter_mut().for_each(|(_, rx)| {
        drain(rx);
    });
    mount(&["mount", "-t", "tmpfs", "watch-test"], &elsewhere);
    std::thread::sleep(Duration::from_millis(1000));
    let heard: Vec<usize> = views.iter_mut().map(|(_, rx)| drain(rx)).collect();
    mount(&["umount"], &elsewhere);
    assert!(
        heard.iter().all(|&n| n == 0),
        "messages per unrelated view: {heard:?}"
    );
}

/// A filesystem mounted over an ancestor of a watched folder, which exists
/// on it too: the view follows the folder there. Run as
/// [`a_view_hears_a_filesystem_mounted_over_its_folder`] says.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "mounts: run inside `unshare -Urm`"]
fn a_mount_over_an_ancestor_moves_the_folder() {
    let _serial = serial();
    let base = tempfile::tempdir().unwrap();
    let top = base.path().join("top");
    let sub = top.join("sub");
    std::fs::create_dir_all(&sub).unwrap();
    let (view, mut rx) = NotifyWatcher.watch(&sub).expect("sub");
    mount(&["mount", "-t", "tmpfs", "watch-test"], &top);
    std::fs::create_dir(&sub).unwrap();
    std::thread::sleep(Duration::from_millis(800));
    while rx.try_recv().is_ok() {}
    heard(
        &mut rx,
        &sub,
        "the view, on the filesystem mounted over its ancestor",
    );
    drop((view, rx));
    mount(&["umount"], &top);
}

/// A filesystem mounted over an ancestor of a watched folder that does not
/// exist on it: the view is told (it re-reads and finds the folder gone),
/// and no filesystem keeps watching the path. Run as
/// [`a_view_hears_a_filesystem_mounted_over_its_folder`] says.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "mounts: run inside `unshare -Urm`"]
fn a_mount_hiding_a_watched_folder_tells_its_view_and_unwatches_it() {
    let _serial = serial();
    let base = tempfile::tempdir().unwrap();
    let top = base.path().join("top");
    let sub = top.join("sub");
    std::fs::create_dir_all(&sub).unwrap();
    let (view, mut rx) = NotifyWatcher.watch(&sub).expect("sub");
    heard(&mut rx, &sub, "the view before the mount");
    mount(&["mount", "-t", "tmpfs", "watch-test"], &top);
    eventually("the view told its folder changed", || rx.try_recv().is_ok());
    eventually("no native watcher left", || {
        inotify().0 == 0 && threads("dir-watch") == 0
    });
    drop((view, rx));
    mount(&["umount"], &top);
}

/// Nested mount points: tmpfs at `top`, then at `top/inner`; a view on
/// `top/inner` follows the second mount and, after it goes, the first. Run
/// as [`a_view_hears_a_filesystem_mounted_over_its_folder`] says.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "mounts: run inside `unshare -Urm`"]
fn nested_mount_points_are_followed_both_ways() {
    let _serial = serial();
    let base = tempfile::tempdir().unwrap();
    let top = base.path().join("top");
    std::fs::create_dir(&top).unwrap();
    mount(&["mount", "-t", "tmpfs", "watch-test"], &top);
    let inner = top.join("inner");
    std::fs::create_dir(&inner).unwrap();
    let (view, mut rx) = NotifyWatcher.watch(&inner).expect("inner");
    mount(&["mount", "-t", "tmpfs", "watch-test"], &inner);
    std::thread::sleep(Duration::from_millis(800));
    while rx.try_recv().is_ok() {}
    heard(&mut rx, &inner, "the view, on the inner mount");
    mount(&["umount"], &inner);
    std::thread::sleep(Duration::from_millis(800));
    while rx.try_recv().is_ok() {}
    heard(&mut rx, &inner, "the view, back on the outer mount");
    drop((view, rx));
    mount(&["umount"], &top);
}
