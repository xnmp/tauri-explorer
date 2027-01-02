//! How much the folders on screen hold (#2635), and when to measure one
//! again. Measuring walks everything in the folder, so an answer stands until
//! the folder is seen to change, or for a while in proportion to what it cost:
//! a change deep inside does not show from outside.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use super::paths::is_within;

/// Answers kept: many more than windows show at once.
const CAPACITY: usize = 4096;
/// How long an answer stands for a folder not seen to change, at the least.
const STANDS: Duration = Duration::from_secs(60);
/// The same as a multiple of what it took, so that looking at a folder keeps
/// the disk busy for a twentieth of the time at most.
const STANDS_PER_WALK: u32 = 20;

/// The modified time a folder is listed with.
pub type Modified = (Option<i64>, u32);

#[derive(Debug, Clone, Copy)]
struct Version {
    modified: Modified,
    /// How many changes inside it this app knows of.
    changes: u64,
}

struct Answer {
    bytes: Option<u64>,
    of: Version,
    at: Instant,
    took: Duration,
}

#[derive(Default)]
struct Folder {
    changes: u64,
    answer: Option<Answer>,
}

/// A walk of `path`, given back to [`FolderSizes::finish`] with its answer.
#[derive(Debug)]
pub struct Walk {
    pub path: String,
    of: Version,
    started: Instant,
}

#[derive(Default)]
pub struct FolderSizes(HashMap<String, Folder>);

impl FolderSizes {
    /// What `path` held when last measured.
    pub fn bytes(&self, path: &str) -> Option<u64> {
        self.0.get(path)?.answer.as_ref()?.bytes
    }

    /// The walk `path`, listed as `modified`, is due.
    pub fn due(&mut self, path: &str, modified: Modified, now: Instant) -> Option<Walk> {
        if self.0.len() >= CAPACITY && !self.0.contains_key(path) {
            self.0.clear();
        }
        let folder = self.0.entry(path.to_string()).or_default();
        let of = Version {
            modified,
            changes: folder.changes,
        };
        let due = folder.answer.as_ref().is_none_or(|answer| {
            // Another pane may list it as it was before.
            let stands = if answer.of.modified >= modified {
                STANDS.max(answer.took * STANDS_PER_WALK)
            } else {
                // One that keeps changing is walked half the time at most.
                answer.took
            };
            answer.of.changes != of.changes || now.saturating_duration_since(answer.at) >= stands
        });
        due.then(|| Walk {
            path: path.to_string(),
            of,
            started: now,
        })
    }

    pub fn finish(&mut self, walk: Walk, bytes: Option<u64>, now: Instant) {
        self.0.entry(walk.path).or_default().answer = Some(Answer {
            bytes,
            of: walk.of,
            at: now,
            took: now.saturating_duration_since(walk.started),
        });
    }

    /// The contents of `dir` changed, and so did every folder around it.
    pub fn changed(&mut self, dir: &str) {
        for (path, folder) in &mut self.0 {
            folder.changes += u64::from(is_within(dir, path));
        }
    }

    /// Any of them may have changed.
    pub fn all_changed(&mut self) {
        self.0.values_mut().for_each(|folder| folder.changes += 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LISTED: Modified = (Some(1), 0);

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    /// `/a/b` measured at `now` in `took`, as 10 bytes.
    fn measured(now: Instant, took: Duration) -> FolderSizes {
        let mut sizes = FolderSizes::default();
        let walk = sizes.due("/a/b", LISTED, now).expect("never measured");
        sizes.finish(walk, Some(10), now + took);
        sizes
    }

    #[test]
    fn a_folder_is_measured_once_then_again_when_its_answer_is_old() {
        let now = Instant::now();
        let mut sizes = measured(now, secs(0));
        assert_eq!(sizes.bytes("/a/b"), Some(10));
        assert!(sizes.due("/a/b", LISTED, now + secs(59)).is_none());
        assert!(sizes.due("/a/b", LISTED, now + secs(60)).is_some());
        // The old answer shows until the new one is in.
        assert_eq!(sizes.bytes("/a/b"), Some(10));
    }

    #[test]
    fn an_answer_that_took_long_stands_longer() {
        let now = Instant::now();
        let mut sizes = measured(now, secs(10));
        assert!(sizes.due("/a/b", LISTED, now + secs(200)).is_none());
        assert!(sizes.due("/a/b", LISTED, now + secs(210)).is_some());
    }

    #[test]
    fn a_changed_folder_is_measured_again() {
        let now = Instant::now();
        let mut sizes = measured(now, secs(0));
        assert!(sizes.due("/a/b", (Some(2), 0), now).is_some());
        for (dir, due) in [
            ("/a/b/c/d", true),
            ("/a/b", true),
            ("/a", false),
            ("/a/bc", false),
        ] {
            let mut sizes = measured(now, secs(0));
            sizes.changed(dir);
            assert_eq!(sizes.due("/a/b", LISTED, now).is_some(), due, "{dir}");
        }
        sizes.all_changed();
        assert!(sizes.due("/a/b", LISTED, now).is_some());
    }

    /// Two panes that list it apart would have it measured in turns, forever.
    #[test]
    fn an_older_listing_of_a_folder_is_no_change() {
        let now = Instant::now();
        let mut sizes = measured(now, secs(0));
        assert!(sizes.due("/a/b", (Some(0), 9), now).is_none());
        assert!(sizes.due("/a/b", (Some(1), 1), now).is_some());
    }

    #[test]
    fn a_change_during_the_walk_is_not_missed() {
        let now = Instant::now();
        let mut sizes = FolderSizes::default();
        let walk = sizes.due("/a/b", LISTED, now).unwrap();
        sizes.changed("/a/b");
        sizes.finish(walk, Some(10), now);
        assert!(sizes.due("/a/b", LISTED, now).is_some());
    }

    #[test]
    fn a_large_folder_that_keeps_changing_is_left_alone_half_the_time() {
        let now = Instant::now();
        let mut sizes = measured(now, secs(10));
        let newer = (Some(2), 0);
        assert!(sizes.due("/a/b", newer, now + secs(15)).is_none());
        assert!(sizes.due("/a/b", newer, now + secs(20)).is_some());
        // What this app did, and F5, show at once.
        sizes.changed("/a/b");
        assert!(sizes.due("/a/b", newer, now + secs(15)).is_some());
    }
}
