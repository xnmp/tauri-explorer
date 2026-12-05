//! The asset-protocol scope that serves Preview renditions (#1054).

use super::*;
use explorer_platform::thumbnails::preview_rendition::rendition_cache_dir;
use tempfile::tempdir;

/// The asset scope as the app configures it on Unix: `$HOME/**/*` with Tauri's
/// default leading-dot rule (`tauri.linux.conf.json`, `tauri.macos.conf.json`).
#[cfg(unix)]
fn configured_asset_scope(home: &Path) -> tauri::scope::fs::Scope {
    let app = tauri::test::mock_app();
    let config = tauri::utils::config::FsScope::AllowedPaths(vec![home.join("**").join("*")]);
    tauri::scope::fs::Scope::new(&app, &config).unwrap()
}

#[cfg(unix)]
#[test]
fn the_asset_scope_serves_renditions_under_a_dot_cache_directory() {
    let home = tempdir().unwrap();
    let dir = rendition_cache_dir(&home.path().join(".cache/tauri-explorer/thumbnails"));
    let scope = configured_asset_scope(home.path());
    let rendition = dir.join("0123abcd.preview.jpg");
    fs::create_dir_all(&dir).unwrap();
    fs::write(&rendition, b"jpeg").unwrap();
    assert!(
        !scope.is_allowed(&rendition),
        "the configured glob alone skips ~/.cache (the #1054 trap)"
    );

    allow_rendition_directory(&scope, &dir).unwrap();
    assert!(scope.is_allowed(&rendition));

    // Only that directory: other hidden paths stay out of scope.
    let secret = home.path().join(".ssh/id_ed25519");
    fs::create_dir_all(secret.parent().unwrap()).unwrap();
    fs::write(&secret, b"key").unwrap();
    assert!(!scope.is_allowed(&secret));
    let nested = dir.join("nested/x.jpg");
    fs::create_dir_all(nested.parent().unwrap()).unwrap();
    fs::write(&nested, b"x").unwrap();
    assert!(!scope.is_allowed(&nested), "not recursive");
}

#[test]
fn allowing_the_rendition_directory_creates_it() {
    let root = tempdir().unwrap();
    let dir = rendition_cache_dir(root.path());
    let scope = {
        let app = tauri::test::mock_app();
        tauri::scope::fs::Scope::new(&app, &tauri::utils::config::FsScope::default()).unwrap()
    };
    allow_rendition_directory(&scope, &dir).unwrap();
    assert!(dir.is_dir());
}
