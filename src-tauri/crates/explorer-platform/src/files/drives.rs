//! Enumerate drives and volumes across platforms.
//!
//! Linux: discovers UDisks volumes and mount-table block devices, plus GVFS and rclone
//! cloud mounts.
//! macOS: scans `/Volumes/`, skipping the root-mapped system volume.
//! Windows: iterates drive letters that exist; volume label + provider + type
//! are read via PowerShell `Win32_LogicalDisk` (no winapi dependency, and unlike
//! `Get-Volume` it includes Google Drive File Stream), and Google Drive / WSL
//! mounts are surfaced as their own `Cloud` kind so the sidebar can group them.

use serde::{Deserialize, Serialize};

use crate::error::AppError;

/// One real filesystem mount reported by Linux's mount table.
///
/// Fields stay decoded so callers can use the mount path as the sidebar route
/// and the device source to determine whether the backing media is removable.
#[cfg(target_os = "linux")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinuxMount {
    pub path: String,
    filesystem: String,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DriveKind {
    Fixed,
    Removable,
    Network,
    /// Cloud / remote mounts (Google Drive, WSL home, …) — grouped separately
    /// in the sidebar with a provider-specific icon.
    Cloud,
    Unknown,
}

/// Which cloud/remote provider a `Cloud` drive belongs to, so the frontend can
/// pick the right icon (Google "G", Tux penguin, …). `None` for ordinary drives.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum CloudProvider {
    GoogleDrive,
    Wsl,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Drive {
    /// Display name. For removable drives this is the volume label when one is
    /// available, falling back to the drive letter / mount name.
    pub name: String,
    /// The mount root, and the only navigable route. `None` only for a
    /// discovered, unmounted Linux volume, which must be mounted first.
    pub path: Option<String>,
    /// UDisks object identity, stable across mount-state changes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_id: Option<String>,
    pub kind: DriveKind,
    /// Secondary/dimmed label — e.g. the drive letter ("E:") when `name` is the
    /// volume label. `None` when there's nothing useful to show.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Set for `Cloud` drives only; tells the frontend which icon to render.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<CloudProvider>,
}

impl Drive {
    #[cfg(not(target_os = "windows"))]
    fn simple(name: String, path: String, kind: DriveKind) -> Self {
        Drive {
            name,
            path: Some(path),
            kind,
            detail: None,
            provider: None,
            device_id: None,
        }
    }
}

/// Every drive and volume on this host. On Linux the mount table is
/// supplemented with UDisks volumes from the cached subscription, when one
/// was registered (`linux_volumes::init_monitor`).
pub async fn list() -> Result<Vec<Drive>, AppError> {
    let drives = crate::executor::spawn_blocking(enumerate_drives).await?;
    #[cfg(target_os = "linux")]
    {
        return Ok(super::linux_volumes::supplement(drives.0, &drives.1).await);
    }
    #[cfg(not(target_os = "linux"))]
    Ok(drives)
}

#[cfg(target_os = "linux")]
fn enumerate_drives() -> (Vec<Drive>, String) {
    let mountinfo = std::fs::read_to_string("/proc/self/mountinfo").ok();

    let cloud_drives = linux_gvfs_google_drives(&linux_gvfs_dir())
        .into_iter()
        .chain(linux_rclone_drives());

    let drives = enumerate_linux_drives(
        mountinfo.as_deref(),
        std::path::Path::new("/sys/block"),
        cloud_drives,
    );
    (drives, mountinfo.unwrap_or_default())
}

/// The shared production enumeration path. The native command supplies the
/// real mount table and sysfs root; tests supply fixtures through the same
/// filtering, classification, de-duplication, and removal behavior.
#[cfg(target_os = "linux")]
fn enumerate_linux_drives(
    mountinfo: Option<&str>,
    sys_block: &std::path::Path,
    cloud_drives: impl IntoIterator<Item = Drive>,
) -> Vec<Drive> {
    let mut seen = std::collections::HashSet::new();
    let mut drives = mountinfo
        .map(|contents| parse_linux_block_mounts(contents, sys_block))
        .unwrap_or_default();
    seen.extend(drives.iter().map(|drive| drive.path.clone()));

    for drive in cloud_drives {
        if seen.insert(drive.path.clone()) {
            drives.push(drive);
        }
    }

    drives
}

/// Turn mountinfo records backed by physical block devices into sidebar drives.
/// This deliberately trusts the kernel mount table rather than a desktop
/// environment's choice of media directory, so it also covers `/mnt` and fstab
/// mounts when the app has no `USER` environment variable.
#[cfg(target_os = "linux")]
fn parse_linux_block_mounts(mountinfo: &str, sys_block: &std::path::Path) -> Vec<Drive> {
    parse_linux_block_mounts_with_labels(
        mountinfo,
        sys_block,
        std::path::Path::new("/dev/disk/by-label"),
    )
}

