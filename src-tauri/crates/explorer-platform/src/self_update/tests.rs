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
        // The kind the release key is, and the one the updater verifies.
        let algorithm = minisign::KeyAlgorithm::Ed25519;
        let kp = minisign::KeyPair::generate_unencrypted_keypair(algorithm).unwrap();
        Self {
            pk: kp.pk,
            sk: kp.sk,
        }
    }
    fn pubkey_b64(&self) -> String {
        b64(&self.pk.to_box().unwrap().to_string())
    }
    fn sign(&self, data: &[u8], version: &str) -> String {
        self.sign_with(data, &format!("timestamp:1\tfile:app\tversion:{version}"))
    }
    fn sign_with(&self, data: &[u8], comment: &str) -> String {
        let sig = minisign::sign(
            Some(&self.pk),
            &self.sk,
            Cursor::new(data),
            Some(comment),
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
    updater_with(keys, env, manifest, payload, Box::new(spawner), false)
}

fn updater_with(
    keys: &Keys,
    env: Env,
    manifest: ChannelManifest,
    payload: Vec<u8>,
    spawner: Box<dyn Spawner>,
    require_signed_version: bool,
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
        require_signed_version,
    };
    (
        Updater::new(config, env, Box::new(transport), spawner),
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
        windows_nsis: false,
        windows_program_files: false,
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
    let result = update.download(|_, _| {}).and_then(|ready| ready.install());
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
        .download(|_, _| {})
        .and_then(|ready| ready.install());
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
    let result = update.download(|_, _| {}).and_then(|ready| ready.install());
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
    let m = manifest("0.29.0", "linux-x86_64-deb", keys.sign(NEW, "0.29.0"));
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
        .download(|_, _| {})
        .and_then(|ready| ready.install())
        .unwrap();
    assert_eq!(outcome, InstallOutcome::ManagedExternally);
    assert_eq!(downloads.load(Ordering::SeqCst), 0);
    assert_untouched(dir.path(), &image);
}

#[test]
fn inherited_appimage_variable_from_another_app_is_not_trusted() {
    let keys = Keys::new();
    let (dir, image) = setup_appimage();
    let mut env = linux_env(dir.path(), true);
    env.exe = PathBuf::from("/usr/bin/app"); // not inside $APPDIR
    let m = manifest("0.29.0", "linux-x86_64-deb", keys.sign(NEW, "0.29.0"));
    let (u, _) = updater(&keys, env, m, NEW.to_vec(), RecSpawner::default());
    let outcome = u
        .check("0.28.0")
        .unwrap()
        .unwrap()
        .download(|_, _| {})
        .and_then(|ready| ready.install())
        .unwrap();
    assert_eq!(outcome, InstallOutcome::ManagedExternally);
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
        windows_nsis: true,
        windows_program_files: false,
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
        .download(|_, _| {})
        .and_then(|ready| ready.install())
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
        .download(|_, _| {})
        .and_then(|ready| ready.install());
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
        windows_nsis: true,
        windows_program_files: false,
    };
    let spawner = RecSpawner::default();
    let (u, _) = updater(&keys, env, m, exe.to_vec(), spawner.clone());
    let r = u
        .check("0.28.0")
        .unwrap()
        .unwrap()
        .download(|_, _| {})
        .and_then(|ready| ready.install())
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
        windows_nsis: true,
        windows_program_files: false,
    };
    let spawner = RecSpawner::default();
    let (u, _) = updater(&trusted, env, m, exe.to_vec(), spawner.clone());
    let r = u
        .check("0.28.0")
        .unwrap()
        .unwrap()
        .download(|_, _| {})
        .and_then(|ready| ready.install());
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

fn link_archive(entries: &[(&str, tar::EntryType, &str)]) -> Vec<u8> {
    let gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    let mut tar = tar::Builder::new(gz);
    for (path, kind, target) in entries {
        let mut h = tar::Header::new_gnu();
        h.set_entry_type(*kind);
        h.set_size(0);
        h.set_mode(0o755);
        h.set_path(path).unwrap();
        if !target.is_empty() {
            h.set_link_name(target).unwrap();
        }
        h.set_cksum();
        tar.append(&h, std::io::empty()).unwrap();
    }
    tar.into_inner().unwrap().finish().unwrap()
}

fn macos_install(
    payload: Vec<u8>,
) -> (
    tempfile::TempDir,
    PathBuf,
    Result<InstallOutcome, UpdateError>,
) {
    let keys = Keys::new();
    let (dir, bundle) = setup_bundle();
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
        .download(|_, _| {})
        .and_then(|ready| ready.install());
    (dir, bundle, r)
}

