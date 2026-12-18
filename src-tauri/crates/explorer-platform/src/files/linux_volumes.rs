//! UDisks2 discovery supplements the mount table; only an explicit click mounts.
//!
//! Discovery reads the cached snapshot of one long-lived subscription
//! (`linux_volume_monitor`), so polling `list_drives` never touches the bus.
use super::drives::{Drive, DriveKind};
use super::linux_gvfs_watch::GvfsWatch;
use super::linux_mount_watch::{host_mount_table_drives, MountTableWatch};
use super::linux_volume_monitor::{Discovery, MonitorConfig, VolumeMonitor};
use crate::error::AppError;
use std::{collections::HashMap, path::Path, sync::OnceLock, time::Duration};
use zbus::{fdo::ManagedObjects, zvariant::OwnedValue, Connection};

pub const SERVICE: &str = "org.freedesktop.UDisks2";
pub const ROOT: &str = "/org/freedesktop/UDisks2";
const BLOCK: &str = "org.freedesktop.UDisks2.Block";
const FILESYSTEM: &str = "org.freedesktop.UDisks2.Filesystem";
const DISK: &str = "org.freedesktop.UDisks2.Drive";
type Properties = HashMap<String, OwnedValue>;

/// One eligible UDisks filesystem volume and its block-device source, which
/// joins it to the process mount table.
#[derive(Debug, Clone, PartialEq)]
pub struct Volume {
    pub drive: Drive,
    source: Option<String>,
    /// UDisks `IdType` (`ntfs`, `exfat`, …), for explaining mount failures.
    fstype: Option<String>,
}

fn string<'a>(properties: &'a Properties, key: &str) -> Option<&'a str> {
    properties.get(key).and_then(|v| <&str>::try_from(v).ok())
}
fn flag(properties: &Properties, key: &str) -> bool {
    properties
        .get(key)
        .and_then(|v| bool::try_from(v).ok())
        .unwrap_or(false)
}
fn bytes_string(properties: &Properties, key: &str) -> Option<String> {
    let mut bytes = Vec::<u8>::try_from(properties.get(key)?.try_clone().ok()?).ok()?;
    if bytes.last() == Some(&0) {
        bytes.pop();
    }
    String::from_utf8(bytes).ok()
}
fn mount_path(properties: &Properties) -> Option<String> {
    let value = properties.get("MountPoints")?.try_clone().ok()?;
    Vec::<Vec<u8>>::try_from(value)
        .ok()?
        .into_iter()
        .find_map(|mut bytes| {
            if bytes.last() == Some(&0) {
                bytes.pop();
            }
            String::from_utf8(bytes)
                .ok()
                .filter(|path| valid_mount_path(path))
        })
}
fn valid_mount_path(path: &str) -> bool {
    path.starts_with('/') && !path.contains('\0')
}

/// Eligible removable filesystem volumes in a UDisks snapshot, by identity.
pub fn volumes(objects: &ManagedObjects) -> Vec<Volume> {
    let mut found = Vec::new();
    for (id, interfaces) in objects {
        let Some(block) = interfaces.get(BLOCK) else {
            continue;
        };
        let Some(filesystem) = interfaces.get(FILESYSTEM) else {
            continue;
        };
        if flag(block, "HintIgnore") || string(block, "IdUsage") != Some("filesystem") {
            continue;
        }
        let Some(disk_id) = block
            .get("Drive")
            .and_then(|v| <&zbus::zvariant::ObjectPath>::try_from(v).ok())
        else {
            continue;
        };
        let Some(disk) = objects.get(disk_id).and_then(|i| i.get(DISK)) else {
            continue;
        };
        // USB hard disks often report Removable=false, just like on Windows.
        if !flag(disk, "Removable")
            && !flag(disk, "MediaRemovable")
            && string(disk, "ConnectionBus") != Some("usb")
        {
            continue;
        }
        let path = mount_path(filesystem);
        if path
            .as_deref()
            .is_some_and(super::drives::is_linux_system_mount)
        {
            continue;
        }
        let name = string(block, "IdLabel")
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| id.as_str().rsplit('/').next().unwrap_or("Removable volume"));
        found.push(Volume {
            drive: Drive {
                name: name.into(),
                path,
                kind: DriveKind::Removable,
                device_id: Some(id.to_string()),
                detail: None,
                provider: None,
            },
            source: bytes_string(block, "Device"),
            fstype: string(block, "IdType").map(str::to_owned),
        });
    }
    found.sort_by(|a, b| a.drive.device_id.cmp(&b.drive.device_id));
    found
}

