//! The shell is the same product as the WebView app, so it carries the app's
//! version (`src-tauri/Cargo.toml`, set by `bun run bump-version`) rather than
//! this crate's own: the updater, About, crash reports and session markers
//! compare it with published releases.

fn main() {
    let manifest = concat!(env!("CARGO_MANIFEST_DIR"), "/../../Cargo.toml");
    println!("cargo:rerun-if-changed={manifest}");
    let text = std::fs::read_to_string(manifest).expect("src-tauri/Cargo.toml");
    let version = app_version(&text).expect("a [package] version in src-tauri/Cargo.toml");
    println!("cargo:rustc-env=EXPLORER_APP_VERSION={version}");
}

/// The `[package]` section's `version = "…"`.
fn app_version(manifest: &str) -> Option<&str> {
    let package = manifest.split("\n[").find(|s| s.starts_with("package]"))?;
    package
        .lines()
        .find_map(|l| l.trim().strip_prefix("version"))
        .and_then(|v| v.trim().strip_prefix('='))
        .map(|v| v.trim().trim_matches('"'))
}
