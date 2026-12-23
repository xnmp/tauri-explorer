//! App-owned file open history (`domain/open-history.ts`, #1525): when this
//! app last launched each file, behind the Details "Date opened" column, and
//! the OS recent-files merge (#1526). Pure: `model::open_history` owns
//! loading and saving the shared `open-history.json` document.
//!
//! The document format is the WebView's (`{"version":1,"entries":{path:
//! ms}}`), so both shells read and extend one history. Keys are
//! `directoryKey` identities: forward slashes, no trailing slash, Windows
//! paths case-folded.

use std::collections::HashMap;

/// Most files kept; recording past this evicts the least recently opened.
pub const CAPACITY: usize = 10_000;
/// Serialized documents above this are corrupt (the platform's own cap).
pub const MAX_TEXT: usize = 16 * 1024 * 1024;
const MAX_KEY_LENGTH: usize = 32_768;
/// ECMAScript's maximum Date value.
const MAX_TIME: f64 = 8.64e15;

pub type History = HashMap<String, i64>;

/// One change, applied identically live and on top of the stored document
/// when saving (`OpenHistoryOp`).
#[derive(Debug, Clone, PartialEq)]
pub enum Op {
    Open {
        path: String,
        at: i64,
    },
    /// An in-app rename or move: the entry (and a folder's descendants)
    /// keep their times.
    Move {
        from: String,
        to: String,
    },
    /// Deleted or trashed paths (and their descendants) leave the history.
    Forget {
        paths: Vec<String>,
    },
}

/// `directoryKey`.
pub fn key(path: &str) -> String {
    let forward = path.replace('\\', "/");
    let trimmed = if forward.len() > 1 {
        forward.trim_end_matches('/')
    } else {
        forward.as_str()
    };
    let trimmed = if trimmed.is_empty() { "/" } else { trimmed };
    let lower = trimmed.to_ascii_lowercase();
    if let Some(host) = ["//wsl$", "//wsl.localhost"].into_iter().find(|h| {
        lower.starts_with(h) && matches!(lower.as_bytes().get(h.len()), None | Some(b'/'))
    }) {
        return format!("{host}{}", &trimmed[host.len()..]);
    }
    let b = trimmed.as_bytes();
    let windows =
        (b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':') || trimmed.starts_with("//");
    if windows {
        // `toLowerCase`, not ASCII only: a non-ASCII Windows name must key
        // the WebView's row (shared history, PICK2-R2).
        trimmed.to_lowercase()
    } else {
        trimmed.to_string()
    }
}

fn valid_key(key: &str) -> bool {
    !key.is_empty() && key.len() <= MAX_KEY_LENGTH && !key.contains('\0')
}

fn valid_time(at: f64) -> bool {
    at.is_finite() && at > 0.0 && at <= MAX_TIME
}

/// When `path` was last opened (epoch ms).
pub fn last_opened(history: &History, path: &str) -> Option<i64> {
    history.get(&key(path)).copied()
}

/// Keeps the `capacity` most recently opened entries.
fn bound(history: &mut History, capacity: usize) {
    if history.len() <= capacity {
        return;
    }
    let mut entries: Vec<(String, i64)> = history.drain().collect();
    entries.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    entries.truncate(capacity);
    history.extend(entries);
}

fn is_within(key: &str, root: &str) -> bool {
    key == root
        || key
            .strip_prefix(root)
            .is_some_and(|rest| root.ends_with('/') || rest.starts_with('/'))
}

/// Applies `op` in place.
pub fn apply(history: &mut History, op: &Op, capacity: usize) {
    match op {
        Op::Open { path, at } => {
            let k = key(path);
            if !valid_key(&k) || !valid_time(*at as f64) {
                return;
            }
            // Max wins: a replayed or late older open never moves it back.
            let slot = history.entry(k).or_insert(0);
            *slot = (*slot).max(*at);
            bound(history, capacity);
        }
        Op::Move { from, to } => {
            let (from, to) = (key(from), key(to));
            if from == to || !valid_key(&to) {
                return;
            }
            let moving: Vec<(String, i64)> = history
                .iter()
                .filter(|(k, _)| is_within(k, &from))
                .map(|(k, v)| (k.clone(), *v))
                .collect();
            for (k, _) in &moving {
                history.remove(k);
            }
            for (k, at) in moving {
                let moved = format!("{to}{}", &k[from.len()..]);
                let slot = history.entry(moved).or_insert(0);
                *slot = (*slot).max(at);
            }
        }
        Op::Forget { paths } => {
            let roots: Vec<String> = paths.iter().map(|p| key(p)).collect();
            history.retain(|k, _| !roots.iter().any(|r| is_within(k, r)));
        }
    }
}

/// Applies `ops` in order (`replayOpenHistory`).
pub fn replay(mut history: History, ops: &[Op], capacity: usize) -> History {
    for op in ops {
        apply(&mut history, op, capacity);
    }
    history
}

/// Union; the later time wins for a shared path (`mergeOpenHistories`).
pub fn merge(a: &History, b: &History, capacity: usize) -> History {
    let mut merged = a.clone();
    for (k, at) in b {
        let slot = merged.entry(k.clone()).or_insert(0);
        *slot = (*slot).max(*at);
    }
    bound(&mut merged, capacity);
    merged
}

/// The more recent of the app's time and an OS source's (`newestOpened`).
pub fn newest(app: Option<i64>, os: Option<i64>) -> Option<i64> {
    let os = os.filter(|&t| valid_time(t as f64));
    match (app, os) {
        (Some(a), Some(o)) => Some(a.max(o)),
        (a, o) => a.or(o),
    }
}