pub enum FetchError {
    /// No reply within the two-second discovery deadline.
    TimedOut,
    Bus(zbus::Error),
}

/// One `GetManagedObjects` round trip on an existing connection.
pub async fn fetch_objects(connection: &Connection) -> Result<ManagedObjects, FetchError> {
    let fetch = async {
        let proxy = zbus::fdo::ObjectManagerProxy::builder(connection)
            .destination(SERVICE)?
            .path(ROOT)?
            .build()
            .await?;
        proxy.get_managed_objects().await.map_err(zbus::Error::from)
    };
    match tokio::time::timeout(Duration::from_secs(2), fetch).await {
        Ok(result) => result.map_err(FetchError::Bus),
        Err(_) => Err(FetchError::TimedOut),
    }
}
async fn objects(connection: &Connection) -> Result<ManagedObjects, AppError> {
    fetch_objects(connection).await.map_err(|e| match e {
        FetchError::TimedOut => AppError::Other("Linux storage service (UDisks2) timed out".into()),
        FetchError::Bus(e) => {
            AppError::Other(format!("Linux storage service (UDisks2) unavailable: {e}"))
        }
    })
}
async fn session_connection() -> Result<Connection, AppError> {
    tokio::time::timeout(Duration::from_secs(2), Connection::session())
        .await
        .map_err(|_| AppError::Other("Session bus connection timed out".into()))?
        .map_err(|e| AppError::Other(format!("Session bus unavailable: {e}")))
}
async fn system_connection() -> Result<Connection, AppError> {
    tokio::time::timeout(Duration::from_secs(2), Connection::system())
        .await
        .map_err(|_| {
            AppError::Other("Linux storage service (UDisks2) connection timed out".into())
        })?
        .map_err(|e| AppError::Other(format!("Linux storage service (UDisks2) unavailable: {e}")))
}

/// Merge the original mount-table snapshot with UDisks by device source and
/// mount path. The newer UDisks mount state wins, including an unmounted path
/// after an external unmount, so one volume never becomes two rows.
fn merge_with_mountinfo(mounted: &mut Vec<Drive>, desktop: &[Volume], mountinfo: &str) {
    let mounts = super::drives::parse_linux_mounts(mountinfo);
    for volume in desktop {
        let source_paths: Vec<_> = mounts
            .iter()
            .filter(|m| volume.source.as_deref() == Some(&m.source))
            .map(|m| m.path.as_str())
            .collect();
        mounted.retain(|d| {
            let Some(path) = d.path.as_deref() else {
                return true;
            };
            !(source_paths.contains(&path) || volume.drive.path.as_deref() == Some(path))
        });
        mounted.push(volume.drive.clone());
    }
}

/// Apply the subscription's discovery to mount-table drives. Unavailable
/// UDisks keeps mounted and cloud discovery unchanged (ADR 0025).
async fn merge_discovery(
    mut mounted: Vec<Drive>,
    mountinfo: &str,
    monitor: &VolumeMonitor,
) -> Vec<Drive> {
    if let Discovery::Live(volumes) = monitor.discovery().await {
        merge_with_mountinfo(&mut mounted, &volumes, mountinfo);
    }
    mounted
}

static MONITOR: OnceLock<VolumeMonitor> = OnceLock::new();

static MOUNT_WATCH: OnceLock<MountTableWatch> = OnceLock::new();
static GVFS_WATCH: OnceLock<GvfsWatch> = OnceLock::new();