#[cfg(target_os = "linux")]
pub fn parse_linux_block_mounts_with_labels(
    mountinfo: &str,
    sys_block: &std::path::Path,
    labels: &std::path::Path,
) -> Vec<Drive> {
    parse_linux_mounts(mountinfo)
        .into_iter()
        .filter(|mount| !is_linux_pseudo_filesystem(&mount.filesystem))
        .filter(|mount| !is_linux_system_mount(&mount.path))
        .filter_map(|mount| linux_drive_from_mount(&mount, sys_block, labels))
        .collect()
}

#[cfg(target_os = "linux")]
pub fn parse_linux_mounts(mountinfo: &str) -> Vec<LinuxMount> {
    mountinfo.lines().filter_map(parse_linux_mount).collect()
}

#[cfg(target_os = "linux")]
fn parse_linux_mount(line: &str) -> Option<LinuxMount> {
    let (mount_fields, filesystem_fields) = line.split_once(" - ")?;
    let encoded_path = mount_fields.split_whitespace().nth(4)?;
    let mut filesystem_fields = filesystem_fields.split_whitespace();
    let filesystem = filesystem_fields.next()?;
    let source = filesystem_fields.next()?;

    Some(LinuxMount {
        path: decode_mountinfo_field(encoded_path),
        filesystem: filesystem.to_owned(),
        source: decode_mountinfo_field(source),
    })
}

#[cfg(target_os = "linux")]
fn is_linux_pseudo_filesystem(filesystem: &str) -> bool {
    matches!(
        filesystem,
        "proc"
            | "sysfs"
            | "tmpfs"
            | "devtmpfs"
            | "devpts"
            | "overlay"
            | "squashfs"
            | "securityfs"
            | "cgroup"
            | "cgroup2"
            | "pstore"
            | "tracefs"
            | "debugfs"
            | "configfs"
            | "fusectl"
            | "mqueue"
            | "hugetlbfs"
            | "ramfs"
            | "autofs"
            | "rpc_pipefs"
            | "binfmt_misc"
            | "nsfs"
    )
}

/// These locations are operating-system roots even when they have a real
/// block-device backing (for example, a separately mounted `/boot`, its EFI
/// submount, or `/home`) and must never be offered as sidebar drives.
#[cfg(target_os = "linux")]
pub fn is_linux_system_mount(path: &str) -> bool {
    path == "/boot"
        || path.starts_with("/boot/")
        || matches!(
            path,
            "/" | "/home" | "/usr" | "/var" | "/opt" | "/srv" | "/root"
        )
}

#[cfg(target_os = "linux")]
fn linux_drive_from_mount(
    mount: &LinuxMount,
    sys_block: &std::path::Path,
    labels: &std::path::Path,
) -> Option<Drive> {
    let kind = if is_removable_block_device(&mount.source, sys_block) {
        DriveKind::Removable
    } else if backing_block_device(&mount.source, sys_block).is_some() {
        DriveKind::Fixed
    } else {
        return None;
    };
    let mount_name = std::path::Path::new(&mount.path).file_name()?.to_str()?;
    Some(Drive::simple(
        linux_volume_label(&mount.source, labels).unwrap_or_else(|| mount_name.to_owned()),
        mount.path.clone(),
        kind,
    ))
}

/// Map a partition such as `sdb1` or `mmcblk0p1` to its parent disk, where
/// Linux exposes the actual removable flag under `/sys/block`.
#[cfg(target_os = "linux")]
fn backing_block_device(source: &str, sys_block: &std::path::Path) -> Option<String> {
    let source = std::path::Path::new(source);
    if source.parent()? != std::path::Path::new("/dev") {
        return None;
    }
    let device = source.file_name()?.to_str()?;
    if sys_block.join(device).is_dir() {
        return Some(device.to_owned());
    }
    std::fs::read_dir(sys_block)
        .ok()?
        .flatten()
        .find_map(|entry| {
            entry
                .path()
                .join(device)
                .is_dir()
                .then(|| entry.file_name().display().to_string())
        })
}

#[cfg(target_os = "linux")]
fn is_removable_block_device(source: &str, sys_block: &std::path::Path) -> bool {
    backing_block_device(source, sys_block)
        .and_then(|device| std::fs::read_to_string(sys_block.join(device).join("removable")).ok())
        .is_some_and(|flag| flag.trim() == "1")
}

/// Use udev's label aliases when available, otherwise keep the mount name.
#[cfg(target_os = "linux")]
fn linux_volume_label(source: &str, labels: &std::path::Path) -> Option<String> {
    let source = std::path::Path::new(source);
    let canonical_source = source.canonicalize().unwrap_or_else(|_| source.to_owned());
    std::fs::read_dir(labels).ok()?.flatten().find_map(|entry| {
        let target = std::fs::read_link(entry.path()).ok()?;
        let target = if target.is_absolute() {
            target
        } else {
            labels.join(target)
        };
        let canonical_target = target.canonicalize().unwrap_or(target);
        (canonical_target == canonical_source)
            .then(|| decode_udev_label(&entry.file_name().display().to_string()))
    })
}

