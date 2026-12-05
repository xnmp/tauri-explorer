//! Permanent deletion inside the app's batch worker: an uncertain item stops
//! the batch before its suffix. The deletion itself is the platform crate's
//! (`explorer_platform::files::permanent_delete`); the batch worker is the app's.
use crate::files::{
    batch,
    native_directory::Directory,
    permanent_delete::{prepare_selection, Operations},
};
use std::{ffi::OsStr, fs, io, os::unix::ffi::OsStrExt, sync::Arc};

/// Real native effects, failing the `n`th unlink of a captured payload entry.
struct FailNthPayloadUnlink {
    nth: usize,
    seen: usize,
}

impl Operations for FailNthPayloadUnlink {
    fn unlink(
        &mut self,
        directory: &Directory,
        name: &OsStr,
        is_directory: bool,
    ) -> io::Result<()> {
        if !name.as_bytes().starts_with(b".tauri-delete-") {
            self.seen += 1;
            if self.seen == self.nth {
                return Err(io::Error::other("injected failure"));
            }
        }
        directory.unlink(name, is_directory)
    }
}

#[test]
fn an_uncertain_item_stops_the_batch_before_its_suffix() {
    let root = tempfile::tempdir().unwrap();
    let first = root.path().join("first");
    let second = root.path().join("second");
    fs::create_dir(&first).unwrap();
    fs::write(first.join("a"), b"a").unwrap();
    fs::write(first.join("b"), b"b").unwrap();
    fs::write(&second, b"second").unwrap();
    let paths = vec![
        first.to_str().unwrap().to_owned(),
        second.to_str().unwrap().to_owned(),
    ];
    let mut selection = prepare_selection(Arc::new(paths.clone())).unwrap();
    let mut hook = FailNthPayloadUnlink { nth: 2, seen: 0 };
    let outcome = tauri::async_runtime::block_on(batch::run_with_receipts(
        batch::BatchPlan::new(paths).unwrap(),
        move |path, _| selection.execute_next_with(path, &mut hook),
    ));
    assert_eq!(outcome.uncertain.len(), 1, "{outcome:?}");
    assert!(outcome.succeeded.is_empty(), "{outcome:?}");
    assert_eq!(fs::read(&second).unwrap(), b"second");
}
