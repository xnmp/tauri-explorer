use super::*;
use crate::update_check::PlatformEntry;
use base64::Engine;
use std::collections::HashMap;
use std::io::Cursor;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

const URL: &str = "https://example.test/app";

struct Keys {
    pk: minisign::PublicKey,
    sk: minisign::SecretKey,
}

impl Keys {
    fn new() -> Self {
        let kp = minisign::KeyPair::generate_unencrypted_keypair().unwrap();
        Self {
            pk: kp.pk,
            sk: kp.sk,
        }
    }
    fn pubkey_b64(&self) -> String {
        b64(&self.pk.to_box().unwrap().to_string())
    }
    fn sign(&self, data: &[u8], version: &str) -> String {
        let comment = format!("timestamp:1\tfile:app\tversion:{version}");
        let sig = minisign::sign(
            Some(&self.pk),
            &self.sk,
            Cursor::new(data),
            Some(&comment),
            None,
        )
        .unwrap();
        b64(&sig.to_string())
    }
}

fn b64(s: &str) -> String {
    base64::engine::general_purpose::STANDARD.encode(s)
}

#[derive(Default)]
struct FakeTransport {
    manifest: Option<ChannelManifest>,
    payload: Vec<u8>,
    downloads: Arc<AtomicUsize>,
}

impl Transport for FakeTransport {
    fn manifest(&self, _: &str) -> Result<ChannelManifest, UpdateError> {
        self.manifest
            .clone()
            .ok_or(UpdateError::Network("down".into()))
    }
    fn download(
        &self,
        _: &str,
        progress: &mut dyn FnMut(u64, Option<u64>),
    ) -> Result<Vec<u8>, UpdateError> {
        self.downloads.fetch_add(1, Ordering::SeqCst);
        progress(self.payload.len() as u64, Some(self.payload.len() as u64));
        Ok(self.payload.clone())
    }
}

#[derive(Default, Clone)]
struct RecSpawner(Arc<Mutex<Vec<Spawn>>>);

type Spawn = (PathBuf, Vec<String>);

impl Spawner for RecSpawner {
    fn spawn(&self, program: &Path, args: &[&str]) -> std::io::Result<()> {
        self.0.lock().unwrap().push((
            program.to_path_buf(),
            args.iter().map(|a| a.to_string()).collect(),
        ));
        Ok(())
    }
}

fn manifest(version: &str, key: &str, signature: String) -> ChannelManifest {
    ChannelManifest {
        version: version.into(),
        notes: None,
        platforms: HashMap::from([(
            key.to_string(),
            PlatformEntry {
                url: URL.into(),
                signature,
            },
        )]),
    }
}

fn updater(
    keys: &Keys,
    env: Env,
    manifest: ChannelManifest,
    payload: Vec<u8>,
    spawner: RecSpawner,
) -> (Updater, Arc<AtomicUsize>) {
    let downloads = Arc::new(AtomicUsize::new(0));
    let transport = FakeTransport {
        manifest: Some(manifest),
        payload,
        downloads: downloads.clone(),
    };
    let config = Config {
        manifest_url: "https://example.test/m.json".into(),
        pubkey: keys.pubkey_b64(),
        require_signed_version: false,
    };
    (
        Updater::new(config, env, Box::new(transport), Box::new(spawner)),
        downloads,
    )
}

fn linux_env(dir: &Path, appimage: bool) -> Env {
    let image = dir.join("App.AppImage");
    Env {
        os: Os::Linux,
        arch: "x86_64".into(),
        exe: PathBuf::from("/tmp/.mount_App/usr/bin/app"),
        appdir: appimage.then(|| PathBuf::from("/tmp/.mount_App")),
        appimage: appimage.then_some(image),
    }
}

const OLD: &[u8] = b"\x7fELF-old-image";
const NEW: &[u8] = b"\x7fELF-new-image-payload";

fn setup_appimage() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let image = dir.path().join("App.AppImage");
    fs::write(&image, OLD).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&image, fs::Permissions::from_mode(0o750)).unwrap();
    }
    (dir, image)
}

use std::fs;

