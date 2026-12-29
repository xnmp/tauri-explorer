//! The paths a watch is asked for by, and the one each is registered under.

use super::{Mode, Notice, Notify};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

/// Where a requested spelling is registered (PLAT-2). inotify keeps one
/// watch per inode in an instance, and `notify` reports it under the spelling
/// added last, so two spellings of one directory (a symlink and its target, or
/// a root and another root's parent through a symlink) shared one watch that
/// only one spelling heard and either's removal ended.
#[derive(Clone)]
pub(super) struct Spelling {
    /// The directory's native path. Linux uses the canonical path, resolved
    /// again at every rebuild; a bind mount is a second canonical path and
    /// still aliases.
    pub(super) key: PathBuf,
    /// The spelling's name in its native parent, whose watch reports the
    /// spelling removed or renamed (a symlink root's own link).
    pub(super) entry: PathBuf,
}

/// Windows and macOS keep the spelling: Windows canonicalises to verbatim
/// `\\?\` paths that `notify` would report under, and inotify is Linux's.
pub(super) fn spelling(path: &Path) -> Spelling {
    #[cfg(target_os = "linux")]
    {
        let entry = match (path.parent(), path.file_name()) {
            (Some(parent), Some(name)) if !parent.as_os_str().is_empty() => parent
                .canonicalize()
                .map_or_else(|_| path.to_path_buf(), |parent| parent.join(name)),
            _ => path.to_path_buf(),
        };
        let key = path.canonicalize().unwrap_or_else(|_| entry.clone());
        Spelling { key, entry }
    }
    #[cfg(not(target_os = "linux"))]
    Spelling {
        key: path.to_path_buf(),
        entry: path.to_path_buf(),
    }
}

/// Each requested spelling's registration, shared with the callbacks.
pub(super) type Spelled = Arc<RwLock<HashMap<PathBuf, Spelling>>>;

/// Names every requested spelling in a notice about native keys: exactly for
/// roots, and by prefix for the paths a recursive observation reports.
pub(super) fn spelled(mode: Mode, spelled: Spelled, notify: Notify) -> Notify {
    Arc::new(move |notice| {
        let spell = |paths: &[PathBuf], prefix: bool| -> HashSet<PathBuf> {
            let spelled = spelled.read().unwrap();
            let mut spellings = HashSet::new();
            for (spelling, Spelling { key, .. }) in spelled.iter() {
                for path in paths {
                    match path.strip_prefix(key) {
                        Ok(rest) if rest.as_os_str().is_empty() => {
                            spellings.insert(spelling.clone());
                        }
                        Ok(rest) if prefix => {
                            spellings.insert(spelling.join(rest));
                        }
                        _ => {}
                    }
                }
            }
            spellings
        };
        let roots = |roots: Vec<PathBuf>| spell(&roots, false).into_iter().collect();
        match notice {
            Notice::Changed { path, names } => {
                for path in spell(&[path], mode == Mode::Recursive) {
                    notify(Notice::Changed { path, names });
                }
            }
            Notice::Lost(lost) => notify(Notice::Lost(roots(lost))),
            Notice::Invalidated(invalid) => notify(Notice::Invalidated(roots(invalid))),
            Notice::Restored {
                roots: restored,
                refresh,
            } => notify(Notice::Restored {
                roots: roots(restored),
                refresh,
            }),
            Notice::Wake => notify(Notice::Wake),
        }
    })
}
