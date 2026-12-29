//! Owned directory handles; platform implementations retain relative namespace access.
use std::fs::File;

pub struct Directory {
    pub file: File,
}

#[cfg(unix)]
#[path = "native_directory/permissions.rs"]
mod permissions;
#[cfg(unix)]
#[path = "native_directory/unix.rs"]
mod unix;
#[cfg(unix)]
pub use unix::is_name;
#[cfg(any(target_os = "linux", all(unix, test)))]
pub use unix::native_name;

#[cfg(windows)]
#[path = "native_directory/windows.rs"]
mod windows;
#[cfg(windows)]
#[path = "native_directory/windows_security.rs"]
mod windows_security;
#[cfg(windows)]
pub use windows_security::{user_sid, validate_private as validate_private_security};

#[cfg(test)]
#[path = "../../test_support/native_directory_contract.rs"]
mod tests;
