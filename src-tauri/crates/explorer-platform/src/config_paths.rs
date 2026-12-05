//! The shell's per-user configuration directory and config-file write
//! targets (#2036): shared by the app's `config` module, the AI connection
//! store and the installed-plugin profile.

use crate::error::AppError;
use std::fs;
use std::path::{Path, PathBuf};

/// Get the app config directory, creating it if needed.
pub fn config_dir() -> Result<PathBuf, AppError> {
    let base = dirs::config_dir()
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