/// Register the process-wide change sources, which call `announce` on every
/// change: the UDisks monitor (connected on the first discovery request) with
/// its liveness, the mount-table watch for mounts UDisks never reports, and
/// the GVfs mount tracker for GVfs entries no mount table shows, both without
/// one. `spawn` runs the latter two's registration on the shell's runtime.
pub fn init_monitor(
    announce: impl Fn(Option<bool>) + Clone + Send + Sync + 'static,
    spawn: impl Fn(std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>>),
) {
    let handle = announce.clone();
    let monitor = VolumeMonitor::new(MonitorConfig::default(), system_connection, move |live| {
        handle(Some(live))
    });
    if MONITOR.set(monitor).is_err() {
        log::warn!("Linux volume monitor initialized more than once");
    }
    let handle = announce.clone();
    spawn(Box::pin(async move {
        let dir = super::drives::linux_gvfs_dir();
        match GvfsWatch::start(session_connection(), dir, move || handle(None)).await {
            Ok(watch) => {
                let _ = GVFS_WATCH.set(watch);
            }
            Err(error) => log::warn!("GVfs mount changes will not be pushed: {error}"),
        }
    }));
    spawn(Box::pin(async move {
        let notify = move || announce(None);
        match MountTableWatch::spawn(
            Path::new("/proc/self/mountinfo"),
            host_mount_table_drives,
            notify,
        ) {
            Ok(watch) => {
                let _ = MOUNT_WATCH.set(watch);
            }
            // The frontend's backstop poll still covers the mount table.
            Err(error) => log::warn!("Mount-table changes will not be pushed: {error}"),
        }
    }));
}

pub async fn supplement(mounted: Vec<Drive>, mountinfo: &str) -> Vec<Drive> {
    match MONITOR.get() {
        Some(monitor) => merge_discovery(mounted, mountinfo, monitor).await,
        None => mounted,
    }
}

/// Whether drive changes are currently pushed to the frontend.
pub fn updates_live() -> bool {
    MONITOR.get().is_some_and(VolumeMonitor::is_live)
}

/// The production merge over a monitor's cached discovery, parameterized over
/// mount-table/sysfs/D-Bus fixtures. Exercised directly by this module's own
/// tests (`test_support/linux_removable_volumes.rs`, #926); no production
/// caller needs it since `supplement` fixes the real mount table and sysfs,
/// so it is test-only rather than a `#[doc(hidden)] pub` seam.
#[cfg(test)]
async fn enumerate_with_monitor(
    mountinfo: &str,
    sys_block: &Path,
    labels: &Path,
    monitor: Option<&VolumeMonitor>,
) -> Vec<Drive> {
    let mounted = super::drives::parse_linux_block_mounts_with_labels(mountinfo, sys_block, labels);
    match monitor {
        Some(monitor) => merge_discovery(mounted, mountinfo, monitor).await,
        None => mounted,
    }
}

pub async fn mount(device_id: &str) -> Result<String, AppError> {
    match MONITOR.get() {
        Some(monitor) => mount_with_monitor(monitor, device_id).await,
        None => mount_with_connection(&system_connection().await?, device_id).await,
    }
}

/// Mount on the monitor's connection, then resynchronize so the caller's next
/// discovery already reflects the outcome (mounted, or raced by another client).
async fn mount_with_monitor(monitor: &VolumeMonitor, device_id: &str) -> Result<String, AppError> {
    let connection = match monitor.connection() {
        Some(connection) => connection,
        None => system_connection().await?,
    };
    let result = mount_with_connection(&connection, device_id).await;
    monitor.resync().await;
    result
}

const UDISKS_ERROR: &str = "org.freedesktop.UDisks2.Error.";