fn dir_entries(dir: &Path) -> Vec<String> {
    let mut v: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

fn install_appimage_with(
    keys: &Keys,
    signer: &Keys,
    sign_over: &[u8],
    payload: Vec<u8>,
) -> (
    tempfile::TempDir,
    PathBuf,
    Result<InstallOutcome, UpdateError>,
) {
    let (dir, image) = setup_appimage();
    let m = manifest(
        "0.29.0",
        "linux-x86_64-appimage",
        signer.sign(sign_over, "0.29.0"),
    );
    let (u, _) = updater(
        keys,
        linux_env(dir.path(), true),
        m,
        payload,
        RecSpawner::default(),
    );
    let update = u.check("0.28.0").unwrap().expect("update offered");
    let result = update.download_and_install(|_, _| {});
    (dir, image, result)
}

fn assert_untouched(dir: &Path, image: &Path) {
    assert_eq!(fs::read(image).unwrap(), OLD);
    assert_eq!(dir_entries(dir), vec!["App.AppImage"], "no staging debris");
}

#[test]
fn good_update_replaces_the_appimage_atomically_and_keeps_its_mode() {
    let keys = Keys::new();
    let (dir, image, result) = install_appimage_with(&keys, &keys, NEW, NEW.to_vec());
    assert_eq!(result.unwrap(), InstallOutcome::Replaced(image.clone()));
    assert_eq!(fs::read(&image).unwrap(), NEW);
    assert_eq!(dir_entries(dir.path()), vec!["App.AppImage"]);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&image).unwrap().permissions().mode() & 0o777,
            0o750
        );
    }
}

#[test]
fn tampered_payload_is_rejected_and_nothing_is_written() {
    let keys = Keys::new();
    let mut evil = NEW.to_vec();
    evil[10] ^= 1;
    let (dir, image, result) = install_appimage_with(&keys, &keys, NEW, evil);
    assert!(
        matches!(result, Err(UpdateError::Signature(_))),
        "{result:?}"
    );
    assert_untouched(dir.path(), &image);
}

#[test]
fn signature_from_another_key_is_rejected() {
    let (trusted, attacker) = (Keys::new(), Keys::new());
    let (dir, image, result) = install_appimage_with(&trusted, &attacker, NEW, NEW.to_vec());
    assert!(
        matches!(result, Err(UpdateError::Signature(_))),
        "{result:?}"
    );
    assert_untouched(dir.path(), &image);
}

#[test]
fn truncated_download_is_rejected() {
    let keys = Keys::new();
    let (dir, image, result) =
        install_appimage_with(&keys, &keys, NEW, NEW[..NEW.len() - 4].to_vec());
    assert!(
        matches!(result, Err(UpdateError::Signature(_))),
        "{result:?}"
    );
    assert_untouched(dir.path(), &image);
}

#[test]
fn signed_payload_that_is_not_an_appimage_is_rejected() {
    let keys = Keys::new();
    let junk = b"#!/bin/sh\nrm -rf ~\n";
    let (dir, image, result) = install_appimage_with(&keys, &keys, junk, junk.to_vec());
    assert!(
        matches!(result, Err(UpdateError::InvalidPayload(_))),
        "{result:?}"
    );
    assert_untouched(dir.path(), &image);
}

#[test]
fn signature_for_another_version_is_rejected() {
    let keys = Keys::new();
    let (dir, image) = setup_appimage();
    // An old release's valid signature paired with a newer announced version.
    let m = manifest("0.29.0", "linux-x86_64-appimage", keys.sign(NEW, "0.20.0"));
    let (u, _) = updater(
        &keys,
        linux_env(dir.path(), true),
        m,
        NEW.to_vec(),
        RecSpawner::default(),
    );
    let r = u
        .check("0.28.0")
        .unwrap()
        .unwrap()
        .download_and_install(|_, _| {});
    assert!(
        matches!(r, Err(UpdateError::SignedVersionMismatch { .. })),
        "{r:?}"
    );
    assert_untouched(dir.path(), &image);
}

#[test]
fn no_entry_for_this_platform_means_no_update() {
    let keys = Keys::new();
    let (dir, _) = setup_appimage();
    let m = manifest("0.29.0", "windows-x86_64-nsis", keys.sign(NEW, "0.29.0"));
    let (u, _) = updater(
        &keys,
        linux_env(dir.path(), true),
        m,
        NEW.to_vec(),
        RecSpawner::default(),
    );
    assert!(u.check("0.28.0").unwrap().is_none());
}

