//! Per-OS installation of a verified payload, following
//! `tauri-plugin-updater`'s install steps. Nothing here runs before
//! `verify` has accepted the bytes. Paths and the process spawn are
//! injected, so every OS's steps run (against temp dirs) on any host.

use super::{InstallOutcome, UpdateError, MAX_EXTRACTED_BYTES};
use std::fs;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

/// Starts the Windows installer. Injected so tests never run one.
pub trait Spawner: Send + Sync {
    fn spawn(&self, program: &Path, args: &[&str]) -> std::io::Result<()>;
}

pub struct ProcessSpawner;

impl Spawner for ProcessSpawner {
    /// Windows: `ShellExecuteW` "open", as `tauri-plugin-updater` does, so
    /// the installer can raise a UAC prompt; arguments are space-joined.
    #[cfg(windows)]
    fn spawn(&self, program: &Path, args: &[&str]) -> std::io::Result<()> {
        use windows::core::{w, HSTRING};
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOW;
        let file = HSTRING::from(program.as_os_str());
        let parameters = HSTRING::from(args.join(" "));
        // SAFETY: the HSTRINGs outlive the call; null window and directory.
        let result = unsafe { ShellExecuteW(None, w!("open"), &file, &parameters, None, SW_SHOW) };
        // Values up to 32 are error codes.
        if result.0 as isize <= 32 {
            return Err(std::io::Error::other(format!(
                "ShellExecuteW failed with code {}",
                result.0 as isize
            )));
        }
        Ok(())
    }

    #[cfg(not(windows))]
    fn spawn(&self, program: &Path, args: &[&str]) -> std::io::Result<()> {
        // The installer outlives this process; the child is not waited on.
        std::process::Command::new(program)
            .args(args)
            .spawn()
            .map(drop)
    }
}

/// Linux AppImage: stage the new image beside `target`, fsync, copy the old
/// image's mode, and rename it over `target`. A rename is atomic, so `target`
/// is always the whole old image or the whole new one.
pub fn install_appimage(target: &Path, bytes: &[u8]) -> Result<InstallOutcome, UpdateError> {
    if !bytes.starts_with(b"\x7fELF") {
        return Err(UpdateError::InvalidPayload(
            "not an AppImage (no ELF header)",
        ));
    }
    let dir = target.parent().ok_or(UpdateError::InvalidPayload(
        "AppImage path has no directory",
    ))?;
    let mode = fs::metadata(target)?.permissions();
    let mut staged = tempfile::Builder::new()
        .prefix(".tauri-explorer-update-")
        .tempfile_in(dir)?;
    staged.write_all(bytes)?;
    staged.as_file().set_permissions(mode)?;
    staged.as_file().sync_all()?;
    staged.persist(target).map_err(|e| e.error)?;
    // Make the rename itself durable; not every OS lets a directory be opened.
    if let Ok(dir) = fs::File::open(dir) {
        let _ = dir.sync_all();
    }
    Ok(InstallOutcome::Replaced(target.to_path_buf()))
}

/// macOS `.app.tar.gz`: extract beside the bundle (same volume), then swap
/// the bundle in, keeping the old one until the new one is in place.
pub fn install_app_bundle(bundle: &Path, bytes: &[u8]) -> Result<InstallOutcome, UpdateError> {
    let parent = bundle
        .parent()
        .ok_or(UpdateError::InvalidPayload("bundle path has no directory"))?;
    fs::symlink_metadata(bundle)?;
    let staged = tempfile::Builder::new()
        .prefix(".tauri_updated_app")
        .tempdir_in(parent)?;
    let backup = tempfile::Builder::new()
        .prefix(".tauri_current_app")
        .tempdir_in(parent)?;
    extract_bundle(bytes, staged.path(), MAX_EXTRACTED_BYTES)?;
    // tempfile makes the root 0700, which would stop other users launching it.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(staged.path(), fs::Permissions::from_mode(0o755))?;
    }
    let old = backup.path().join("current_app");
    match swap(bundle, staged.path()) {
        // Exchanged: the old bundle now sits in `staged`, removed on drop.
        Ok(()) => {}
        Err(_) => replace(bundle, staged.path(), &old)?,
    }
    Ok(InstallOutcome::Replaced(bundle.to_path_buf()))
}