#[test]
fn macos_symlink_entries_are_rejected_even_when_a_file_follows_them() {
    use tar::EntryType::{Directory, Regular, Symlink};
    let outside = tempfile::tempdir().unwrap();
    let payload = link_archive(&[
        ("Explorer.app/", Directory, ""),
        (
            "Explorer.app/Contents",
            Symlink,
            outside.path().to_str().unwrap(),
        ),
        ("Explorer.app/Contents/pwned", Regular, ""),
    ]);
    let (dir, bundle, r) = macos_install(payload);
    assert!(matches!(r, Err(UpdateError::InvalidPayload(_))), "{r:?}");
    assert!(
        dir_entries(outside.path()).is_empty(),
        "nothing written through the link"
    );
    assert_eq!(fs::read(bundle.join("Contents/MacOS/app")).unwrap(), b"old");
    assert_eq!(dir_entries(dir.path()), vec!["Explorer.app"]);
}

#[test]
fn macos_hardlink_entries_are_rejected() {
    use tar::EntryType::{Link, Regular};
    let payload = link_archive(&[
        ("Explorer.app/a", Regular, ""),
        ("Explorer.app/b", Link, "/etc/passwd"),
    ]);
    let (dir, bundle, r) = macos_install(payload);
    assert!(matches!(r, Err(UpdateError::InvalidPayload(_))), "{r:?}");
    assert_eq!(fs::read(bundle.join("Contents/MacOS/app")).unwrap(), b"old");
    assert_eq!(dir_entries(dir.path()), vec!["Explorer.app"]);
}

#[test]
fn decompressed_archive_beyond_the_cap_is_rejected() {
    let big = vec![0u8; 1 << 20]; // compresses to ~1 KiB
    let payload = app_archive(&[("Explorer.app/Contents/big", &big)]);
    let dest = tempfile::tempdir().unwrap();
    let r = install::extract_bundle(&payload, dest.path(), 64 * 1024);
    assert!(matches!(r, Err(UpdateError::Archive(_))), "{r:?}");
    // The same archive passes under a larger cap.
    let ok = tempfile::tempdir().unwrap();
    install::extract_bundle(&payload, ok.path(), 4 << 20).unwrap();
}

#[test]
fn macos_bundle_is_the_outermost_app_ancestor() {
    let mut env = mac_env(Path::new("/Applications/Outer.app"));
    env.exe =
        PathBuf::from("/Applications/Outer.app/Contents/Frameworks/Helper.app/Contents/MacOS/h");
    match env.plan().unwrap() {
        Plan::MacApp(b) => assert_eq!(b, Path::new("/Applications/Outer.app")),
        _ => panic!("expected a bundle plan"),
    }
}

#[test]
fn download_reader_enforces_the_cap_and_the_declared_length() {
    let body = vec![7u8; 1000];
    let mut seen = Vec::new();
    let ok = read_capped(&body[..], Some(1000), 2000, &mut |n, t| seen.push((n, t))).unwrap();
    assert_eq!(ok, body);
    assert_eq!(seen.last(), Some(&(1000, Some(1000))));
    // Declared over the cap: refused before reading.
    let r = read_capped(&body[..], Some(5000), 2000, &mut |_, _| {});
    assert!(matches!(r, Err(UpdateError::Network(m)) if m.contains("too large")));
    // Undeclared body that outgrows the cap.
    let r = read_capped(&body[..], None, 999, &mut |_, _| {});
    assert!(matches!(r, Err(UpdateError::Network(m)) if m.contains("too large")));
    // Body shorter than declared.
    let r = read_capped(&body[..900], Some(1000), 2000, &mut |_, _| {});
    assert!(matches!(r, Err(UpdateError::Network(m)) if m.contains("truncated")));
}

#[test]
fn unversioned_signature_is_accepted_by_default_and_refused_when_required() {
    let keys = Keys::new();
    let unversioned = keys.sign_with(NEW, "timestamp:1\tfile:app");
    let run = |require| {
        let (dir, image) = setup_appimage();
        let m = manifest("0.29.0", "linux-x86_64-appimage", unversioned.clone());
        let (u, _) = updater_with(
            &keys,
            linux_env(dir.path(), true),
            m,
            NEW.to_vec(),
            Box::new(RecSpawner::default()),
            require,
        );
        let r = u
            .check("0.28.0")
            .unwrap()
            .unwrap()
            .download(|_, _| {})
            .and_then(|ready| ready.install());
        (dir, image, r)
    };
    let (_dir, image, r) = run(false);
    assert!(r.is_ok());
    assert_eq!(fs::read(image).unwrap(), NEW);
    let (dir, image, r) = run(true);
    assert!(matches!(r, Err(UpdateError::Signature(_))), "{r:?}");
    assert_untouched(dir.path(), &image);
}