#[test]
fn a_release_that_is_not_newer_is_not_offered() {
    let keys = Keys::new();
    let (dir, _) = setup_appimage();
    let m = manifest("0.28.0", "linux-x86_64-appimage", keys.sign(NEW, "0.28.0"));
    let (u, _) = updater(
        &keys,
        linux_env(dir.path(), true),
        m,
        NEW.to_vec(),
        RecSpawner::default(),
    );
    assert!(u.check("0.28.0").unwrap().is_none());
    assert!(u.check("0.28.1").unwrap().is_none());
}

#[test]
fn non_https_download_url_is_refused() {
    let keys = Keys::new();
    let (dir, _) = setup_appimage();
    let mut m = manifest("0.29.0", "linux-x86_64-appimage", keys.sign(NEW, "0.29.0"));
    m.platforms.get_mut("linux-x86_64-appimage").unwrap().url = "http://example.test/a".into();
    let (u, _) = updater(
        &keys,
        linux_env(dir.path(), true),
        m,
        NEW.to_vec(),
        RecSpawner::default(),
    );
    assert!(matches!(u.check("0.28.0"), Err(UpdateError::Manifest(_))));
}

#[cfg(unix)]
#[test]
fn unwritable_directory_errors_and_leaves_the_original() {
    use std::os::unix::fs::PermissionsExt;
    let keys = Keys::new();
    let (dir, image) = setup_appimage();
    let m = manifest("0.29.0", "linux-x86_64-appimage", keys.sign(NEW, "0.29.0"));
    let (u, _) = updater(
        &keys,
        linux_env(dir.path(), true),
        m,
        NEW.to_vec(),
        RecSpawner::default(),
    );
    let update = u.check("0.28.0").unwrap().unwrap();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o555)).unwrap();
    let result = update.download_and_install(|_, _| {});
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
    if result.is_ok() {
        return; // running as root: directory modes do not bind
    }
    assert!(matches!(result, Err(UpdateError::Io(_))), "{result:?}");
    assert_untouched(dir.path(), &image);
}

#[test]
fn non_appimage_linux_install_defers_to_the_package_manager_without_downloading() {
    let keys = Keys::new();
    let (dir, image) = setup_appimage();
    let m = manifest("0.29.0", "linux-x86_64", keys.sign(NEW, "0.29.0"));
    let (u, downloads) = updater(
        &keys,
        linux_env(dir.path(), false),
        m,
        NEW.to_vec(),
        RecSpawner::default(),
    );
    let outcome = u
        .check("0.28.0")
        .unwrap()
        .unwrap()
        .download_and_install(|_, _| {})
        .unwrap();
    assert_eq!(outcome, InstallOutcome::UsePackageManager);
    assert_eq!(downloads.load(Ordering::SeqCst), 0);
    assert_untouched(dir.path(), &image);
}

#[test]
fn inherited_appimage_variable_from_another_app_is_not_trusted() {
    let keys = Keys::new();
    let (dir, image) = setup_appimage();
    let mut env = linux_env(dir.path(), true);
    env.exe = PathBuf::from("/usr/bin/app"); // not inside $APPDIR
    let m = manifest("0.29.0", "linux-x86_64", keys.sign(NEW, "0.29.0"));
    let (u, _) = updater(&keys, env, m, NEW.to_vec(), RecSpawner::default());
    let outcome = u
        .check("0.28.0")
        .unwrap()
        .unwrap()
        .download_and_install(|_, _| {})
        .unwrap();
    assert_eq!(outcome, InstallOutcome::UsePackageManager);
    assert_untouched(dir.path(), &image);
}

fn app_archive(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    let mut tar = tar::Builder::new(gz);
    for (path, data) in entries {
        let mut h = tar::Header::new_gnu();
        h.set_size(data.len() as u64);
        h.set_mode(0o755);
        h.set_cksum();
        // `append_data` rejects `..`; write the raw name to test traversal.
        h.as_gnu_mut().unwrap().name[..path.len()].copy_from_slice(path.as_bytes());
        h.set_cksum();
        tar.append(&h, *data).unwrap();
    }
    tar.into_inner().unwrap().finish().unwrap()
}

fn mac_env(bundle: &Path) -> Env {
    Env {
        os: Os::Mac,
        arch: "aarch64".into(),
        exe: bundle.join("Contents/MacOS/app"),
        appdir: None,
        appimage: None,
    }
}

fn setup_bundle() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let bundle = dir.path().join("Explorer.app");
    fs::create_dir_all(bundle.join("Contents/MacOS")).unwrap();
    fs::write(bundle.join("Contents/MacOS/app"), b"old").unwrap();
    (dir, bundle)
}