/// udev aliases encode UTF-8 bytes as hex. Decode once, never on paths or
/// already-decoded UDisks labels (a literal backslash-x20 is a valid label).
#[cfg(target_os = "linux")]
fn decode_udev_label(label: &str) -> String {
    let bytes = label.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes.get(i..i + 2) == Some(br"\x") {
            if let Some(pair) = bytes.get(i + 2..i + 4) {
                if let (Some(a), Some(b)) = (
                    (pair[0] as char).to_digit(16),
                    (pair[1] as char).to_digit(16),
                ) {
                    decoded.push((a * 16 + b) as u8);
                    i += 4;
                    continue;
                }
            }
        }
        decoded.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

/// GVFS exposes each connected account as a child of its FUSE mount rather
/// than as a separate entry in `/proc/self/mountinfo`. A Google account looks
/// like `google-drive:host=user@example.com` below `$XDG_RUNTIME_DIR/gvfs`.
/// GVfs's FUSE directory, where each user-visible GVfs mount is an entry.
#[cfg(target_os = "linux")]
pub fn linux_gvfs_dir() -> std::path::PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            // SAFETY: geteuid has no preconditions and does not mutate memory.
            let uid = unsafe { libc::geteuid() };
            std::path::PathBuf::from(format!("/run/user/{uid}"))
        })
        .join("gvfs")
}

/// Google Drive accounts GVfs exposes as `google-drive:host=…` entries.
/// Visible to `linux_gvfs_watch`, which re-derives drives from the same
/// directory on every push.
#[cfg(target_os = "linux")]
pub fn linux_gvfs_google_drives(base: &std::path::Path) -> Vec<Drive> {
    let Ok(entries) = std::fs::read_dir(base) else {
        return Vec::new();
    };

    entries
        .flatten()
        .filter_map(|entry| {
            if !entry.file_type().ok()?.is_dir() {
                return None;
            }
            let mount_name = entry.file_name().display().to_string();
            let spec = mount_name.strip_prefix("google-drive:")?;
            let account = spec
                .split(',')
                .find_map(|field| field.strip_prefix("host="))
                .filter(|value| !value.is_empty())
                .map(str::to_owned);

            Some(Drive {
                name: "Google Drive".into(),
                path: Some(crate::wire_path::encode_path(&entry.path()).into_owned()),
                kind: DriveKind::Cloud,
                detail: account,
                provider: Some(CloudProvider::GoogleDrive),
                device_id: None,
            })
        })
        .collect()
}

/// Find rclone FUSE mounts regardless of where the user mounted them. Unlike
/// removable media, rclone mounts commonly live directly under `$HOME`.
#[cfg(target_os = "linux")]
fn linux_rclone_drives() -> Vec<Drive> {
    std::fs::read_to_string("/proc/self/mountinfo")
        .map(|mountinfo| parse_linux_rclone_mounts(&mountinfo))
        .unwrap_or_default()
}

/// Every drive the process mount table alone yields: block-device mounts and
/// rclone/FUSE cloud mounts. UDisks and GVFS directory entries are separate
/// sources. The mount-table watch compares this projection between wakes.
/// Visible to `linux_mount_watch`, which derives it from every mountinfo wake.
#[cfg(target_os = "linux")]
pub fn linux_mount_table_drives(
    mountinfo: &str,
    sys_block: &std::path::Path,
    labels: &std::path::Path,
) -> Vec<Drive> {
    let mut drives = parse_linux_block_mounts_with_labels(mountinfo, sys_block, labels);
    drives.extend(parse_linux_rclone_mounts(mountinfo));
    drives
}

#[cfg(target_os = "linux")]
fn parse_linux_rclone_mounts(mountinfo: &str) -> Vec<Drive> {
    mountinfo
        .lines()
        .filter_map(parse_linux_rclone_mount)
        .collect()
}

