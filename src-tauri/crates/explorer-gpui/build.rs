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
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_windows_resources(version);
        build_file_dialog();
    }
}

/// The executable's icon (id 1, which gpui-pre-windows loads for its windows),
/// the icons its shortcuts choose from (`ui::app_icon`) and version details.
/// Explorer keeps a picture it has read from an executable by path and id, even
/// after an update: changed artwork needs new ids for the shortcuts to show it.
/// GPUI embeds the application manifest itself.
fn embed_windows_resources(version: &str) {
    let icon = concat!(env!("CARGO_MANIFEST_DIR"), "/../../icons/icon.ico");
    let classic = concat!(env!("CARGO_MANIFEST_DIR"), "/../../icons/classic/icon.ico");
    println!("cargo:rerun-if-changed={icon}");
    println!("cargo:rerun-if-changed={classic}");
    let numeric = version.split(['-', '+']).next().unwrap_or(version);
    let commas = numeric.replace('.', ",");
    let rc = format!(
        r#"1 ICON "{icon}"
2 ICON "{icon}"
3 ICON "{classic}"
1 VERSIONINFO
FILEVERSION {commas},0
PRODUCTVERSION {commas},0
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904b0"
    BEGIN
      VALUE "FileDescription", "Tauri Explorer"
      VALUE "ProductName", "Tauri Explorer"
      VALUE "FileVersion", "{version}"
      VALUE "ProductVersion", "{version}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#,
        icon = icon.replace('\\', "/"),
        classic = classic.replace('\\', "/"),
    );
    let out = std::path::Path::new(&std::env::var_os("OUT_DIR").expect("OUT_DIR")).join("app.rc");
    std::fs::write(&out, rc).expect("write app.rc");
    embed_resource::compile(&out, embed_resource::NONE)
        .manifest_optional()
        .expect("embed the icon and version");
}

/// Builds the Open dialog component (`crates/explorer-file-dialog`), which the
/// app embeds: one executable is all that installers and updates carry. A
/// check from another system has no linker for it and embeds nothing.
fn build_file_dialog() {
    let source = concat!(env!("CARGO_MANIFEST_DIR"), "/../explorer-file-dialog");
    for input in ["src", "Cargo.toml", "Cargo.lock"] {
        println!("cargo:rerun-if-changed={source}/{input}");
    }
    println!("cargo:rerun-if-changed=src/domain/file_dialog.rs");
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
    let embedded = out.join("explorer_file_dialog.dll");
    if !cfg!(windows) {
        std::fs::write(embedded, []).expect("write the empty component");
        return;
    }
    let target = out.join("file-dialog");
    let built = std::process::Command::new(std::env::var_os("CARGO").expect("CARGO"))
        .current_dir(source)
        .args(["build", "--release", "--locked", "--target-dir"])
        .arg(&target)
        // Clippy's, when it runs this script.
        .env_remove("RUSTC_WORKSPACE_WRAPPER")
        .status()
        .expect("run cargo");
    assert!(built.success(), "building explorer-file-dialog failed");
    std::fs::copy(target.join("release/explorer_file_dialog.dll"), embedded)
        .expect("copy the component");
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
