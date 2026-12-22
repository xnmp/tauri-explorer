//! Signed self-update without the Tauri runtime (#2209), for the native shell.
//!
//! Mirrors `tauri-plugin-updater` v2 so the same release artifacts and
//! signatures work: the same `latest-alpha.json` manifest and platform keys
//! (`{os}-{arch}-{bundle}`, then `{os}-{arch}`), the same base64 minisign
//! public key and signature, and the same per-OS install steps (`install`).
//! The Tauri app keeps using the plugin (`src-tauri/src/update_check/`).
//!
//! Order of operations: fetch manifest, pick this install's entry, download,
//! verify the signature over the downloaded bytes, and only then write
//! anything. Any failure aborts; there is no unverified fallback.
//!
//! Rollback: the manifest is not signed, only the payload is. A signature
//! that names its version (`version:` in the trusted comment) pins the payload
//! to the announced version, which stops a tampered manifest pairing a new
//! version with an older release. The tauri-cli that signs our releases
//! (2.10.1) writes only `timestamp:` and `file:`, so `require_signed_version`
//! defaults to false, as in the plugin; until releases are signed with a
//! version, an attacker who controls the manifest can offer an older, validly
//! signed release (a downgrade, never an unsigned payload).
//!
//! Seams: `Transport` (network), `Spawner` (installer process), `Env` (OS,
//! executable and `$APPIMAGE` locations). The filesystem target is the path
//! `Env` names, so tests install into temp dirs.

mod install;
mod verify;

pub use install::{ProcessSpawner, Spawner};

use crate::error::AppError;
use crate::update_check::release_order::is_newer;
use crate::update_check::{
    eligibility::Os, latest_release_notice, system_updater, ChannelManifest, UpdateOffer,
    CHANNEL_MANIFEST_URL, RELEASE_TAG_URL,
};
use std::io::Read;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// `plugins.updater.pubkey` in tauri.conf.json (pinned by a test).
pub const PRODUCTION_PUBKEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDEwOERFQ0RCMDdBRDlDNUQKUldSZG5LMEgyK3lORUhwM2RNTGFYZVZyRTRWMEJyU2FLN2E2QkJrTFlTWWdEd3Vhdk5aOUxHb24K";

/// An AppImage is over 100 MB; nothing legitimate approaches this.
const MAX_DOWNLOAD_BYTES: u64 = 512 << 20;
/// Decompressed size cap for the macOS bundle archive (a gzip bomb guard).
const MAX_EXTRACTED_BYTES: u64 = 2 << 30;

#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    #[error("Update network error: {0}")]
    Network(String),
    #[error("Update manifest rejected: {0}")]
    Manifest(String),
    #[error("Update signature rejected: {0}")]
    Signature(String),
    #[error("Update signed for version {signed}, but {announced} was announced")]
    SignedVersionMismatch { signed: String, announced: String },
    #[error("Update payload rejected: {0}")]
    InvalidPayload(&'static str),
    #[error("Update archive error: {0}")]
    Archive(String),
    #[error("Self-update is not supported here: {0}")]
    Unsupported(String),
    #[error("Update I/O error: {0}")]
    Io(#[from] std::io::Error),
}

/// What `Prepared::install` did.
#[derive(Debug, PartialEq, Eq)]
pub enum InstallOutcome {
    /// The AppImage or `.app` at this path now holds the new version; the
    /// caller relaunches it.
    Replaced(PathBuf),
    /// Windows: the passive installer was started. The caller MUST quit now
    /// so the installer can replace the running files; nothing has been
    /// replaced yet.
    InstallerLaunched,
    /// Not self-updatable: a Linux deb/rpm/pacman install or a Windows
    /// portable copy. The system owns the files, so nothing was
    /// downloaded or written; tell the user to update that way.
    ManagedExternally,
}

/// Network seam.
pub trait Transport: Send + Sync {
    fn manifest(&self, url: &str) -> Result<ChannelManifest, UpdateError>;
    /// The whole body; `progress(received_total, content_length)` per chunk.
    fn download(
        &self,
        url: &str,
        progress: &mut dyn FnMut(u64, Option<u64>),
    ) -> Result<Vec<u8>, UpdateError>;
}

pub struct UreqTransport;

impl Transport for UreqTransport {
    fn manifest(&self, url: &str) -> Result<ChannelManifest, UpdateError> {
        crate::update_check::fetch_manifest(&crate::http_timeouts::bounded_agent(), url)
            .map_err(|e| UpdateError::Network(e.to_string()))
    }

    fn download(
        &self,
        url: &str,
        progress: &mut dyn FnMut(u64, Option<u64>),
    ) -> Result<Vec<u8>, UpdateError> {
        let net = |e: ureq::Error| UpdateError::Network(e.to_string());
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(30)))
            .timeout_recv_response(Some(Duration::from_secs(60)))
            .timeout_global(Some(Duration::from_secs(30 * 60)))
            .build()
            .into();
        let response = agent
            .get(url)
            .header("User-Agent", "tauri-explorer-self-update")
            .call()
            .map_err(net)?;
        let total = response.body().content_length();
        let reader = response
            .into_body()
            .into_with_config()
            .limit(MAX_DOWNLOAD_BYTES)
            .reader();
        read_capped(reader, total, MAX_DOWNLOAD_BYTES, progress)
    }
}