#[test]
fn macos_bundle_is_swapped_for_the_extracted_one() {
    let keys = Keys::new();
    let (dir, bundle) = setup_bundle();
    let payload = app_archive(&[("Explorer.app/Contents/MacOS/app", b"new")]);
    let m = manifest(
        "0.29.0",
        "darwin-aarch64-app",
        keys.sign(&payload, "0.29.0"),
    );
    let (u, _) = updater(&keys, mac_env(&bundle), m, payload, RecSpawner::default());
    let r = u
        .check("0.28.0")
        .unwrap()
        .unwrap()
        .download_and_install(|_, _| {})
        .unwrap();
    assert_eq!(r, InstallOutcome::Replaced(bundle.clone()));
    assert_eq!(fs::read(bundle.join("Contents/MacOS/app")).unwrap(), b"new");
    assert_eq!(
        dir_entries(dir.path()),
        vec!["Explorer.app"],
        "backup and staging removed"
    );
}

#[test]
fn macos_archive_escaping_the_bundle_is_rejected_and_the_old_app_stays() {
    let keys = Keys::new();
    let (dir, bundle) = setup_bundle();
    let payload = app_archive(&[("Explorer.app/../../evil", b"x")]);
    let m = manifest(
        "0.29.0",
        "darwin-aarch64-app",
        keys.sign(&payload, "0.29.0"),
    );
    let (u, _) = updater(&keys, mac_env(&bundle), m, payload, RecSpawner::default());
    let r = u
        .check("0.28.0")
        .unwrap()
        .unwrap()
        .download_and_install(|_, _| {});
    assert!(matches!(r, Err(UpdateError::InvalidPayload(_))), "{r:?}");
    assert_eq!(fs::read(bundle.join("Contents/MacOS/app")).unwrap(), b"old");
    assert_eq!(dir_entries(dir.path()), vec!["Explorer.app"]);
}

#[test]
fn windows_installer_is_started_passively_after_verification() {
    let keys = Keys::new();
    let exe = b"MZ-installer";
    let m = manifest("0.29.0", "windows-x86_64-nsis", keys.sign(exe, "0.29.0"));
    let env = Env {
        os: Os::Windows,
        arch: "x86_64".into(),
        exe: PathBuf::from("C:/app.exe"),
        appdir: None,
        appimage: None,
    };
    let spawner = RecSpawner::default();
    let (u, _) = updater(&keys, env, m, exe.to_vec(), spawner.clone());
    let r = u
        .check("0.28.0")
        .unwrap()
        .unwrap()
        .download_and_install(|_, _| {})
        .unwrap();
    assert_eq!(r, InstallOutcome::InstallerLaunched);
    let calls = spawner.0.lock().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].1, ["/P", "/UPDATE", "/R"]);
    assert_eq!(fs::read(&calls[0].0).unwrap(), exe);
    fs::remove_dir_all(calls[0].0.parent().unwrap()).unwrap();
}

#[test]
fn windows_installer_is_not_started_for_a_bad_signature() {
    let (trusted, attacker) = (Keys::new(), Keys::new());
    let exe = b"MZ-installer";
    let m = manifest(
        "0.29.0",
        "windows-x86_64-nsis",
        attacker.sign(exe, "0.29.0"),
    );
    let env = Env {
        os: Os::Windows,
        arch: "x86_64".into(),
        exe: PathBuf::from("C:/app.exe"),
        appdir: None,
        appimage: None,
    };
    let spawner = RecSpawner::default();
    let (u, _) = updater(&trusted, env, m, exe.to_vec(), spawner.clone());
    let r = u
        .check("0.28.0")
        .unwrap()
        .unwrap()
        .download_and_install(|_, _| {});
    assert!(matches!(r, Err(UpdateError::Signature(_))));
    assert!(spawner.0.lock().unwrap().is_empty());
}

#[test]
fn production_pins_match_tauri_conf() {
    let conf: serde_json::Value =
        serde_json::from_str(include_str!("../../../../tauri.conf.json")).unwrap();
    let updater = &conf["plugins"]["updater"];
    assert_eq!(updater["pubkey"], PRODUCTION_PUBKEY);
    assert_eq!(updater["endpoints"][0], CHANNEL_MANIFEST_URL);
}
