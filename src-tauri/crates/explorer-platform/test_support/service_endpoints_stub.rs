//! The GitHub and avatar services against a loopback stub and a fake `gh`,
//! with no network access (#2097).
use super::stub_server::{serve, Response};
use super::*;
use std::collections::HashMap;

fn github_repo(slug: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let repo = git2::Repository::init(dir.path()).unwrap();
    repo.remote("origin", &format!("https://github.com/{slug}.git"))
        .unwrap();
    dir
}

fn json(body: &str) -> Response {
    Response {
        content_type: "application/json",
        body: body.as_bytes().to_vec(),
    }
}

fn png() -> Vec<u8> {
    let image = image::RgbaImage::from_pixel(4, 4, image::Rgba([200, 30, 30, 255]));
    let mut bytes = std::io::Cursor::new(Vec::new());
    image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    bytes.into_inner()
}

#[tokio::test]
async fn open_prs_come_from_the_overridden_api() {
    let slug = "seam-tests/open-prs";
    let repo = github_repo(slug);
    let server = serve(HashMap::from([(
        format!("/repos/{slug}/pulls"),
        json(
            r#"[{"number":7,"title":"Stubbed","html_url":"https://github.com/seam-tests/open-prs/pull/7",
                "draft":false,"body":"Body","head":{"ref":"feature"},"base":{"ref":"dev"}}]"#,
        ),
    )]));
    // GraphQL (taken when CI sets a token) answers 404, so the REST fallback runs.
    let _override = EndpointOverride::new(Endpoints {
        github_api: Some(server.base_url()),
        ..Endpoints::default()
    });
    let prs = crate::github::git_open_prs(repo.path().to_str().unwrap().into())
        .await
        .unwrap();
    assert_eq!(prs.len(), 1);
    assert_eq!(prs[0].number, 7);
    assert_eq!(prs[0].title, "Stubbed");
    assert_eq!(prs[0].head_ref, "feature");
    assert_eq!(prs[0].base_remote.as_deref(), Some("origin"));
}

#[cfg(unix)]
#[tokio::test]
async fn failed_checks_run_the_overridden_gh() {
    let repo = github_repo("seam-tests/checks");
    std::fs::write(
        repo.path().join("fake-gh"),
        r#"printf '%s\n' '[{"name":"build","state":"FAILURE","link":"https://github.com/seam-tests/checks/actions/runs/11/job/22"},{"name":"lint","state":"SUCCESS","link":"https://github.com/seam-tests/checks/actions/runs/11/job/23"}]'
"#,
    )
    .unwrap();
    let launcher =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("test_support/fixtures/github-gh.sh");
    let _override = EndpointOverride::new(Endpoints {
        gh: Some(launcher),
        ..Endpoints::default()
    });
    let checks = crate::github::git_failed_ci_checks(repo.path().to_str().unwrap().into(), 5)
        .await
        .unwrap();
    assert_eq!(checks.len(), 1);
    assert_eq!(checks[0].name, "build");
    assert_eq!((checks[0].run_id, checks[0].job_id), (11, 22));
}

#[tokio::test]
async fn avatars_download_from_the_overridden_host_into_the_overridden_cache() {
    let cache = tempfile::tempdir().unwrap();
    let image = png();
    let server = serve(HashMap::from([(
        "/u/4242".to_string(),
        Response {
            content_type: "image/png",
            body: image.clone(),
        },
    )]));
    let _override = EndpointOverride::new(Endpoints {
        avatar_base: Some(server.base_url()),
        cache_root: Some(cache.path().to_path_buf()),
        ..Endpoints::default()
    });
    let email = "4242+octo@users.noreply.github.com".to_string();
    let expected = format!(
        "data:image/png;base64,{}",
        base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &image)
    );
    let avatar = crate::git_avatar::git_author_avatar(email.clone(), false).await;
    assert_eq!(avatar.as_deref(), Some(expected.as_str()));
    let avatars = cache.path().join("tauri-explorer").join("avatars");
    assert!(std::fs::read_dir(&avatars).unwrap().any(|entry| entry
        .unwrap()
        .path()
        .extension()
        .is_some_and(|ext| ext == "image")));
    // Served from the overridden cache once the stub is gone.
    drop(server);
    let again = crate::git_avatar::git_author_avatar(email, false).await;
    assert_eq!(again.as_deref(), Some(expected.as_str()));
}
