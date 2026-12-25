//! #2413: a real remote FUSE mount. `rclone mount` needs no account: it mounts
//! a local folder, whose changes the mount's inotify never reports. Needs
//! rclone, `fusermount3` and `/dev/fuse`, so run by hand:
//! `cargo nextest run --test watch_remote --run-ignored all`.
#![cfg(target_os = "linux")]

use std::path::PathBuf;
use std::process::{Child, Command};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use explorer_gpui::model::watch::{Changes, DirWatcher, NotifyWatcher, REMOTE_POLL};

struct Mount {
    dir: tempfile::TempDir,
    rclone: Child,
}

impl Mount {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        for name in ["far", "near"] {
            std::fs::create_dir(dir.path().join(name)).unwrap();
        }
        std::fs::write(dir.path().join("far/one.txt"), "one").unwrap();
        let rclone = Command::new("rclone")
            .args(["mount", "--config=", "--dir-cache-time=1s"])
            .args([dir.path().join("far"), dir.path().join("near")])
            .spawn()
            .unwrap();
        let mount = Self { dir, rclone };
        let deadline = Instant::now() + Duration::from_secs(10);
        while !mount.near().join("one.txt").exists() {
            assert!(Instant::now() < deadline, "rclone did not mount");
            std::thread::sleep(Duration::from_millis(50));
        }
        mount
    }

    fn far(&self) -> PathBuf {
        self.dir.path().join("far")
    }

    fn near(&self) -> PathBuf {
        self.dir.path().join("near")
    }

    fn signal(&self, signal: i32) {
        // SAFETY: the rclone this test started and has not waited for.
        unsafe { libc::kill(self.rclone.id() as i32, signal) };
    }
}

impl Drop for Mount {
    fn drop(&mut self) {
        self.signal(libc::SIGCONT);
        let _ = Command::new("fusermount3")
            .args(["-u", "-z"])
            .arg(self.near())
            .status();
        let _ = self.rclone.kill();
        let _ = self.rclone.wait();
    }
}

fn heard(rx: &mut Changes, within: Duration) -> bool {
    let deadline = Instant::now() + within;
    while Instant::now() < deadline {
        if rx.try_recv().is_ok() {
            std::thread::sleep(Duration::from_millis(300));
            while rx.try_recv().is_ok() {}
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    false
}

#[test]
#[ignore = "needs rclone and FUSE"]
fn changes_made_behind_a_remote_mount_are_heard_and_nothing_else_is() {
    let mount = Mount::new();
    let (_guard, mut rx) = NotifyWatcher.watch(&mount.near()).expect("watched");
    assert!(
        !heard(&mut rx, REMOTE_POLL * 5 / 2),
        "an unchanged folder was announced"
    );
    let far = mount.far();
    std::fs::write(far.join("two.txt"), "2").unwrap();
    assert!(heard(&mut rx, REMOTE_POLL * 2), "a new file");
    std::fs::write(far.join("two.txt"), "longer").unwrap();
    assert!(heard(&mut rx, REMOTE_POLL * 2), "a file rewritten");
    std::fs::remove_file(far.join("two.txt")).unwrap();
    assert!(heard(&mut rx, REMOTE_POLL * 2), "a file removed");
}

#[test]
#[ignore = "needs rclone and FUSE"]
fn a_hung_mount_holds_up_no_folder_elsewhere_and_is_heard_again_later() {
    let mount = Mount::new();
    let (_guard, mut rx) = NotifyWatcher.watch(&mount.near()).expect("watched");
    mount.signal(libc::SIGSTOP);
    std::thread::sleep(REMOTE_POLL + Duration::from_secs(1));
    let local = tempfile::tempdir().unwrap();
    let begun = Instant::now();
    let (_local_guard, mut local_rx) = NotifyWatcher.watch(local.path()).expect("watched");
    std::fs::write(local.path().join("x"), "x").unwrap();
    assert!(
        heard(&mut local_rx, Duration::from_secs(2)),
        "a local change"
    );
    assert!(begun.elapsed() < Duration::from_secs(3));
    std::fs::write(mount.far().join("two.txt"), "2").unwrap();
    mount.signal(libc::SIGCONT);
    assert!(heard(&mut rx, REMOTE_POLL * 3), "a change once it answers");
}

/// A screen of folder tiles would be a screen of folders listed again and
/// again; one that a view also lists is looked at.
#[test]
#[ignore = "needs rclone and FUSE"]
fn a_folder_drawn_only_as_a_preview_is_not_looked_at() {
    let mount = Mount::new();
    let watch = (NotifyWatcher.preview_registration(&mount.near()).work)();
    let (_guard, mut rx) = watch.expect("watched");
    std::fs::write(mount.far().join("two.txt"), "2").unwrap();
    assert!(!heard(&mut rx, REMOTE_POLL * 5 / 2));
    let (_listed, _rx) = NotifyWatcher.watch(&mount.near()).expect("watched");
    std::fs::write(mount.far().join("three.txt"), "3").unwrap();
    assert!(heard(&mut rx, REMOTE_POLL * 5 / 2));
}

/// Git reads a whole work tree, folder by folder: not over a network unasked.
#[test]
#[ignore = "needs rclone and FUSE"]
fn git_is_not_read_on_a_remote_mount_and_is_on_the_folder_itself() {
    use explorer_gpui::model::git::{load_badges, load_scm};
    use explorer_gpui::model::pane::read_listing;
    let mount = Mount::new();
    let repo = mount.far().join("repo");
    git2::Repository::init(&repo).unwrap();
    std::fs::write(repo.join("untracked"), "x").unwrap();
    let near = mount.near().join("repo");
    let deadline = Instant::now() + Duration::from_secs(5);
    while !near.join(".git").exists() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(100));
    }
    let badges = |dir: &PathBuf| load_badges(dir.to_str().unwrap(), &AtomicBool::new(false));
    assert_eq!(badges(&repo).unwrap().statuses.len(), 1);
    assert_eq!(badges(&near).unwrap(), Default::default());
    let scm = |dir: &PathBuf| {
        let scans = explorer_gpui::model::status_scan::StatusScans::default();
        load_scm(&scans, dir.to_str().unwrap(), Instant::now())
    };
    assert!(scm(&repo).is_ok());
    assert!(scm(&near).unwrap_err().contains("remote folder"));
    assert!(NotifyWatcher.watch_repo(&repo).is_some());
    assert!(NotifyWatcher.watch_repo(&near).is_none());
    let marked = |dir: PathBuf| {
        let listing = read_listing(dir.to_str().unwrap()).unwrap();
        (0..listing.len() as u32).any(|i| listing.row(i).unwrap().is_git_repo())
    };
    assert!(marked(mount.far()));
    assert!(!marked(mount.near()));
}