/// Unpack a gzip tar whose single top-level directory is the bundle, dropping
/// that directory's name (as the plugin does). Only regular files and
/// directories are extracted: a link entry could redirect later entries (or
/// resolve a hardlink target) outside `dest`, and the app's bundle holds none
/// (`tauri.conf.json` bundles no frameworks). Entry paths may not leave
/// `dest`, and the decompressed stream is capped at `max_bytes`.
pub(super) fn extract_bundle(bytes: &[u8], dest: &Path, max_bytes: u64) -> Result<(), UpdateError> {
    if !bytes.starts_with(&[0x1f, 0x8b]) {
        return Err(UpdateError::InvalidPayload("not a gzip archive"));
    }
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(bytes).take(max_bytes));
    let mut any = false;
    for entry in archive.entries().map_err(archive_err)? {
        let mut entry = entry.map_err(archive_err)?;
        let kind = entry.header().entry_type();
        if !kind.is_file() && !kind.is_dir() {
            return Err(UpdateError::InvalidPayload(
                "archive holds an entry that is neither a file nor a directory",
            ));
        }
        let path = entry.path().map_err(archive_err)?.into_owned();
        let mut inner = PathBuf::new();
        for part in path.components().skip(1) {
            match part {
                Component::Normal(p) => inner.push(p),
                _ => {
                    return Err(UpdateError::InvalidPayload(
                        "archive entry escapes the bundle",
                    ))
                }
            }
        }
        if inner.as_os_str().is_empty() {
            continue;
        }
        let out = dest.join(&inner);
        if let Some(dir) = out.parent() {
            fs::create_dir_all(dir)?;
        }
        entry.unpack(&out).map_err(archive_err)?;
        any = true;
    }
    if any {
        Ok(())
    } else {
        Err(UpdateError::InvalidPayload("the archive holds no bundle"))
    }
}

fn archive_err(e: std::io::Error) -> UpdateError {
    UpdateError::Archive(e.to_string())
}

/// Atomically exchange two paths (APFS); other file systems and other OSes
/// report an error and the caller falls back to `replace`.
#[cfg(target_os = "macos")]
fn swap(target: &Path, staged: &Path) -> std::io::Result<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let to = CString::new(target.as_os_str().as_bytes())?;
    let from = CString::new(staged.as_os_str().as_bytes())?;
    // SAFETY: both are valid NUL-terminated strings for the call's duration.
    let rc = unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_SWAP) };
    if rc == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(not(target_os = "macos"))]
fn swap(_target: &Path, _staged: &Path) -> std::io::Result<()> {
    Err(std::io::Error::from(std::io::ErrorKind::Unsupported))
}

/// Two renames with a restore: `target` moves to `backup`, `staged` moves to
/// `target`; if the second fails the first is undone.
fn replace(target: &Path, staged: &Path, backup: &Path) -> Result<(), UpdateError> {
    fs::rename(target, backup)?;
    if let Err(err) = fs::rename(staged, target) {
        fs::rename(backup, target).map_err(|restore| {
            UpdateError::Archive(format!(
                "could not install ({err}) nor restore the previous app ({restore}); it is at {}",
                backup.display()
            ))
        })?;
        return Err(err.into());
    }
    Ok(())
}

/// Windows NSIS: start the installer in passive mode (`/P`, `tauri.conf.json`
/// `windows.installMode`) as an update (`/UPDATE`) that restarts the app
/// (`/R`).
pub fn install_nsis(
    bytes: &[u8],
    version: &str,
    spawner: &dyn Spawner,
) -> Result<InstallOutcome, UpdateError> {
    if !bytes.starts_with(b"MZ") {
        return Err(UpdateError::InvalidPayload("not a Windows executable"));
    }
    launch_installer(bytes, version, "tauri-explorer-setup.exe", |installer| {
        spawner.spawn(installer, &["/P", "/UPDATE", "/R"])
    })
}

/// Windows MSI: the same through `msiexec`, whose package launches the app
/// again when `AUTOLAUNCHAPP` is set.
pub fn install_msi(
    bytes: &[u8],
    version: &str,
    spawner: &dyn Spawner,
) -> Result<InstallOutcome, UpdateError> {
    if !bytes.starts_with(&[0xd0, 0xcf, 0x11, 0xe0]) {
        return Err(UpdateError::InvalidPayload(
            "not a Windows installer package",
        ));
    }
    let msiexec = std::env::var_os("SYSTEMROOT")
        .map_or_else(PathBuf::new, |root| Path::new(&root).join("System32"))
        .join("msiexec.exe");
    launch_installer(bytes, version, "tauri-explorer.msi", |installer| {
        let package = format!("\"{}\"", installer.display());
        spawner.spawn(
            &msiexec,
            &[
                "/i",
                &package,
                "/passive",
                "/promptrestart",
                "AUTOLAUNCHAPP=True",
            ],
        )
    })
}

/// Write the installer to a temp dir and `launch` it. On success the caller
/// MUST quit at once so the installer can replace the running files
/// (`InstallerLaunched`); the temp dir is then left for the installer. A
/// failed launch removes it.
fn launch_installer(
    bytes: &[u8],
    version: &str,
    name: &str,
    launch: impl FnOnce(&Path) -> std::io::Result<()>,
) -> Result<InstallOutcome, UpdateError> {
    let dir = tempfile::Builder::new()
        .prefix(&format!("tauri-explorer-{version}-updater-"))
        .tempdir()?;
    let installer = dir.path().join(name);
    let mut file = fs::File::create(&installer)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    launch(&installer)?;
    let _installer_dir = dir.keep();
    Ok(InstallOutcome::InstallerLaunched)
}