#[cfg(target_os = "linux")]
fn parse_linux_rclone_mount(line: &str) -> Option<Drive> {
    let (mount_fields, filesystem_fields) = line.split_once(" - ")?;
    let encoded_path = mount_fields.split_whitespace().nth(4)?;
    let mut filesystem_fields = filesystem_fields.split_whitespace();
    let filesystem = filesystem_fields.next()?;
    let encoded_source = filesystem_fields.next()?;
    if filesystem != "fuse.rclone" {
        return None;
    }

    let path = decode_mountinfo_field(encoded_path);
    let source = decode_mountinfo_field(encoded_source);
    let mount_name = std::path::Path::new(&path)
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .unwrap_or("Cloud");
    let remote_name = source.split(':').next().unwrap_or("");
    let is_google = [remote_name, mount_name]
        .iter()
        .any(|value| looks_like_google_drive(value));

    Some(Drive {
        name: if is_google {
            "Google Drive".into()
        } else {
            mount_name.to_string()
        },
        path: Some(path),
        kind: DriveKind::Cloud,
        // Non-Google rclone mounts already display their mount directory name,
        // so omit the rclone source spec ("host:/home/user", "dropbox") that
        // crowds or repeats it (#2499). Google Drive rewrites the name to
        // "Google Drive", so keep only an account-distinguishing remote name
        // ("work", #2206).
        detail: (is_google && !remote_name.is_empty() && !looks_like_google_drive(remote_name))
            .then(|| remote_name.to_string()),
        provider: is_google.then_some(CloudProvider::GoogleDrive),
        device_id: None,
    })
}

#[cfg(target_os = "linux")]
fn looks_like_google_drive(value: &str) -> bool {
    let normalised = value.to_ascii_lowercase().replace([' ', '-', '_'], "");
    normalised.contains("googledrive") || normalised.contains("gdrive")
}

/// `/proc/*/mountinfo` represents whitespace and backslashes as octal escape
/// sequences. Decode one field without corrupting a literal string such as
/// `\\134040` (an escaped backslash followed by ordinary digits). Only the
/// kernel's four escapes decode to ASCII, so a UTF-8 field stays lossless.
#[cfg(target_os = "linux")]
pub fn decode_mountinfo_field(field: &str) -> String {
    let bytes = field.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;

    while index < bytes.len() {
        let escape = bytes
            .get(index..index + 4)
            .and_then(|sequence| match sequence {
                br"\040" => Some(b' '),
                br"\011" => Some(b'\t'),
                br"\012" => Some(b'\n'),
                br"\134" => Some(b'\\'),
                _ => None,
            });
        if let Some(value) = escape {
            decoded.push(value);
            index += 4;
            continue;
        }
        decoded.push(bytes[index]);
        index += 1;
    }

    String::from_utf8_lossy(&decoded).into_owned()
}

#[cfg(target_os = "macos")]
fn enumerate_drives() -> Vec<Drive> {
    let mut drives = Vec::new();
    let Ok(entries) = std::fs::read_dir("/Volumes") else {
        return drives;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().display().to_string();
        let path = entry.path();
        // On macOS the boot volume appears in /Volumes as a symlink to "/".
        let is_boot = std::fs::read_link(&path)
            .ok()
            .and_then(|p| p.to_str().map(|s| s == "/"))
            .unwrap_or(false);
        let kind = if is_boot {
            DriveKind::Fixed
        } else {
            DriveKind::Removable
        };
        drives.push(Drive::simple(
            name,
            crate::wire_path::encode_path(&path).into_owned(),
            kind,
        ));
    }
    drives
}

#[cfg(target_os = "windows")]
fn enumerate_drives() -> Vec<Drive> {
    let info = windows_volume_info();
    let mut drives = Vec::new();

    for c in b'A'..=b'Z' {
        let letter = c as char;
        let path = format!("{}:\\", letter);
        if !std::path::Path::new(&path).exists() {
            continue;
        }

        let letter_label = format!("{}:", letter);
        let vol = info.get(&letter).cloned().unwrap_or_default();
        let volume_label = (!vol.label.is_empty()).then(|| vol.label.clone());

        // Google Drive (File Stream) mounts as a virtual/network drive. Detect it
        // by its volume label OR its provider name (it may have no label but a
        // Google provider). Surface it in the Cloud section with the Google icon.
        if is_google_drive_label(&vol.label) || is_google_drive_label(&vol.provider) {
            drives.push(Drive {
                name: volume_label
                    .clone()
                    .unwrap_or_else(|| "Google Drive".into()),
                path: Some(path),
                kind: DriveKind::Cloud,
                detail: Some(letter_label),
                provider: Some(CloudProvider::GoogleDrive),
                device_id: None,
            });
            continue;
        }

        let kind = classify_windows_drive(vol.drive_type, &vol.bus_type, letter);

        // Prefer the volume label, keep the letter as the dimmed detail.
        let (name, detail) = match volume_label {
            Some(label) => (label, Some(letter_label)),
            None => (letter_label, None),
        };

        drives.push(Drive {
            name,
            path: Some(path),
            kind,
            detail,
            provider: None,
            device_id: None,
        });
    }

    drives.extend(windows_wsl_drives());
    drives
}

/// Detect a Google Drive volume by its label.
#[cfg(target_os = "windows")]
fn is_google_drive_label(label: &str) -> bool {
    label.to_lowercase().contains("google drive")
}

