//! The shell's per-user configuration directory and config-file write
//! targets (#2036): shared by the app's `config` module, the AI connection
//! store and the installed-plugin profile.

use crate::error::AppError;
use std::fs;
use std::path::{Path, PathBuf};

/// The per-user configuration root the app's directory lives in: the OS
/// config directory (`dirs::config_dir`), or a test's private root while a
/// [`ConfigRootOverride`] is alive.
pub fn config_root() -> Option<PathBuf> {
    #[cfg(any(test, feature = "test-support"))]
    if let Some(root) = test_root::current() {
        return Some(root);
    }
    dirs::config_dir()
}

/// Get the app config directory, creating it if needed.
pub fn config_dir() -> Result<PathBuf, AppError> {
    let base = config_root()
        .ok_or_else(|| AppError::Other("Could not determine config directory".into()))?;
    let dir = base.join("tauri-explorer");
    if !dir.exists() {
        fs::create_dir_all(&dir)
            .map_err(|e| AppError::Other(format!("Failed to create config dir: {}", e)))?;
    }
    Ok(dir)
}

/// Follow a config-file symlink chain without requiring the final target to
/// exist. `canonicalize` cannot resolve a dangling final link, which is a
/// valid dotfile-manager setup that a first app save should populate.
pub fn resolve_write_target(path: &Path) -> std::io::Result<PathBuf> {
    const MAX_SYMLINKS: usize = 40;
    let mut target = path.to_path_buf();
    let mut followed = 0;

    loop {
        match fs::symlink_metadata(&target) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                if followed == MAX_SYMLINKS {
                    return Err(std::io::Error::other(format!(
                        "Config symlink chain exceeds {MAX_SYMLINKS} links"
                    )));
                }
                let next = fs::read_link(&target)?;
                followed += 1;
                target = if next.is_absolute() {
                    next
                } else {
                    target
                        .parent()
                        .ok_or_else(|| std::io::Error::other("Symlink has no parent directory"))?
                        .join(next)
                };
            }
            Ok(_) => return Ok(target),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(target),
            Err(error) => return Err(error),
        }
    }
}

/// A private configuration root for real-platform tests (#2076). On macOS and
/// Windows `dirs::config_dir` ignores `XDG_CONFIG_HOME`, so a test there
/// cannot redirect the profile through the environment. The override is
/// process-wide, like the environment it stands in for. Release builds never
/// compile it: it exists only under `cfg(test)` and the `test-support`
/// feature.
#[cfg(any(test, feature = "test-support"))]
pub use test_root::ConfigRootOverride;

#[cfg(any(test, feature = "test-support"))]
mod test_root {
    use std::path::PathBuf;
    use std::sync::Mutex;

    static ROOT: Mutex<Option<PathBuf>> = Mutex::new(None);

    pub(super) fn current() -> Option<PathBuf> {
        ROOT.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Redirects [`config_root`](super::config_root) (and so
    /// [`config_dir`](super::config_dir)) to `root` until dropped, then
    /// restores the previous root.
    #[must_use = "the override ends when this guard is dropped"]
    pub struct ConfigRootOverride {
        previous: Option<PathBuf>,
    }

    impl ConfigRootOverride {
        pub fn new(root: impl Into<PathBuf>) -> Self {
            let mut slot = ROOT.lock().unwrap_or_else(|e| e.into_inner());
            let previous = slot.replace(root.into());
            Self { previous }
        }
    }

    impl Drop for ConfigRootOverride {
        fn drop(&mut self) {
            *ROOT.lock().unwrap_or_else(|e| e.into_inner()) = self.previous.take();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_override_redirects_the_config_dir_until_dropped() {
        let outer = tempfile::tempdir().unwrap();
        let inner = tempfile::tempdir().unwrap();
        {
            let _outer = ConfigRootOverride::new(outer.path());
            let dir = config_dir().unwrap();
            assert_eq!(dir, outer.path().join("tauri-explorer"));
            assert!(dir.is_dir(), "config_dir creates the app directory");
            {
                let _inner = ConfigRootOverride::new(inner.path());
                assert_eq!(config_root().as_deref(), Some(inner.path()));
            }
            assert_eq!(config_root().as_deref(), Some(outer.path()));
        }
        assert_eq!(config_root(), dirs::config_dir());
    }
}