/// A user-facing reason for a failed UDisks `Mount` call (#1660). UDisks
/// reports polkit outcomes as named D-Bus errors whose text names neither the
/// cause nor the remedy. `NotAuthorizedCanObtain` means polkit would allow the
/// mount after authentication but no authentication agent answered, which is
/// usual on desktops that do not start a polkit agent (many tiling window
/// managers), or for disks UDisks treats as system disks (`HintSystem`), which
/// need administrator authentication.
fn mount_failure_message(
    error: &zbus::Error,
    device: Option<&str>,
    fstype: Option<&str>,
) -> String {
    let name = match error {
        zbus::Error::MethodError(name, _, _) => name.as_str(),
        _ => "",
    };
    match name.strip_prefix(UDISKS_ERROR) {
        Some("NotAuthorizedCanObtain") => {
            let device = device.unwrap_or("<device>");
            format!(
                "Mounting this drive needs authentication, but no authentication agent answered. \
                 Start your desktop's polkit agent (for example polkit-gnome-authentication-agent-1, \
                 lxpolkit or polkit-kde-authentication-agent-1) and try again, or run \
                 `udisksctl mount -b {device}` in a terminal."
            )
        }
        Some("NotAuthorizedDismissed") => {
            "Mounting was cancelled at the authentication prompt.".into()
        }
        Some("NotAuthorized") => {
            "You are not allowed to mount this drive: the system's polkit policy denied it.".into()
        }
        _ => {
            let raw = format!("Cannot mount removable volume: {error}");
            let driver = fstype.is_some_and(kernel_or_helper_supports);
            wrong_fs_type_hint(fstype, &raw, driver, device).unwrap_or(raw)
        }
    }
}

/// The kernel's catch-all mount(2) failure, which UDisks passes on verbatim.
const WRONG_FS_TYPE: &str = "wrong fs type, bad option, bad superblock";

/// An actionable message for the kernel's catch-all "wrong fs type" failure
/// (#2208), from the volume's filesystem type and whether this system has a
/// driver for it. `None` keeps the raw message: the error is another one, or
/// the filesystem gives no better guess.
///
/// With a driver present, an NTFS volume that still fails is almost always
/// marked dirty by Windows (unsafe removal, Fast Startup, hibernation), which
/// the `ntfs3` driver refuses without `force` (#2085). Reading the dirty flag
/// would need the raw device, which an unprivileged process cannot open.
pub(crate) fn wrong_fs_type_hint(
    fstype: Option<&str>,
    raw: &str,
    driver_available: bool,
    device: Option<&str>,
) -> Option<String> {
    if !raw.contains(WRONG_FS_TYPE) {
        return None;
    }
    let device = device.unwrap_or("<device>");
    match (fstype?, driver_available) {
        ("ntfs", true) => Some(format!(
            "This NTFS drive was not safely removed from Windows, so it is marked dirty and \
             Linux will not mount it. Eject it properly in Windows (or run `chkdsk /f` there), \
             or on Linux run `sudo ntfsfix -d {device}`, then try again."
        )),
        ("ntfs", false) => Some(
            "This drive uses NTFS, which this system cannot mount: install the ntfs-3g package \
             (or load the kernel's ntfs3 driver), then try again."
                .into(),
        ),
        ("exfat", false) => Some(
            "This drive uses exFAT, which this system cannot mount: install the exfatprogs \
             package (or exfat-fuse on older systems), then try again."
                .into(),
        ),
        _ => None,
    }
}

/// Whether the kernel lists a driver for `fstype` or a `mount.<type>` helper
/// is installed. A failed mount has already autoloaded any available module.
fn kernel_or_helper_supports(fstype: &str) -> bool {
    let (kernel, helpers): (&[&str], &[&str]) = match fstype {
        "ntfs" => (
            &["ntfs3", "ntfs"],
            &["mount.ntfs", "mount.ntfs-3g", "mount.ntfs3"],
        ),
        "exfat" => (&["exfat"], &["mount.exfat", "mount.exfat-fuse"]),
        _ => return true,
    };
    let listed = std::fs::read_to_string("/proc/filesystems").is_ok_and(|table| {
        table
            .lines()
            .filter_map(|line| line.split_whitespace().last())
            .any(|name| kernel.contains(&name))
    });
    listed
        || ["/usr/sbin", "/sbin", "/usr/bin", "/bin"]
            .iter()
            .any(|dir| {
                helpers
                    .iter()
                    .any(|helper| Path::new(dir).join(helper).exists())
            })
}

#[cfg(test)]
mod mount_hint_tests {
    use super::wrong_fs_type_hint;

    const RAW: &str = "Cannot mount removable volume: org.freedesktop.UDisks2.Error.Failed: \
        Error mounting /dev/sda1 at /run/media/u/TOURO: wrong fs type, bad option, bad superblock \
        on /dev/sda1, missing codepage or helper program, or other error";