/// External USB hard drives report `DriveType == 3` (fixed) even though they are
/// ejectable removable media — only flash/SD media report `DriveType == 2`.
/// The backing disk's bus type is what distinguishes them.
#[cfg(target_os = "windows")]
fn is_usb_bus(bus_type: &str) -> bool {
    bus_type.eq_ignore_ascii_case("USB")
}

/// Map a Win32 `DriveType` (plus the backing disk's bus type) to a `DriveKind`.
///
/// USB hard drives enumerate as `DriveType == 3` (local disk), identical to the
/// internal system disk, so classifying by `DriveType` alone files an external
/// USB HDD (e.g. a TOURO) under Fixed. Promote USB-backed fixed disks to
/// Removable. Falls back to C:=fixed / everything-else=unknown when the type is
/// unavailable.
#[cfg(target_os = "windows")]
fn classify_windows_drive(drive_type: u32, bus_type: &str, letter: char) -> DriveKind {
    match drive_type {
        2 => DriveKind::Removable,
        3 if is_usb_bus(bus_type) => DriveKind::Removable,
        3 => DriveKind::Fixed,
        4 => DriveKind::Network,
        _ if letter == 'C' => DriveKind::Fixed,
        _ => DriveKind::Unknown,
    }
}

/// Per-drive volume metadata read from `Win32_LogicalDisk`.
#[cfg(target_os = "windows")]
#[derive(Default, Clone)]
struct WindowsVolInfo {
    /// Volume label (e.g. "Google Drive", "USB Backup"). May be empty.
    label: String,
    /// Network/redirector provider name. Google Drive File Stream surfaces here
    /// (e.g. a Google path) when it mounts as a network/virtual drive.
    provider: String,
    /// Win32 DriveType: 2=removable, 3=local disk, 4=network, 6=RAM.
    drive_type: u32,
    /// Physical bus the backing disk sits on ("USB", "SATA", "NVMe", …). Empty
    /// when unknown or for virtual/network volumes with no backing partition.
    /// Used to promote USB hard drives (which report `DriveType == 3`) to
    /// Removable.
    bus_type: String,
}

/// Read drive-letter → volume metadata via PowerShell `Win32_LogicalDisk`.
///
/// We use `Win32_LogicalDisk` (not `Get-Volume`) deliberately: Google Drive
/// File Stream and other virtual/network drives are **absent from
/// `Get-Volume`** but present here, complete with `VolumeName`/`ProviderName`.
/// That's what previously left Google Drive showing as a bare "G:". No winapi
/// dependency — PowerShell ships with every supported Windows; failures yield an
/// empty map and we fall back to drive letters.
#[cfg(target_os = "windows")]
fn windows_volume_info() -> std::collections::HashMap<char, WindowsVolInfo> {
    use crate::process_ext::NoConsole;
    use std::collections::HashMap;
    use std::process::Command;

    let mut map = HashMap::new();

    // Build a drive-letter → bus-type map from the Storage cmdlets (Get-Partition
    // / Get-Disk) so external USB hard drives — which report DriveType 3 (fixed)
    // — can be told apart from internal disks. Virtual/network volumes have no
    // backing partition and simply get an empty bus type. `|` separator avoids
    // the comma-in-label ambiguity of CSV.
    let script = "$bus = @{}; \
         Get-Partition | Where-Object DriveLetter | ForEach-Object { \
             try { $bus[\"$($_.DriveLetter):\"] = (Get-Disk -Number $_.DiskNumber).BusType } catch {} }; \
         Get-CimInstance Win32_LogicalDisk | ForEach-Object { \
             \"$($_.DeviceID)|$($_.VolumeName)|$($_.ProviderName)|$($_.DriveType)|$($bus[$_.DeviceID])\" }";

    let output = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .no_console()
        .output();

    let Ok(output) = output else {
        return map;
    };
    if !output.status.success() {
        return map;
    }

    let text = String::from_utf8_lossy(&output.stdout);
    for line in text.lines() {
        // Lines look like: "G:|Google Drive||3|USB" (bus type may be empty).
        let fields: Vec<&str> = line.trim().split('|').collect();
        if fields.len() < 4 {
            continue;
        }
        let Some(letter) = fields[0].chars().next() else {
            continue;
        };
        map.insert(
            letter.to_ascii_uppercase(),
            WindowsVolInfo {
                label: fields[1].trim().to_string(),
                provider: fields[2].trim().to_string(),
                drive_type: fields[3].trim().parse().unwrap_or(0),
                bus_type: fields
                    .get(4)
                    .map(|s| s.trim().to_string())
                    .unwrap_or_default(),
            },
        );
    }

    map
}

