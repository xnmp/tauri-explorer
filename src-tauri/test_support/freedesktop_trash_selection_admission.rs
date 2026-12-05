//! Freedesktop trash selections admitted through the app's recovery runtime:
//! claims that conflicting work must respect, and receipt keys that survive
//! admission. The selection engine is the platform crate's
//! (`explorer_platform::files::freedesktop_trash`).
use crate::error::AppError;
use crate::files::{
    freedesktop_trash::{Context, PreparedSelection},
    recovery::resources::{self, Access, Scope},
};
use std::{fs, path::Path, sync::Arc};

fn fixture() -> (tempfile::TempDir, Context, std::path::PathBuf) {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source");
    fs::create_dir(&source).unwrap();
    let context = Context::for_data_home(root.path().join("data")).unwrap();
    (root, context, source)
}

fn admit(
    runtime: &crate::files::recovery::Runtime,
    context: Context,
    paths: Vec<String>,
) -> Result<(PreparedSelection, crate::files::recovery::MutationAdmission), AppError> {
    let paths = Arc::new(paths);
    tauri::async_runtime::block_on(runtime.admit_prepared(move || {
        context
            .prepare_selection(Arc::clone(&paths))
            .map(PreparedSelection::into_admission)
    }))
}

fn claim(
    runtime: &crate::files::recovery::Runtime,
    path: &Path,
    access: Access,
) -> Result<crate::files::recovery::MutationAdmission, AppError> {
    tauri::async_runtime::block_on(runtime.admit(vec![resources::Request {
        path: path.to_owned(),
        access,
        scope: Scope::Subtree,
    }]))
}

#[test]
fn disjoint_deletions_share_first_use_layouts_and_retain_exact_artifact_claims() {
    let (root, context, source) = fixture();
    let runtime = crate::files::recovery::Runtime::new(root.path().join("recovery"));
    let data = root.path().join("data");
    let other_context = Context::for_data_home(data.clone()).unwrap();
    let first = source.join("first");
    let second = source.join("second");
    fs::write(&first, b"one").unwrap();
    fs::write(&second, b"two").unwrap();
    let first_key = first.to_string_lossy().into_owned();
    let second_key = second.to_string_lossy().into_owned();
    let (mut a, a_owner) = admit(&runtime, context, vec![first_key.clone()]).unwrap();
    let (mut b, b_owner) = admit(&runtime, other_context, vec![second_key.clone()]).unwrap();
    assert!(!data.exists(), "both preparations must be read-only");
    assert!(claim(&runtime, &first, Access::Read).is_err());
    assert!(claim(&runtime, &data.join("Trash"), Access::Write).is_err());
    let a_receipt = a.execute_next(&first_key).unwrap();
    let b_receipt = b.execute_next(&second_key).unwrap();
    assert!(a_receipt.artifact.is_some() && b_receipt.artifact.is_some());
    assert!(!first.exists() && !second.exists());
    assert_eq!(fs::read_dir(data.join("Trash/files")).unwrap().count(), 2);
    a_owner.finish().unwrap();
    b_owner.finish().unwrap();
    claim(&runtime, &data.join("Trash"), Access::Write)
        .unwrap()
        .finish()
        .unwrap();
}

#[test]
fn admitted_selection_keeps_alias_dependencies_and_requested_receipt_keys() {
    let (root, context, source) = fixture();
    let runtime = crate::files::recovery::Runtime::new(root.path().join("recovery"));
    let alias = root.path().join("alias");
    std::os::unix::fs::symlink(&source, &alias).unwrap();
    let file = source.join("entry");
    fs::write(&file, b"owned").unwrap();
    let key = alias.join("entry").to_string_lossy().into_owned();
    let (mut selection, owner) = admit(&runtime, context, vec![key.clone()]).unwrap();
    assert!(claim(&runtime, &alias, Access::Write).is_err());
    assert!(claim(&runtime, &file, Access::Read).is_err());
    assert!(selection.execute_next(&key).unwrap().artifact.is_some());
    assert!(!file.exists());
    owner.finish().unwrap();
}

#[test]
fn an_unmanaged_candidate_collision_never_reallocates_unclaimed_trash_names() {
    let (root, context, source) = fixture();
    let runtime = crate::files::recovery::Runtime::new(root.path().join("recovery"));
    // Establish the layout without moving any selected object.
    let trash_root = context.open_home_trash().unwrap();
    let file = source.join("entry");
    fs::write(&file, b"source").unwrap();
    let key = file.to_string_lossy().into_owned();
    let (mut selection, owner) = admit(&runtime, context, vec![key.clone()]).unwrap();
    let prepared = selection.pending().next().unwrap().as_ref().unwrap();
    let candidate = trash_root.join("files").join(&prepared.name);
    fs::write(&candidate, b"external occupant").unwrap();
    assert!(selection.execute_next(&key).is_err());
    assert_eq!(fs::read(&file).unwrap(), b"source");
    assert_eq!(fs::read(&candidate).unwrap(), b"external occupant");
    assert_eq!(fs::read_dir(trash_root.join("files")).unwrap().count(), 1);
    owner.finish().unwrap();
}
