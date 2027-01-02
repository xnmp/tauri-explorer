//! Exclusive-rename errno classification shared by Unix publication and
//! native directory helpers.

/// Errnos that, from an exactly unchanged probe namespace, mean the volume lacks
/// exclusive rename. macOS `renameatx_np(RENAME_EXCL)` reports `ENOTSUP` (45);
/// its distinct `EOPNOTSUPP` (102) is the socket error. Linux defines both as 95.
pub fn unsupported_exclusive_rename(errno: i32) -> bool {
    [libc::ENOSYS, libc::ENOTSUP, libc::EOPNOTSUPP, libc::EINVAL].contains(&errno)
}

#[cfg(all(test, unix))]
#[path = "../../../test_support/recovery_move_capability_model.rs"]
mod tests;