/// Enumerate installed WSL distros and expose each one's home directory via its
/// `\\wsl$\<distro>` UNC path as a `Cloud` drive. Uses `wsl -l -q`; on hosts
/// without WSL this returns empty.
#[cfg(target_os = "windows")]
fn windows_wsl_drives() -> Vec<Drive> {
    use crate::process_ext::NoConsole;
    use std::process::Command;

    let mut drives = Vec::new();

    let output = Command::new("wsl").args(["-l", "-q"]).no_console().output();
    let Ok(output) = output else {
        return drives;
    };
    if !output.status.success() {
        return drives;
    }

    // `wsl -l -q` emits UTF-16LE. Decode lossily into UTF-8.
    let bytes = output.stdout;
    let text: String = if bytes.len() >= 2 && bytes.len() % 2 == 0 {
        let utf16: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .copied()
            .map(u16::from_le_bytes)
            .collect();
        String::from_utf16_lossy(&utf16)
    } else {
        String::from_utf8_lossy(&bytes).to_string()
    };

    for raw in text.lines() {
        // Strip BOM / NUL / whitespace that the UTF-16 decode can leave behind.
        let distro = raw
            .trim()
            .trim_matches(|c: char| c == '\u{feff}' || c == '\0');
        if distro.is_empty() {
            continue;
        }
        let path = format!("\\\\wsl$\\{}\\home", distro);
        drives.push(Drive {
            name: distro.to_string(),
            path: Some(path),
            kind: DriveKind::Cloud,
            detail: Some("WSL".into()),
            provider: Some(CloudProvider::Wsl),
            device_id: None,
        });
    }

    drives
}

#[cfg(all(test, target_os = "windows"))]
mod tests {
    use super::*;

    #[test]
    fn usb_hard_drive_reporting_fixed_is_removable() {
        // External USB HDD (e.g. TOURO): DriveType 3 but on the USB bus.
        assert!(matches!(
            classify_windows_drive(3, "USB", 'E'),
            DriveKind::Removable
        ));
    }

    #[test]
    fn internal_disk_stays_fixed() {
        assert!(matches!(
            classify_windows_drive(3, "SATA", 'D'),
            DriveKind::Fixed
        ));
        assert!(matches!(
            classify_windows_drive(3, "NVMe", 'C'),
            DriveKind::Fixed
        ));
    }

    #[test]
    fn flash_media_is_removable_regardless_of_bus() {
        assert!(matches!(
            classify_windows_drive(2, "", 'F'),
            DriveKind::Removable
        ));
    }

    #[test]
    fn network_and_unknown_are_unaffected_by_bus() {
        assert!(matches!(
            classify_windows_drive(4, "USB", 'Z'),
            DriveKind::Network
        ));
        // No bus info, non-C letter, unknown type → Unknown.
        assert!(matches!(
            classify_windows_drive(0, "", 'X'),
            DriveKind::Unknown
        ));
        // No bus info on C: still falls back to Fixed.
        assert!(matches!(
            classify_windows_drive(0, "", 'C'),
            DriveKind::Fixed
        ));
    }

    #[test]
    fn bus_type_match_is_case_insensitive() {
        assert!(is_usb_bus("usb"));
        assert!(is_usb_bus("USB"));
        assert!(!is_usb_bus("SATA"));
    }
}

#[cfg(all(test, target_os = "linux"))]
mod linux_tests {
    use super::*;

    #[test]
    fn exposes_removable_mounts_from_any_mount_path_without_user_environment() {
        let sys_block = tempfile::tempdir().expect("temporary sysfs block directory");
        let disk = sys_block.path().join("tauriusb546");
        std::fs::create_dir_all(disk.join("tauriusb546p1")).expect("partition directory");
        std::fs::write(disk.join("removable"), "1\n").expect("removable flag");

        let drives = parse_linux_block_mounts(
            "42 35 8:17 / /mnt/USB\\040BACKUP rw,relatime - ext4 /dev/tauriusb546p1 rw\n",
            sys_block.path(),
        );

        assert_eq!(drives.len(), 1);
        assert_eq!(drives[0].name, "USB BACKUP");
        assert_eq!(drives[0].path.as_deref(), Some("/mnt/USB BACKUP"));
        assert!(matches!(drives[0].kind, DriveKind::Removable));
    }

    #[test]
    fn filters_pseudo_filesystems_and_malformed_mountinfo() {
        let sys_block = tempfile::tempdir().expect("temporary sysfs block directory");
        let mountinfo = concat!(
            "malformed mountinfo line\n",
            "1 0 0:1 / /proc rw - proc proc rw\n",
            "2 0 0:2 / /sys rw - sysfs sysfs rw\n",
            "3 0 0:3 / /run rw - tmpfs tmpfs rw\n",
            "4 0 0:4 / /sys/fs/cgroup rw - cgroup2 cgroup rw\n",
            "5 0 0:5 / /dev/pts rw - devpts devpts rw\n",
            "6 0 0:6 / / rw - overlay overlay rw\n",
            "7 0 7:0 / /snap/example rw - squashfs /dev/loop0 rw\n",
        );

        assert!(parse_linux_block_mounts(mountinfo, sys_block.path()).is_empty());
    }