pub fn serialize(history: &History) -> String {
    let mut entries: Vec<(&String, &i64)> = history.iter().collect();
    entries.sort();
    let entries: serde_json::Map<String, serde_json::Value> = entries
        .into_iter()
        .map(|(k, v)| (k.clone(), serde_json::Value::from(*v)))
        .collect();
    serde_json::json!({ "version": 1, "entries": entries }).to_string()
}

/// Parses a stored document. Anything malformed yields what is valid, at
/// worst an empty history; never an error (`parseOpenHistory`).
pub fn parse(text: &str, capacity: usize) -> History {
    let mut history = History::new();
    if text.is_empty() || text.len() > MAX_TEXT {
        return history;
    }
    let Ok(serde_json::Value::Object(doc)) = serde_json::from_str::<serde_json::Value>(text) else {
        return history;
    };
    let Some(serde_json::Value::Object(entries)) = doc.get("entries") else {
        return history;
    };
    for (k, at) in entries {
        if let Some(at) = at.as_f64().filter(|&t| valid_time(t)) {
            if valid_key(k) {
                history.insert(k.clone(), at as i64);
            }
        }
    }
    bound(&mut history, capacity);
    history
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open(path: &str, at: i64) -> Op {
        Op::Open {
            path: path.into(),
            at,
        }
    }

    #[test]
    fn keys_follow_directory_key() {
        assert_eq!(key("/home/u/a.txt"), "/home/u/a.txt");
        assert_eq!(key("/home/u/Dir/"), "/home/u/Dir");
        assert_eq!(key("/"), "/");
        assert_eq!(key("C:\\Users\\Me\\A.TXT"), "c:/users/me/a.txt");
        assert_eq!(key("\\\\wsl$\\Ubuntu\\Home\\A"), "//wsl$/Ubuntu/Home/A");
        assert_eq!(key("C:/Users/ÜNAL/Ä.txt"), "c:/users/ünal/ä.txt");
    }

    #[test]
    fn the_newest_open_wins_and_capacity_drops_the_oldest() {
        let mut h = History::new();
        apply(&mut h, &open("/a", 20), 2);
        apply(&mut h, &open("/a", 10), 2);
        assert_eq!(
            last_opened(&h, "/a"),
            Some(20),
            "an older replay never moves it back"
        );
        apply(&mut h, &open("/b", 30), 2);
        apply(&mut h, &open("/c", 40), 2);
        assert_eq!(last_opened(&h, "/a"), None, "least recent evicted");
        assert_eq!(h.len(), 2);
        apply(&mut h, &open("/d", -5), 2);
        apply(&mut h, &open("", 50), 2);
        assert_eq!(h.len(), 2, "invalid opens ignored");
    }

    #[test]
    fn moves_carry_descendants_and_forget_drops_them() {
        let mut h = History::new();
        for (p, t) in [("/d/x", 1), ("/d/sub/y", 2), ("/dz", 3)] {
            apply(&mut h, &open(p, t), CAPACITY);
        }
        apply(
            &mut h,
            &Op::Move {
                from: "/d".into(),
                to: "/e".into(),
            },
            CAPACITY,
        );
        assert_eq!(last_opened(&h, "/e/x"), Some(1));
        assert_eq!(last_opened(&h, "/e/sub/y"), Some(2));
        assert_eq!(
            last_opened(&h, "/dz"),
            Some(3),
            "a sibling prefix is not inside"
        );
        apply(
            &mut h,
            &Op::Forget {
                paths: vec!["/e".into()],
            },
            CAPACITY,
        );
        assert_eq!(h.len(), 1);
    }

    #[test]
    fn documents_round_trip_and_malformed_ones_read_what_is_valid() {
        let mut h = History::new();
        apply(&mut h, &open("/a b", 1_700_000_000_000), CAPACITY);
        assert_eq!(parse(&serialize(&h), CAPACITY), h);
        // The WebView's document parses as is.
        let webview = r#"{"version":1,"entries":{"/x":1600000000000,"/bad":"no","/neg":-1}}"#;
        assert_eq!(
            parse(webview, CAPACITY),
            History::from([("/x".into(), 1_600_000_000_000)])
        );
        for junk in ["", "{", "[]", r#"{"entries":[]}"#, "null"] {
            assert!(parse(junk, CAPACITY).is_empty(), "{junk:?}");
        }
        let huge = "x".repeat(MAX_TEXT + 1);
        assert!(parse(&huge, CAPACITY).is_empty());
    }

    #[test]
    fn merge_and_replay_keep_the_later_time() {
        let a = History::from([("/a".into(), 5), ("/b".into(), 1)]);
        let b = History::from([("/a".into(), 3), ("/c".into(), 7)]);
        let m = merge(&a, &b, CAPACITY);
        assert_eq!(
            m,
            History::from([("/a".into(), 5), ("/b".into(), 1), ("/c".into(), 7)])
        );
        let r = replay(m, &[open("/b", 9)], CAPACITY);
        assert_eq!(last_opened(&r, "/b"), Some(9));
    }

    /// #1526: an in-app open newer than the OS time wins, and the reverse.
    #[test]
    fn the_newer_of_app_and_os_times_shows() {
        assert_eq!(newest(Some(10), Some(20)), Some(20));
        assert_eq!(newest(Some(30), Some(20)), Some(30));
        assert_eq!(newest(None, Some(20)), Some(20));
        assert_eq!(newest(Some(10), None), Some(10));
        assert_eq!(newest(None, Some(-1)), None);
    }
}
