//! One report for each burst of changes to a config file.

use std::collections::HashMap;
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Trailing debounce window. An editor's save can produce several events
/// (truncate, write, rename, chmod); one reload per settled file is enough.
const DEBOUNCE: Duration = Duration::from_millis(200);

/// Report a file once it has been quiet for the debounce window, so one
/// editor save yields one reload. Asleep while nothing changes (#2605).
pub(super) fn settle_changes(changes: &mpsc::Receiver<String>, on_settled: impl Fn(&str)) {
    // The changed names, by their latest event.
    let mut pending: HashMap<String, Instant> = HashMap::new();
    loop {
        let change = match pending.values().min() {
            Some(first) => changes.recv_timeout((*first + DEBOUNCE) - Instant::now()),
            None => changes.recv().map_err(Into::into),
        };
        match change {
            Ok(name) => {
                pending.insert(name, Instant::now());
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) if pending.is_empty() => return,
            Err(mpsc::RecvTimeoutError::Disconnected) => std::thread::sleep(DEBOUNCE),
        }
        for (name, _) in pending.extract_if(|_, last| last.elapsed() >= DEBOUNCE) {
            on_settled(&name);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A save's burst of events is one report, once it is over; a file that
    /// changes again later is reported again (#2605: without looking for
    /// changes meanwhile).
    #[test]
    fn a_burst_of_changes_settles_into_one_report_a_file() {
        const SETTINGS: &str = "settings.json";
        const BOOKMARKS: &str = "bookmarks.json";
        const KEYBINDINGS: &str = "keybindings.json";
        let (changed, changes) = mpsc::channel();
        let (settled, reports) = mpsc::channel();
        let settling = std::thread::spawn(move || {
            settle_changes(&changes, |name| {
                settled.send((name.to_string(), Instant::now())).unwrap();
            });
        });
        let send = |name: &str| changed.send(name.to_string()).unwrap();
        let next = || reports.recv_timeout(Duration::from_secs(5)).unwrap();
        for _ in 0..4 {
            send(SETTINGS);
            std::thread::sleep(Duration::from_millis(20));
        }
        let last = Instant::now();
        send(BOOKMARKS);
        let mut names = [next(), next()].map(|(name, at)| {
            // The last of the settings' events came 20 ms before the others.
            assert!(at + Duration::from_millis(40) >= last + DEBOUNCE, "{name}");
            name
        });
        names.sort();
        assert_eq!(names, [BOOKMARKS, SETTINGS]);
        send(SETTINGS);
        assert_eq!(next().0, SETTINGS);
        // What was still unsettled when the watcher went is reported.
        send(KEYBINDINGS);
        drop(changed);
        assert_eq!(next().0, KEYBINDINGS);
        settling.join().unwrap();
        assert!(reports.try_recv().is_err(), "nothing twice");
    }
}