/// Read a whole body of at most `cap` bytes. A declared length over the cap
/// is refused before reading, the buffer is reserved from it (no regrowth
/// doubling), and a body that ends short of it is a truncated download.
fn read_capped(
    mut reader: impl Read,
    declared: Option<u64>,
    cap: u64,
    progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<Vec<u8>, UpdateError> {
    if declared.is_some_and(|d| d > cap) {
        return Err(UpdateError::Network("the download is too large".into()));
    }
    let mut bytes = Vec::with_capacity(declared.unwrap_or(0) as usize);
    let mut chunk = [0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        if bytes.len() as u64 + n as u64 > cap {
            return Err(UpdateError::Network("the download is too large".into()));
        }
        bytes.extend_from_slice(&chunk[..n]);
        progress(bytes.len() as u64, declared);
    }
    if declared.is_some_and(|d| d != bytes.len() as u64) {
        return Err(UpdateError::Network("the download was truncated".into()));
    }
    Ok(bytes)
}

/// Where and what this process is.
#[derive(Debug, Clone)]
pub struct Env {
    pub os: Os,
    /// The plugin's arch spelling: `x86_64`, `aarch64`, `i686`, `armv7`, ...
    pub arch: String,
    pub exe: PathBuf,
    /// `$APPDIR` / `$APPIMAGE`, set by the AppImage runtime.
    pub appdir: Option<PathBuf>,
    pub appimage: Option<PathBuf>,
    /// Windows: installed by the NSIS installer (its `uninstall.exe` sits
    /// beside the exe).
    pub windows_nsis: bool,
    /// Windows: under Program Files, where the MSI installs per machine. A
    /// copy anywhere else is portable and is not self-updated.
    pub windows_program_files: bool,
}

impl Env {
    pub fn current() -> Result<Self, UpdateError> {
        let var = |name: &str| {
            std::env::var_os(name)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        let exe = std::env::current_exe()?;
        Ok(Self {
            os: Os::current(),
            arch: match std::env::consts::ARCH {
                "x86" => "i686",
                "arm" => "armv7",
                other => other,
            }
            .to_string(),
            windows_nsis: exe
                .parent()
                .is_some_and(|dir| dir.join("uninstall.exe").is_file()),
            windows_program_files: ["ProgramFiles", "ProgramW6432"]
                .into_iter()
                .filter_map(var)
                .any(|dir| exe.starts_with(dir)),
            exe,
            appdir: var("APPDIR"),
            appimage: var("APPIMAGE"),
        })
    }

    fn plan(&self) -> Result<Plan, UpdateError> {
        match self.os {
            Os::Linux => Ok(match (&self.appdir, &self.appimage) {
                // `$APPIMAGE` is inherited by children, so it alone could
                // name another app's image: the executable must be inside
                // this AppImage's mount.
                (Some(dir), Some(image)) if image.is_absolute() && self.exe.starts_with(dir) => {
                    Plan::AppImage(image.clone())
                }
                _ => Plan::External,
            }),
            Os::Mac => {
                if !crate::update_check::eligibility::is_installed_macos_app(&self.exe) {
                    return Err(UpdateError::Unsupported(
                        "run the app from an installed .app bundle".into(),
                    ));
                }
                let bundle = self
                    .exe
                    .ancestors()
                    .filter(|p| p.extension().is_some_and(|e| e == "app"))
                    .last()
                    .ok_or_else(|| UpdateError::Unsupported("no .app bundle found".into()))?;
                Ok(Plan::MacApp(bundle.to_path_buf()))
            }
            Os::Windows if self.windows_nsis => Ok(Plan::Nsis),
            Os::Windows if self.windows_program_files => Ok(Plan::Msi),
            Os::Windows => Ok(Plan::External),
            Os::Other => Err(UpdateError::Unsupported("this OS".into())),
        }
    }
}

enum Plan {
    AppImage(PathBuf),
    MacApp(PathBuf),
    Nsis,
    Msi,
    External,
}

impl Plan {
    /// Whether this process can put the update in place: the Windows
    /// installers elevate themselves, the others replace files beside the
    /// running copy.
    fn installable(&self) -> bool {
        match self {
            Plan::AppImage(target) | Plan::MacApp(target) => {
                target.parent().is_some_and(dir_writable)
            }
            Plan::Nsis | Plan::Msi => true,
            Plan::External => false,
        }
    }

    /// Manifest keys to try, most specific first (the plugin's order).
    fn keys(&self, env: &Env) -> Vec<String> {
        let (os, bundles): (&str, &[&str]) = match self {
            Plan::AppImage(_) => ("linux", &["appimage"]),
            Plan::MacApp(_) => ("darwin", &["app"]),
            Plan::Nsis => ("windows", &["nsis"]),
            Plan::Msi => ("windows", &["msi"]),
            // Only existence matters: any newer entry means "update it the
            // way you installed it". The manifest publishes `-deb`/`-rpm`.
            Plan::External if env.os == Os::Windows => ("windows", &["nsis", "msi"]),
            Plan::External => ("linux", &["appimage", "deb", "rpm"]),
        };
        let base = format!("{os}-{}", env.arch);
        bundles
            .iter()
            .map(|b| format!("{base}-{b}"))
            .chain([base.clone()])
            .collect()
    }
}

/// Whether this process may create files in `dir`.
#[cfg(unix)]
fn dir_writable(dir: &std::path::Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(path) = std::ffi::CString::new(dir.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: `path` is a valid NUL-terminated string for the call's duration.
    unsafe { libc::access(path.as_ptr(), libc::W_OK) == 0 }
}

#[cfg(not(unix))]
fn dir_writable(_dir: &std::path::Path) -> bool {
    false
}

#[derive(Clone)]
pub struct Config {
    pub manifest_url: String,
    /// Base64 of a minisign public-key file, as in `plugins.updater.pubkey`.
    pub pubkey: String,
    /// Reject signatures that name no version (the plugin's default: accept).
    pub require_signed_version: bool,
}

impl Config {
    pub fn production() -> Self {
        Self {
            manifest_url: CHANNEL_MANIFEST_URL.to_string(),
            pubkey: PRODUCTION_PUBKEY.to_string(),
            require_signed_version: false,
        }
    }
}

struct Inner {
    config: Config,
    env: Env,
    transport: Box<dyn Transport>,
    spawner: Box<dyn Spawner>,
}

#[derive(Clone)]
pub struct Updater(Arc<Inner>);

impl Updater {
    /// This process, the production channel and key.
    pub fn production() -> Result<Self, UpdateError> {
        Ok(Self::new(
            Config::production(),
            Env::current()?,
            Box::new(UreqTransport),
            Box::new(ProcessSpawner),
        ))
    }

    pub fn new(
        config: Config,
        env: Env,
        transport: Box<dyn Transport>,
        spawner: Box<dyn Spawner>,
    ) -> Self {
        Self(Arc::new(Inner {
            config,
            env,
            transport,
            spawner,
        }))
    }

    /// The channel's release, if newer than `current_version` (ordered by
    /// `release_order`) and published for this install. `Ok(None)` also when
    /// the manifest has no entry for this install's platform keys.
    pub fn check(&self, current_version: &str) -> Result<Option<Update>, UpdateError> {
        let inner = &self.0;
        let manifest = inner.transport.manifest(&inner.config.manifest_url)?;
        let version = manifest.version.trim_start_matches('v').to_string();
        if !crate::update_check::is_plain_version(&version) {
            return Err(UpdateError::Manifest(format!(
                "invalid version {version:?}"
            )));
        }
        if !is_newer(&version, current_version) {
            return Ok(None);
        }
        let plan = inner.env.plan()?;
        let Some(entry) = plan
            .keys(&inner.env)
            .iter()
            .find_map(|key| manifest.platforms.get(key))
        else {
            return Ok(None);
        };
        if !entry.url.starts_with("https://") {
            return Err(UpdateError::Manifest(
                "the download URL is not https".into(),
            ));
        }
        Ok(Some(Update {
            updater: self.clone(),
            plan,
            current_version: current_version.to_string(),
            version,
            notes: manifest.notes.clone(),
            url: entry.url.clone(),
            signature: entry.signature.clone(),
        }))
    }
}

pub struct Update {
    updater: Updater,
    plan: Plan,
    pub current_version: String,
    pub version: String,
    pub notes: Option<String>,
    url: String,
    signature: String,
}

impl Update {
    /// Download and verify. Blocking: call from a blocking worker.
    /// `progress(received, total)` runs per chunk.
    pub fn download(
        self,
        mut progress: impl FnMut(u64, Option<u64>),
    ) -> Result<Prepared, UpdateError> {
        let inner = &self.updater.0;
        if matches!(self.plan, Plan::External) {
            return Ok(Prepared {
                update: self,
                bytes: Vec::new(),
            });
        }
        let bytes = inner.transport.download(&self.url, &mut progress)?;
        verify::verify(
            &bytes,
            &self.signature,
            &inner.config.pubkey,
            &self.version,
            inner.config.require_signed_version,
        )?;
        Ok(Prepared {
            update: self,
            bytes,
        })
    }
}

/// A downloaded payload whose signature was accepted.
pub struct Prepared {
    update: Update,
    bytes: Vec<u8>,
}

impl Prepared {
    pub fn install(&self) -> Result<InstallOutcome, UpdateError> {
        let Update {
            updater,
            plan,
            version,
            ..
        } = &self.update;
        let spawner = &*updater.0.spawner;
        match plan {
            Plan::AppImage(path) => install::install_appimage(path, &self.bytes),
            Plan::MacApp(bundle) => install::install_app_bundle(bundle, &self.bytes),
            Plan::Nsis => install::install_nsis(&self.bytes, version, spawner),
            Plan::Msi => install::install_msi(&self.bytes, version, spawner),
            Plan::External => Ok(InstallOutcome::ManagedExternally),
        }
    }
}

/// The process's one update, shared by every window: downloaded once, kept in
/// memory until the user restarts into it. The lock is held across the
/// download, so a second window's check waits and then sees the same update.
#[derive(Clone, Default)]
pub struct Job(Arc<Mutex<Option<Prepared>>>);

impl Job {
    fn slot(&self) -> std::sync::MutexGuard<'_, Option<Prepared>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The version now ready to install. `None`: nothing newer, or this copy
    /// cannot replace itself, in which case nothing is downloaded.
    pub fn prepare(
        &self,
        updater: &Updater,
        current_version: &str,
    ) -> Result<Option<String>, UpdateError> {
        let mut slot = self.slot();
        if slot.is_none() {
            *slot = updater
                .check(current_version)?
                .filter(|update| update.plan.installable())
                .map(|update| update.download(|_, _| {}))
                .transpose()?;
        }
        Ok(slot.as_ref().map(|ready| ready.update.version.clone()))
    }

    /// Install what `prepare` downloaded. A failure keeps it, so a declined
    /// elevation prompt can be retried.
    pub fn install(&self) -> Result<InstallOutcome, UpdateError> {
        match self.slot().as_ref() {
            Some(ready) => ready.install(),
            None => Err(UpdateError::Unsupported(
                "no update is ready to install".into(),
            )),
        }
    }
}

/// The native shell's update check. With `auto_install`, a copy that can
/// replace itself gets the newer release downloaded into `job` and a `ready`
/// offer; any other, or a failed download, gets the notice that a release
/// exists.
pub async fn latest_offer(
    job: Job,
    current_version: &'static str,
    auto_install: bool,
) -> Result<Option<UpdateOffer>, AppError> {
    if auto_install {
        let prepared = crate::executor::spawn_blocking(move || {
            job.prepare(&Updater::production()?, current_version)
        })
        .await
        .map_err(|e| AppError::Other(format!("Task join error: {e}")))?;
        match prepared {
            Ok(Some(version)) => {
                return Ok(Some(UpdateOffer {
                    url: format!("{RELEASE_TAG_URL}{version}"),
                    version,
                    ready: true,
                    system_updater: None,
                }))
            }
            Ok(None) => {}
            Err(e) => log::warn!("Update(self-update-unavailable): {e}"),
        }
    }
    let notice = latest_release_notice(current_version).await?;
    Ok(notice.map(|offer| UpdateOffer {
        system_updater: std::env::current_exe()
            .ok()
            .and_then(|exe| system_updater::detect_for_executable(&exe)),
        ..offer
    }))
}

#[cfg(test)]
mod tests;