    #[test]
    fn dirty_ntfs_names_the_cause_and_the_fix() {
        let message = wrong_fs_type_hint(Some("ntfs"), RAW, true, Some("/dev/sda1")).unwrap();
        assert!(
            message.contains("not safely removed from Windows"),
            "{message}"
        );
        assert!(message.contains("chkdsk /f"), "{message}");
        assert!(message.contains("sudo ntfsfix -d /dev/sda1"), "{message}");
        assert!(!message.contains("wrong fs type"), "{message}");
    }

    #[test]
    fn missing_driver_names_the_package() {
        let ntfs = wrong_fs_type_hint(Some("ntfs"), RAW, false, Some("/dev/sda1")).unwrap();
        assert!(ntfs.contains("ntfs-3g"), "{ntfs}");
        let exfat = wrong_fs_type_hint(Some("exfat"), RAW, false, Some("/dev/sda1")).unwrap();
        assert!(exfat.contains("exfatprogs"), "{exfat}");
    }

    #[test]
    fn other_filesystems_and_errors_keep_the_raw_message() {
        assert_eq!(wrong_fs_type_hint(Some("ext4"), RAW, true, None), None);
        assert_eq!(wrong_fs_type_hint(Some("exfat"), RAW, true, None), None);
        assert_eq!(wrong_fs_type_hint(None, RAW, true, None), None);
        let other =
            "Cannot mount removable volume: org.freedesktop.UDisks2.Error.Failed: device busy";
        assert_eq!(wrong_fs_type_hint(Some("ntfs"), other, true, None), None);
    }
}

/// The same D-Bus adapter used by mount_drive, with an injectable bus for tests.
async fn mount_with_connection(
    connection: &Connection,
    device_id: &str,
) -> Result<String, AppError> {
    if !device_id.starts_with("/org/freedesktop/UDisks2/block_devices/") {
        return Err(AppError::Other("Invalid removable volume identity".into()));
    }
    // Mount authority always comes from a fresh snapshot, never the cache.
    let available = volumes(&objects(connection).await?);
    let volume = available
        .iter()
        .find(|v| v.drive.device_id.as_deref() == Some(device_id))
        .ok_or_else(|| AppError::Other("Removable volume is no longer available".into()))?;
    if let Some(path) = &volume.drive.path {
        return Ok(path.clone());
    }
    let proxy = zbus::Proxy::new(connection, SERVICE, device_id, FILESYSTEM)
        .await
        .map_err(|e| AppError::Other(format!("Cannot access removable volume: {e}")))?;
    let options: HashMap<&str, zbus::zvariant::Value<'_>> = HashMap::new();
    let result: Result<String, _> =
        tokio::time::timeout(Duration::from_secs(120), proxy.call("Mount", &(options,)))
            .await
            .map_err(|_| {
                AppError::Other(
                    "Mount request timed out; refresh the drives before trying again".into(),
                )
            })?;
    let path = match result {
        Ok(path) => path,
        Err(error) => {
            // Another desktop client may have mounted it since our discovery.
            if let Ok(objects) = objects(connection).await {
                if let Some(path) = volumes(&objects)
                    .into_iter()
                    .filter(|v| v.drive.device_id.as_deref() == Some(device_id))
                    .find_map(|v| v.drive.path)
                {
                    return Ok(path);
                }
            }
            return Err(AppError::Other(mount_failure_message(
                &error,
                volume.source.as_deref(),
                volume.fstype.as_deref(),
            )));
        }
    };
    if !valid_mount_path(&path) {
        return Err(AppError::Other(
            "Storage service returned an invalid mount path".into(),
        ));
    }
    Ok(path)
}

/// Production UDisks2 adapter against an isolated D-Bus daemon (#677, #888).
/// Moved in from Cargo's auto-discovered `tests/linux_removable_volumes.rs`
/// (#926) so it can reach `enumerate_with_monitor`/`mount_with_monitor`/
/// `mount_with_connection` directly instead of through `#[doc(hidden)] pub`
/// seams. Per CLAUDE.md (#677), this still exercises the production adapter,
/// never a fake.
#[cfg(test)]
#[path = "../../test_support/linux_removable_volumes.rs"]
mod tests;
