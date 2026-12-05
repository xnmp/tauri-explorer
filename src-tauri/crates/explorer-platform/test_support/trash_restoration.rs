use super::*;
use crate::files::freedesktop_trash::Context;
use std::os::unix::fs::symlink;

struct Fixture {
    root: tempfile::TempDir,
    context: Context,
}
impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let context = Context::for_data_home(root.path().join("data")).unwrap();
        Self { root, context }
    }
    fn trash(&mut self, relative: &str) -> RestoreRequest {
        let path = self.root.path().join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, relative.as_bytes()).unwrap();
        let artifact = self.context.trash(&path).unwrap().artifact.unwrap();
        RestoreRequest {
            path: path.to_str().unwrap().into(),
            artifact,
        }
    }
}

fn artifact_paths(request: &RestoreRequest) -> (PathBuf, PathBuf) {
    let TrashArtifact::Freedesktop { root, name, .. } = request.artifact.as_ref() else {
        unreachable!()
    };
    (
        root.join("files").join(name),
        root.join("info").join(info_name(name)),
    )
}

#[test]
fn partial_parent_creation_failure_preserves_refresh_effects_and_original_payload() {
    use crate::files::batch::{self, BatchPlan};
    let mut f = Fixture::new();
    let request = f.trash("parent/blocked/deep/item");
    std::fs::remove_dir_all(f.root.path().join("parent")).unwrap();
    let prepared = Prepared::new(request.clone(), true).unwrap();
    let mut parents = Some(prepared.parents);
    let outcome = crate::executor::block_on(batch::run_with_effects(
        BatchPlan::new(vec![request.path.clone()]).unwrap(),
        move |_, effects| {
            parents
                .take()
                .unwrap()
                .open_with(&mut HashMap::new(), effects, |directory, name| {
                    if name == OsStr::new("blocked") {
                        return Err(io::Error::new(
                            io::ErrorKind::PermissionDenied,
                            "injected mkdir failure",
                        ));
                    }
                    directory.create_directory_with_mode(name, 0o777)
                })
                .map(|_| ())
        },
    ));
    assert!(f.root.path().join("parent").is_dir());
    assert!(!f.root.path().join("parent/blocked").exists());
    assert_eq!(outcome.failed.len(), 1);
    assert!(outcome.failed[0].error.contains("injected mkdir failure"));
    assert!(outcome.succeeded.is_empty());
    for relative in ["", "parent", "parent/blocked"] {
        let expected = f.root.path().join(relative);
        assert!(
            outcome
                .refresh_dirs
                .iter()
                .any(|path| Path::new(path) == expected),
            "missing refresh for {expected:?}: {:?}",
            outcome.refresh_dirs
        );
    }
    assert!(artifact_paths(&request).0.exists());
}

#[test]
fn an_alias_retargeted_between_resolution_and_claim_capture_cannot_restore() {
    let mut f = Fixture::new();
    let mut request = f.trash("physical/item");
    let alias = f.root.path().join("alias");
    symlink(f.root.path().join("physical"), &alias).unwrap();
    request.path = alias.join("item").to_str().unwrap().into();
    let foreign = f.root.path().join("foreign");
    std::fs::create_dir(&foreign).unwrap();
    let (mut plan, claims) = prepare_with(std::slice::from_ref(&request), || {
        std::fs::remove_file(&alias).unwrap();
        symlink(&foreign, &alias).unwrap();
    })
    .unwrap();
    assert!(claims
        .iter()
        .any(|claim| claim.path.0 == std::fs::canonicalize(&foreign).unwrap().join("item")));
    let result = plan.execute_next(&request.path, &DirectoryEffects::default());
    assert!(result.is_err(), "{result:?}");
    assert!(!f.root.path().join("physical/item").exists());
    assert!(!foreign.join("item").exists());
    assert!(artifact_paths(&request).0.exists());
}

#[test]
fn trash_view_preparation_refuses_a_missing_parent_instead_of_creating_it() {
    let mut f = Fixture::new();
    let request = f.trash("gone/item");
    let target = PathBuf::from(&request.path);
    let parent = target.parent().unwrap().to_owned();
    std::fs::remove_dir(&parent).unwrap();
    let (payload, _) = artifact_paths(&request);
    let (mut plan, _claims) = prepare_existing_parents(std::slice::from_ref(&request)).unwrap();
    let error = plan
        .execute_next(&request.path, &DirectoryEffects::default())
        .unwrap_err();
    assert!(error.to_string().contains("no longer exists"), "{error}");
    assert!(!parent.exists(), "the missing folder is not recreated");
    assert!(payload.exists());
}
