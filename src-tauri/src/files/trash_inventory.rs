//! The in-app Trash location (#863). Listing, the ID registry, restore
//! planning, restore and deletion are the platform crate's
//! (`explorer_platform::files::trash_inventory`, #2028); the app passes its
//! recovery runtime, which admits restore and deletion on Linux.
// The test modules below see the names this file imported before #2028.
use crate::error::AppError;
pub use explorer_platform::files::trash_inventory::*;
#[cfg(test)]
#[allow(unused_imports)]
use {
    super::batch::{FileBatchOutcome, FileFailure},
    std::{collections::HashSet, path::PathBuf, sync::Arc},
};

#[tauri::command]
pub async fn list_trash() -> Result<TrashListing, AppError> {
    list().await
}

#[cfg(all(test, target_os = "linux"))]
#[path = "../../test_support/trash_inventory.rs"]
mod tests;

#[cfg(all(test, not(target_os = "linux")))]
#[path = "../../test_support/trash_inventory_native.rs"]
mod native_tests;
