//! Opt-in native acceptance fixture, absent from ordinary builds (#2043: the
//! seed moved here from the app's `file_recovery_native.rs`, which keeps the
//! renderer channel receipts). Seed via the production executor before
//! creating any window; no renderer can choose seed paths or inject recovery
//! authority. Never overwrite fixture files.
use super::{
    coordinator::Coordinator,
    model::{NativePath, OperationSpec, ReplacementSpec},
    replacement_execution::ReplacementExecution,
    resources::{Access, Request, Scope},
};
use crate::files::{
    file_identity::{of_file, version_from_metadata},
    native_directory::Directory,
};
use std::{fs, path::PathBuf};

fn directory() -> Option<PathBuf> {
    std::env::var_os("TAURI_E2E_FILE_RECOVERY_DIR").map(PathBuf::from)
}

/// `storage` names the shell's recovery storage; it is resolved only once the
/// fixture exists, as the app's seed always did.
pub fn seed(
    storage: impl FnOnce() -> Result<PathBuf, Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let Some(directory) = directory() else {
        return Ok(());
    };
    let directory = fs::canonicalize(directory)?;
    let fixture = directory.join("replacement");
    fs::create_dir(&fixture)?; // A reused harness profile fails instead of replacing evidence.
    let source = fixture.join("source.txt");
    let target = fixture.join("target.txt");
    fs::write(&source, b"native copied payload\n")?;
    fs::write(&target, b"native original payload\n")?;
    let mut random = [0; 32];
    getrandom::fill(&mut random)?;
    let token = hex::encode(random);
    let root = fixture.join(format!(".tauri-explorer-recovery-{token}"));
    let storage = storage()?;
    fs::create_dir_all(storage.parent().unwrap())?;
    let coordinator = Coordinator::open(&storage)?;
    let reservation = coordinator.reserve(vec![
        Request {
            path: source.clone(),
            access: Access::Read,
            scope: Scope::Subtree,
        },
        Request {
            path: target.clone(),
            access: Access::Write,
            scope: Scope::Subtree,
        },
        Request {
            path: root.clone(),
            access: Access::Write,
            scope: Scope::Subtree,
        },
    ])?;
    let spec = ReplacementSpec {
        artifact_token: token,
        source: NativePath(source.clone()),
        source_version: version_from_metadata(&fs::symlink_metadata(&source)?)?,
        target: NativePath(target.clone()),
        root: NativePath(root.clone()),
        parent: of_file(&Directory::open(&fixture)?.file)?,
        original: version_from_metadata(&fs::symlink_metadata(&target)?)?,
    };
    let operation = reservation
        .promote(OperationSpec::CopyReplacement(spec))
        .map_err(|failure| failure.error)?;
    let mut execution = ReplacementExecution::prepare(operation)?;
    let mut progress = crate::progress::ProgressTracker::new(None, "copy", "cancelled", 0, 0, None);
    execution.stage_copy(&mut progress)?;
    execution.displace_copy()?;
    execution.publish_copy()?;
    let id = execution.operation.intent().id.clone();
    drop(execution); // Abandoned native owner; durable records and both payloads remain.
    fs::write(
        directory.join("fixture.json"),
        serde_json::to_vec(&serde_json::json!({
            "pid":std::process::id(), "id":id, "source":source, "target":target, "root":root,
        }))?,
    )?;
    Ok(())
}