    #[test]
    fn resolves_partition_to_its_backing_disk_removable_flag() {
        let sys_block = tempfile::tempdir().expect("temporary sysfs block directory");
        let disk = sys_block.path().join("taurimmedia546");
        std::fs::create_dir_all(disk.join("taurimmedia546p1")).expect("partition directory");
        std::fs::write(disk.join("removable"), "1").expect("removable flag");

        assert_eq!(
            backing_block_device("/dev/taurimmedia546p1", sys_block.path()).as_deref(),
            Some("taurimmedia546")
        );
        assert!(is_removable_block_device(
            "/dev/taurimmedia546p1",
            sys_block.path()
        ));
    }

    #[test]
    fn keeps_non_removable_block_mounts_out_of_the_removable_sidebar_group() {
        let sys_block = tempfile::tempdir().expect("temporary sysfs block directory");
        let disk = sys_block.path().join("taurifixed546");
        std::fs::create_dir_all(disk.join("taurifixed546p1")).expect("partition directory");
        std::fs::write(disk.join("removable"), "0").expect("fixed flag");

        let drives = parse_linux_block_mounts(
            "42 35 259:1 / /mnt/data rw,relatime - ext4 /dev/taurifixed546p1 rw\n",
            sys_block.path(),
        );

        assert!(matches!(drives[0].kind, DriveKind::Fixed));
    }

    #[test]
    fn gvfs_derivation_ignores_other_backends_and_plain_files() {
        let gvfs = tempfile::tempdir().unwrap();
        std::fs::create_dir(
            gvfs.path()
                .join("archive:host=file%253A%252F%252F%252Fa.zip"),
        )
        .unwrap();
        std::fs::create_dir(gvfs.path().join("sftp:host=example.com")).unwrap();
        std::fs::write(gvfs.path().join("google-drive:host=file@example.com"), "").unwrap();
        assert!(linux_gvfs_google_drives(gvfs.path()).is_empty());
        assert!(linux_gvfs_google_drives(&gvfs.path().join("missing")).is_empty());
        std::fs::create_dir(
            gvfs.path()
                .join("google-drive:host=user@example.com,user=user"),
        )
        .unwrap();
        let drives = linux_gvfs_google_drives(gvfs.path());
        assert_eq!(drives.len(), 1);
        assert_eq!(drives[0].detail.as_deref(), Some("user@example.com"));
    }

    #[test]
    fn discovers_gvfs_google_account_with_account_detail() {
        let gvfs = tempfile::tempdir().expect("temporary GVFS directory");
        let mount = gvfs.path().join("google-drive:host=user@example.com");
        std::fs::create_dir(&mount).expect("mock Google Drive mount");

        let drives = linux_gvfs_google_drives(gvfs.path());

        assert_eq!(drives.len(), 1);
        assert_eq!(drives[0].name, "Google Drive");
        assert_eq!(drives[0].path.as_deref(), Some(&*mount.to_string_lossy()));
        assert_eq!(drives[0].detail.as_deref(), Some("user@example.com"));
        assert_eq!(drives[0].provider, Some(CloudProvider::GoogleDrive));
    }

    #[test]
    fn parses_google_drive_rclone_mount() {
        let mountinfo =
            "123 45 0:99 / /home/user/GDrive rw,nosuid,nodev - fuse.rclone gdrive: rw,user_id=1000";

        let drives = parse_linux_rclone_mounts(mountinfo);

        assert_eq!(drives.len(), 1);
        assert_eq!(drives[0].name, "Google Drive");
        assert_eq!(drives[0].path.as_deref(), Some("/home/user/GDrive"));
        assert_eq!(
            drives[0].detail, None,
            "#2206: \"gdrive\" only repeats the name"
        );
        assert_eq!(drives[0].provider, Some(CloudProvider::GoogleDrive));
        assert!(matches!(drives[0].kind, DriveKind::Cloud));
    }

    #[test]
    fn google_drive_rclone_mount_keeps_an_account_distinguishing_remote_name() {
        let mountinfo =
            "123 45 0:99 / /home/user/GoogleDrive rw,nosuid,nodev - fuse.rclone work: rw,user_id=1000";

        let drives = parse_linux_rclone_mounts(mountinfo);

        assert_eq!(drives[0].name, "Google Drive");
        assert_eq!(drives[0].detail.as_deref(), Some("work"));
    }

