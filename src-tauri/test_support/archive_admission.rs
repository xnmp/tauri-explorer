//! Archive run-path contracts that need the app's file history (#686):
//! `run_admitted` settles through `file_history::run_forward`, whose clients
//! register with a Tauri channel. The admission, cancellation, renderer-detach
//! and cleanup contracts moved with the engine to
//! `crates/explorer-platform/test_support/archive_admission.rs` (#2068).
#![cfg(target_os = "linux")]
use super::*;
use crate::files::recovery::{Access, MutationAdmission, ResourceRequest, Runtime, Scope};
use std::fs;
use std::path::{Path, PathBuf};

fn claim(path: &Path, access: Access) -> Vec<ResourceRequest> {
    vec![ResourceRequest {
        path: path.to_owned(),
        access,
        scope: Scope::Subtree,
    }]
}

struct Fixture {
    _directory: tempfile::TempDir,
    _storage_root: tempfile::TempDir,
    base: PathBuf,
    runtime: Runtime,
}

fn fixture() -> Fixture {
    let directory = tempfile::tempdir().unwrap();
    // Recovery storage is application-local, never inside the user directory
    // being operated on.
    let storage_root = tempfile::tempdir().unwrap();
    let base = directory.path().canonicalize().unwrap();
    let storage = storage_root.path().canonicalize().unwrap().join("recovery");
    Fixture {
        _directory: directory,
        _storage_root: storage_root,
        base,
        runtime: Runtime::new(storage),
    }
}

impl Fixture {
    fn request(&self, requests: Vec<ResourceRequest>) -> Result<MutationAdmission, AppError> {
        tauri::async_runtime::block_on(self.runtime.admit(requests))
    }

    /// A separate managed operation holding `path`, through the exact
    /// production admission entry point.
    fn competitor(&self, path: &Path, access: Access) -> MutationAdmission {
        self.request(claim(path, access)).unwrap()
    }

    fn claims(&self, path: &Path, access: Access) -> bool {
        match self.request(claim(path, access)) {
            Ok(admission) => {
                admission.finish().unwrap();
                true
            }
            Err(_) => false,
        }
    }
}

fn registered_renderer() -> Owner {
    let owner = Owner::default();
    file_history::register(owner.clone(), tauri::ipc::Channel::new(|_| Ok(()))).unwrap();
    owner
}

fn compress_job(source: &Path) -> Job {
    Job::Compress(CompressRequest::new(vec![source.to_string_lossy().into_owned()]).unwrap())
}

fn directories(fixture: &Fixture) -> Vec<String> {
    vec![fixture.base.to_string_lossy().into_owned()]
}

#[test]
fn the_run_path_refuses_conflicting_ownership_before_any_filesystem_work() {
    let fixture = fixture();
    let source = fixture.base.join("docs");
    fs::create_dir(&source).unwrap();
    fs::write(source.join("a.txt"), b"a").unwrap();
    // Another managed operation owns the source; only `admitted_execute`
    // consults ownership, so a run path that bypasses it would archive anyway.
    let held = fixture.competitor(&source, Access::Write);

    let error = tauri::async_runtime::block_on(run_admitted(
        registered_renderer(),
        fixture.runtime.clone(),
        None,
        directories(&fixture),
        None,
        compress_job(&source),
    ))
    .err()
    .expect("a conflicting owner must refuse the archive");
    assert!(error.to_string().contains("owns these files"), "{error}");
    assert!(
        !fixture.base.join("docs.zip").exists(),
        "a refused archive must not touch the filesystem"
    );
    held.finish().unwrap();
}

#[test]
fn a_successful_run_completes_and_retires_its_journal_row() {
    let fixture = fixture();
    let source = fixture.base.join("docs");
    fs::create_dir(&source).unwrap();
    fs::write(source.join("a.txt"), b"a").unwrap();

    let reply = tauri::async_runtime::block_on(run_admitted(
        registered_renderer(),
        fixture.runtime.clone(),
        None,
        directories(&fixture),
        None,
        compress_job(&source),
    ))
    .expect("archive");
    let output = fixture.base.join("docs.zip");
    assert_eq!(reply.result, output.to_string_lossy());
    assert!(output.exists());
    assert!(reply.warning.is_none(), "{:?}", reply.warning);
    assert_eq!(fixture.runtime.unretired_reservations().unwrap(), 0);
    assert!(fixture.claims(&output, Access::Write));
}
