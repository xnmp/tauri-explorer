//! The app's directory-change port (#2043): the runtime `files::recovery::runtime`
//! builds publishes a completed copy's physical directory to the watcher queue
//! and listing caches. Moved from the platform's forward-copy tests, whose
//! runtime refreshes no listings.
use crate::{error::AppError, files::mutation::FileMutationReceipt};
use explorer_platform::files::file_ops;
use std::fs;

struct Fixture {
    _directory: tempfile::TempDir,
    source: std::path::PathBuf,
    target: std::path::PathBuf,
    runtime: super::Runtime,
}

impl Fixture {
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let base = fs::canonicalize(directory.path()).unwrap();
        fs::create_dir(base.join("from")).unwrap();
        fs::create_dir(base.join("to")).unwrap();
        let source = base.join("from/item.txt");
        let target = base.join("to/item.txt");
        fs::write(&source, "copied bytes").unwrap();
        fs::write(&target, "original bytes").unwrap();
        Self {
            _directory: directory,
            source,
            target,
            runtime: super::runtime(base.join("app/recovery")),
        }
    }

    fn copy(&self, overwrite: bool) -> Result<FileMutationReceipt, AppError> {
        file_ops::copy_entry_for_test(
            self.source.to_string_lossy().into_owned(),
            self.target.parent().unwrap().to_string_lossy().into_owned(),
            Some(overwrite),
            |source, _, target, progress| self.runtime.replace_copy(source, target, progress),
        )
    }
}

#[test]
fn copy_through_an_alias_invalidates_the_physical_directory_listing() {
    let mut f = Fixture::new();
    let physical = f.target.parent().unwrap().to_owned();
    let physical_string = physical.to_string_lossy().into_owned();
    let before = tauri::async_runtime::block_on(crate::files::dir_listing::read_directory(
        physical_string.clone(),
    ))
    .unwrap();
    assert_eq!(
        before
            .entries
            .iter()
            .find(|entry| entry.name == "item.txt")
            .unwrap()
            .size,
        14
    );
    let alias = physical.with_file_name("alias-cache");
    std::os::unix::fs::symlink(&physical, &alias).unwrap();
    f.target = alias.join("item.txt");
    f.copy(true).unwrap();
    let after =
        tauri::async_runtime::block_on(crate::files::dir_listing::read_directory(physical_string))
            .unwrap();
    assert_eq!(
        after
            .entries
            .iter()
            .find(|entry| entry.name == "item.txt")
            .unwrap()
            .size,
        12,
        "copy must invalidate the physical listing even when its receipt uses the alias"
    );
}