#[test]
fn windows_portable_copy_is_left_to_its_owner_without_downloading() {
    let keys = Keys::new();
    let m = manifest("0.29.0", "windows-x86_64-msi", keys.sign(b"MZ", "0.29.0"));
    let env = Env {
        os: Os::Windows,
        arch: "x86_64".into(),
        exe: PathBuf::from("C:/app.exe"),
        appdir: None,
        appimage: None,
        windows_nsis: false,
        windows_program_files: false,
    };
    let spawner = RecSpawner::default();
    let (u, downloads) = updater(&keys, env, m, b"MZ".to_vec(), spawner.clone());
    let r = u
        .check("0.28.0")
        .unwrap()
        .unwrap()
        .download(|_, _| {})
        .and_then(|ready| ready.install())
        .unwrap();
    assert_eq!(r, InstallOutcome::ManagedExternally);
    assert_eq!(downloads.load(Ordering::SeqCst), 0);
    assert!(spawner.0.lock().unwrap().is_empty());
}

#[test]
fn failed_installer_launch_removes_the_staged_installer() {
    struct Failing(Arc<Mutex<Option<PathBuf>>>);
    impl Spawner for Failing {
        fn spawn(&self, program: &Path, _: &[&str]) -> std::io::Result<()> {
            *self.0.lock().unwrap() = Some(program.to_path_buf());
            Err(std::io::Error::other("UAC declined"))
        }
    }
    let seen = Arc::new(Mutex::new(None));
    let r = install::install_nsis(b"MZ-installer", "9.9.9", &Failing(seen.clone()));
    assert!(matches!(r, Err(UpdateError::Io(_))), "{r:?}");
    let program = seen.lock().unwrap().clone().unwrap();
    assert!(!program.exists());
    assert!(!program.parent().unwrap().exists());
}

#[test]
fn a_program_files_copy_updates_through_its_msi() {
    let keys = Keys::new();
    let msi = b"\xd0\xcf\x11\xe0-package";
    let m = manifest("0.29.0", "windows-x86_64-msi", keys.sign(msi, "0.29.0"));
    let env = Env {
        windows_program_files: true,
        os: Os::Windows,
        ..linux_env(Path::new("/"), false)
    };
    let spawner = RecSpawner::default();
    let (u, _) = updater(&keys, env, m, msi.to_vec(), spawner.clone());
    let job = Job::default();
    assert_eq!(
        job.prepare(&u, "0.28.0").unwrap().as_deref(),
        Some("0.29.0")
    );
    assert_eq!(job.install().unwrap(), InstallOutcome::InstallerLaunched);
    let calls = spawner.0.lock().unwrap();
    let (program, args) = &calls[0];
    assert!(program.ends_with("msiexec.exe"));
    assert_eq!(args[0], "/i");
    assert_eq!(
        args[2..],
        ["/passive", "/promptrestart", "AUTOLAUNCHAPP=True"]
    );
    let package = PathBuf::from(args[1].trim_matches('"'));
    assert_eq!(fs::read(&package).unwrap(), msi);
    fs::remove_dir_all(package.parent().unwrap()).unwrap();
}

// An AppImage is replaced only where its folder is writable, which is a Unix check.
#[cfg(unix)]
#[test]
fn every_window_shares_one_download_and_installs_it_only_when_asked() {
    let keys = Keys::new();
    let (dir, image) = setup_appimage();
    let m = manifest("0.29.0", "linux-x86_64-appimage", keys.sign(NEW, "0.29.0"));
    let (u, downloads) = updater(
        &keys,
        linux_env(dir.path(), true),
        m,
        NEW.to_vec(),
        RecSpawner::default(),
    );
    let job = Job::default();
    assert!(matches!(job.install(), Err(UpdateError::Unsupported(_))));
    for window in [&job, &job.clone()] {
        assert_eq!(
            window.prepare(&u, "0.28.0").unwrap().as_deref(),
            Some("0.29.0")
        );
    }
    assert_eq!(downloads.load(Ordering::SeqCst), 1);
    assert_untouched(dir.path(), &image);
    assert_eq!(
        job.install().unwrap(),
        InstallOutcome::Replaced(image.clone())
    );
    assert_eq!(fs::read(&image).unwrap(), NEW);
}

#[test]
fn a_copy_that_cannot_replace_itself_downloads_nothing() {
    let keys = Keys::new();
    let m = manifest("0.29.0", "linux-x86_64-deb", keys.sign(NEW, "0.29.0"));
    let (u, downloads) = updater(
        &keys,
        linux_env(Path::new("/"), false),
        m,
        NEW.to_vec(),
        RecSpawner::default(),
    );
    assert_eq!(Job::default().prepare(&u, "0.28.0").unwrap(), None);
    let missing = Path::new("/nonexistent-directory");
    let m = manifest("0.29.0", "linux-x86_64-appimage", keys.sign(NEW, "0.29.0"));
    let (image, more) = updater(
        &keys,
        linux_env(missing, true),
        m,
        NEW.to_vec(),
        RecSpawner::default(),
    );
    assert_eq!(Job::default().prepare(&image, "0.28.0").unwrap(), None);
    assert_eq!(downloads.load(Ordering::SeqCst), 0);
    assert_eq!(more.load(Ordering::SeqCst), 0);
}