    #[test]
    fn google_drive_rclone_mount_strips_remote_subpath_from_detail() {
        let mountinfo = concat!(
            "123 45 0:99 / /home/user/GoogleDrive rw,nosuid,nodev - fuse.rclone work:/Shared rw,user_id=1000\n",
            "124 45 0:100 / /home/user/GDrive rw,nosuid,nodev - fuse.rclone gdrive:/Photos rw,user_id=1000\n",
        );

        let drives = parse_linux_rclone_mounts(mountinfo);

        assert_eq!(drives.len(), 2);
        assert_eq!(drives[0].name, "Google Drive");
        assert_eq!(drives[0].detail.as_deref(), Some("work"));
        assert_eq!(drives[1].name, "Google Drive");
        assert_eq!(drives[1].detail, None);
    }

    #[test]
    fn non_google_rclone_mount_omits_remote_source_spec_detail() {
        let mountinfo = "1364 69 0:70 / /home/user/Host rw,nosuid,nodev - fuse.rclone host:/home/user rw,user_id=1000";

        let drives = parse_linux_rclone_mounts(mountinfo);

        assert_eq!(drives.len(), 1);
        assert_eq!(drives[0].name, "Host");
        assert_eq!(drives[0].path.as_deref(), Some("/home/user/Host"));
        assert_eq!(
            drives[0].detail, None,
            "#2499: remote source spec must not appear beside the mount name"
        );
        assert_eq!(drives[0].provider, None);
        assert!(matches!(drives[0].kind, DriveKind::Cloud));
    }

    #[test]
    fn sidebar_recording_matches_production_discovery_serialization() {
        // Shared with renderer startup/refresh acceptance tests. Derive the
        // recording through the production parser and actual IPC serializer.
        let input = include_str!("../../../../../tests/fixtures/sidebar-cloud-mounts.mountinfo");
        let recorded: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../../tests/fixtures/sidebar-cloud-mounts.json"
        ))
        .unwrap();
        let discovered = parse_linux_rclone_mounts(input);
        assert_eq!(serde_json::to_value(discovered).unwrap(), recorded);
    }

    #[test]
    fn parses_non_google_rclone_mount_as_generic_cloud_storage() {
        let mountinfo = "123 45 0:99 / /home/user/Dropbox rw - fuse.rclone dropbox: rw";

        let drives = parse_linux_rclone_mounts(mountinfo);

        assert_eq!(drives.len(), 1);
        assert_eq!(drives[0].name, "Dropbox");
        assert_eq!(drives[0].detail, None);
        assert_eq!(drives[0].provider, None);
    }

    #[test]
    fn decodes_escaped_mount_path_and_ignores_unrelated_or_malformed_lines() {
        let mountinfo = concat!(
            "broken\n",
            "123 45 0:99 / /home/user/Google\\040Drive rw - fuse.rclone remote: rw\n",
            "124 45 8:1 / /mnt/disk rw - ext4 /dev/sda1 rw\n",
        );

        let drives = parse_linux_rclone_mounts(mountinfo);

        assert_eq!(drives.len(), 1);
        assert_eq!(drives[0].path.as_deref(), Some("/home/user/Google Drive"));
        assert_eq!(drives[0].provider, Some(CloudProvider::GoogleDrive));
    }

    #[test]
    fn decodes_mountinfo_backslash_without_reinterpreting_following_digits() {
        assert_eq!(decode_mountinfo_field(r"/mnt/a\134040b"), r"/mnt/a\040b");
    }

    #[test]
    fn leaves_unknown_mountinfo_escape_literal_instead_of_panicking() {
        assert_eq!(decode_mountinfo_field(r"/mnt/a\777b"), r"/mnt/a\777b");
    }
}

/// Moved from Cargo's auto-discovered `tests/linux_drives_mounts.rs` (#926) so
/// it can exercise `enumerate_linux_drives` directly instead of through a
/// `#[doc(hidden)] pub` seam.
#[cfg(all(test, target_os = "linux"))]
#[path = "../../test_support/linux_drives_mounts.rs"]
mod linux_drives_mounts_tests;

/// Whether drive changes are pushed as `drives-changed` events right now. The
/// frontend polls `list_drives` only as a slow backstop while this is true.
/// Only Linux has a push source (the UDisks2 subscription); elsewhere, and on
/// Linux without a system bus or UDisks, discovery relies on polling.
pub fn updates_live() -> bool {
    #[cfg(target_os = "linux")]
    {
        super::linux_volumes::updates_live()
    }
    #[cfg(not(target_os = "linux"))]
    false
}

/// Mount one discovered, unmounted volume by its UDisks object identity
/// (ADR 0025), returning its mount path.
pub async fn mount(device_id: String) -> Result<String, AppError> {
    #[cfg(target_os = "linux")]
    {
        return super::linux_volumes::mount(&device_id).await;
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = device_id;
        Err(AppError::Other(
            "Volume mounting is only available on Linux".into(),
        ))
    }
}
