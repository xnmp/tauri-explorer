//! Validated immutable plugin payloads. Installation never evaluates plugin code.
use crate::error::AppError;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    fs::{self, File},
    io::{Read, Write},
    path::{Component, Path, PathBuf},
};

/// SDK versions this host can run. SDK 2 adds file views, Preview-info
/// sections and Preview targets; SDK 3 adds services and durable AI
/// operations; SDK 4 adds host-rendered declarative UI (`uiProtocol` +
/// `contributes`) with optional Svelte frontends for dual-mode packages.
pub(super) const SDK_VERSIONS: std::ops::RangeInclusive<u32> = 1..=4;
pub(super) const SVELTE_VERSION: &str = "5.56.3";
pub(super) const MAX_ARCHIVE: u64 = 256 * 1024 * 1024;
const MAX_PAYLOAD: u64 = 512 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Manifest {
    pub format_version: u32,
    pub id: String,
    pub name: String,
    pub description: String,
    pub version: String,
    pub sdk_version: u32,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub svelte_version: String,
    pub target: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub frontend: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub styles: String,
    pub backend: String,
    pub contributions: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ui_protocol: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contributes: Option<super::ui_protocol::Contributes>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub services: Vec<ServiceExport>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub service_dependencies: Vec<ServiceDependency>,
    #[serde(default)]
    pub provenance: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry_lineage: Option<EntryLineageDeclaration>,
    #[serde(default)]
    pub initial_data_files: Vec<String>,
    #[serde(default)]
    pub state_files: Vec<String>,
    pub files: BTreeMap<String, Payload>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ServiceExport {
    pub id: String,
    pub major: u32,
    pub methods: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ServiceDependency {
    pub package_id: String,
    pub service_id: String,
    pub major: u32,
    #[serde(default)]
    pub optional: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EntryLineageDeclaration {
    pub id: String,
    pub title: String,
    pub method: String,
}

pub(super) fn rpc_method(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 100
        && value
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_alphabetic())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
}

pub(super) fn service_identifier(value: &str) -> bool {
    identifier(value) && !value.contains('.') && value.len() <= 64
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Payload {
    size: u64,
    sha256: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Installed {
    pub manifest: Manifest,
    #[serde(default = "enabled_by_default")]
    pub enabled: bool,
    pub digest: String,
}

fn enabled_by_default() -> bool {
    true
}

fn invalid(message: impl Into<String>) -> AppError {
    AppError::Other(message.into())
}

pub(super) fn open_regular(path: &Path) -> std::io::Result<File> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "Plugin data must be a regular file",
        ));
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "Plugin data must be a regular file",
        ));
    }
    Ok(file)
}

fn read_regular(path: &Path, limit: u64) -> std::io::Result<Vec<u8>> {
    let file = open_regular(path)?;
    if file.metadata()?.len() > limit {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "Plugin data exceeds its size limit",
        ));
    }
    let mut bytes = vec![];
    file.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "Plugin data exceeds its size limit",
        ));
    }
    Ok(bytes)
}
pub(super) fn identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 100
        && value.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'.' | b'-')
        })
        && value
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_lowercase())
}
fn portable_path(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 200
        && !value.contains(['\\', ':', '\0'])
        && !value.starts_with('/')
        && value
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
        && Path::new(value)
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
}
fn target() -> String {
    let arch = std::env::consts::ARCH;
    let suffix = match std::env::consts::OS {
        "linux" => "unknown-linux-gnu",
        "macos" => "apple-darwin",
        "windows" => "pc-windows-msvc",
        other => other,
    };
    format!("{arch}-{suffix}")
}

impl Manifest {
    pub(super) fn validate(&self) -> Result<(), AppError> {
        let has_web_frontend = !self.frontend.is_empty() || !self.styles.is_empty();
        if self.format_version != 1
            || !SDK_VERSIONS.contains(&self.sdk_version)
            || ((self.sdk_version < 4 || has_web_frontend) && self.svelte_version != SVELTE_VERSION)
        {
            return Err(invalid("Incompatible plugin SDK or Svelte runtime"));
        }
        if self.sdk_version >= 4 {
            if let Some(proto) = self.ui_protocol {
                if !super::ui_protocol::supports_ui_protocol(proto) {
                    return Err(invalid("Incompatible plugin UI protocol version"));
                }
            }
            if !has_web_frontend && self.ui_protocol.is_none() {
                return Err(invalid(
                    "SDK 4 plugin must declare a web frontend or uiProtocol",
                ));
            }
        } else if self.ui_protocol.is_some() || self.contributes.is_some() {
            return Err(invalid("uiProtocol and contributes require SDK 4"));
        }
        if self.target != target() {
            return Err(invalid(format!(
                "Plugin targets {}; this host requires {}",
                self.target,
                target()
            )));
        }
        if !identifier(&self.id)
            || self.name.is_empty()
            || self.name.len() > 200
            || self.description.len() > 2000
        {
            return Err(invalid("Invalid plugin identity"));
        }
        if self.version.len() > 40
            || self.version.split('.').count() != 3
            || !self
                .version
                .split('.')
                .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
        {
            return Err(invalid("Invalid plugin version"));
        }
        if has_web_frontend || self.sdk_version < 4 {
            let entries = [&self.frontend, &self.styles, &self.backend];
            if self.files.len() != 3
                || !self.frontend.ends_with(".js")
                || !self.styles.ends_with(".css")
                || entries.iter().collect::<HashSet<_>>().len() != 3
                || entries.iter().any(|path| !self.files.contains_key(*path))
            {
                return Err(invalid(
                    "Plugin must declare its frontend, styles and native backend",
                ));
            }
        } else if self.files.len() != 1 || !self.files.contains_key(&self.backend) {
            return Err(invalid("Native-UI plugin must declare its backend payload"));
        }
        let mut total = 0u64;
        for (name, file) in &self.files {
            if !portable_path(name)
                || file.size == 0
                || file.sha256.len() != 64
                || !file.sha256.bytes().all(|byte| byte.is_ascii_hexdigit())
            {
                return Err(invalid("Invalid plugin payload declaration"));
            }
            total = total
                .checked_add(file.size)
                .ok_or_else(|| invalid("Plugin size overflow"))?;
            if total > MAX_PAYLOAD
                || (name == &self.frontend || name == &self.styles) && file.size > 5 * 1024 * 1024
            {
                return Err(invalid("Plugin payload exceeds size limits"));
            }
        }
        if self.contributions.is_empty()
            || self.contributions.len() > 16
            || self.contributions.iter().any(|id| !identifier(id))
            || self.contributions.iter().collect::<HashSet<_>>().len() != self.contributions.len()
        {
            return Err(invalid("Invalid plugin contributions"));
        }
        super::service_graph::validate_declarations(self)?;
        if let Some(contributes) = &self.contributes {
            let Some(protocol) = self.ui_protocol else {
                return Err(invalid("Plugin contributes requires uiProtocol"));
            };
            if contributes.startup_method.is_some() && protocol < 4 {
                return Err(invalid("startupMethod requires uiProtocol 4"));
            }
            let by_type =
                !contributes.detail_columns.is_empty() || !contributes.file_icons.is_empty();
            if by_type && protocol < 5 {
                return Err(invalid("detailColumns and fileIcons require uiProtocol 5"));
            }
            let mut columns = contributes.detail_columns.iter();
            if protocol < 6 && columns.any(|c| c.sortable || c.supplies_length) {
                return Err(invalid("sortable and suppliesLength require uiProtocol 6"));
            }
            contributes.validate()?;
        }
        if let Some(lineage) = &self.entry_lineage {
            let owned = self.contributions.iter().any(|id| {
                lineage.id == *id
                    || lineage
                        .id
                        .strip_prefix(id.as_str())
                        .is_some_and(|rest| rest.starts_with('.'))
            });
            if !identifier(&lineage.id)
                || lineage.title.trim().is_empty()
                || lineage.title.len() > 100
                || !rpc_method(&lineage.method)
                || !owned
            {
                return Err(invalid("Invalid entry lineage declaration"));
            }
        }
        if self.state_files.len() > 16
            || self
                .state_files
                .iter()
                .any(|file| !portable_path(file) || file.len() > 180 || file.contains('/'))
            || self.initial_data_files.len() > 16
            || self
                .initial_data_files
                .iter()
                .any(|file| !portable_path(file) || file.contains('/'))
        {
            return Err(invalid("Invalid initial plugin data files"));
        }
        Ok(())
    }
}

pub(super) fn list(root: &Path) -> Result<Vec<Installed>, AppError> {
    match read_regular(&root.join("installed.json"), 1024 * 1024) {
        Ok(bytes) if bytes.len() <= 1024 * 1024 => {
            let entries: Vec<Installed> = serde_json::from_slice(&bytes)
                .map_err(|error| invalid(format!("Invalid installed plugin index: {error}")))?;
            validate_index(&entries)?;
            Ok(entries)
        }
        Ok(_) => Err(invalid("Installed plugin index exceeds size limit")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(vec![]),
        Err(error) => Err(error.into()),
    }
}

pub(super) fn validate_index(entries: &[Installed]) -> Result<(), AppError> {
    if entries.len() > 64
        || entries
            .iter()
            .map(|entry| &entry.manifest.id)
            .collect::<HashSet<_>>()
            .len()
            != entries.len()
        || entries.iter().any(|entry| {
            !identifier(&entry.manifest.id)
                || entry.digest.len() != 64
                || !entry.digest.bytes().all(|byte| byte.is_ascii_hexdigit())
                || entry.manifest.files.keys().any(|name| !portable_path(name))
        })
    {
        return Err(invalid("Invalid installed plugin index"));
    }
    Ok(())
}
pub(super) fn write_index(root: &Path, index: &[Installed]) -> Result<(), AppError> {
    validate_index(index)?;
    let bytes = serde_json::to_vec(index).map_err(|error| invalid(error.to_string()))?;
    if bytes.len() > 1024 * 1024 {
        return Err(invalid("Installed plugin index exceeds size limit"));
    }
    let mut stage = tempfile::NamedTempFile::new_in(root)?;
    #[cfg(test)]
    let oracle = super::lifecycle::test_fs_at(root);
    #[cfg(test)]
    if let Some(oracle) = &oracle {
        oracle.created(stage.path());
    }
    stage.write_all(&bytes)?;
    stage.flush()?;
    stage.as_file().sync_all()?;
    #[cfg(test)]
    if let Some(oracle) = &oracle {
        oracle.file_synced(stage.path());
        oracle.before_rename(stage.path(), &root.join("installed.json"));
    }
    stage
        .persist(root.join("installed.json"))
        .map_err(|error| AppError::from(error.error))?;
    #[cfg(test)]
    if let Some(oracle) = &oracle {
        oracle.sync_lifecycle(root)?;
        return Ok(());
    }
    crate::durable_dir::sync(root)?;
    Ok(())
}

pub(super) fn payload_path(root: &Path, installed: &Installed) -> PathBuf {
    root.join("payloads").join(&installed.digest)
}

pub(super) fn backend_path(root: &Path, installed: &Installed) -> Result<PathBuf, AppError> {
    installed.manifest.validate()?;
    let base = fs::canonicalize(payload_path(root, installed))?;
    let binary = fs::canonicalize(base.join(&installed.manifest.backend))?;
    if !binary.starts_with(&base) {
        return Err(invalid("Plugin backend escapes its payload"));
    }
    let declared = &installed.manifest.files[&installed.manifest.backend];
    let mut file = open_regular(&binary)?.take(declared.size + 1);
    if file.get_ref().metadata()?.len() != declared.size {
        return Err(invalid("Installed backend changed"));
    }
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    if hex::encode(hasher.finalize()) != declared.sha256 {
        return Err(invalid("Installed backend changed"));
    }
    Ok(binary)
}

pub(super) fn prepare(root: &Path, archive: &Path) -> Result<Installed, AppError> {
    if !archive.is_absolute() {
        return Err(invalid("Plugin archive path must be absolute"));
    }
    let bytes = read_regular(archive, MAX_ARCHIVE)?;
    let digest = hex::encode(Sha256::digest(&bytes));
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes))
        .map_err(|error| invalid(format!("Invalid plugin archive: {error}")))?;
    let manifest: Manifest = {
        let mut entry = zip
            .by_name("manifest.json")
            .map_err(|_| invalid("Plugin manifest is missing"))?;
        let mut content = vec![];
        (&mut entry).take(64 * 1024 + 1).read_to_end(&mut content)?;
        if content.len() > 64 * 1024 {
            return Err(invalid("Plugin manifest exceeds size limit"));
        }
        serde_json::from_slice(&content)
            .map_err(|error| invalid(format!("Invalid plugin manifest: {error}")))?
    };
    manifest.validate()?;
    if zip.len() != manifest.files.len() + 1 {
        return Err(invalid("Plugin archive contains undeclared entries"));
    }
    fs::create_dir_all(root.join("payloads"))?;
    let staging = tempfile::Builder::new()
        .prefix(".install-")
        .tempdir_in(root.join("payloads"))?;
    let mut names = HashSet::new();
    for index in 0..zip.len() {
        let mut entry = zip
            .by_index(index)
            .map_err(|error| invalid(error.to_string()))?;
        let name = entry
            .name()
            .map_err(|error| invalid(error.to_string()))?
            .into_owned();
        if !names.insert(name.clone())
            || !portable_path(&name)
            || entry.is_dir()
            || entry
                .unix_mode()
                .is_some_and(|mode| mode & 0o170000 != 0 && mode & 0o170000 != 0o100000)
        {
            return Err(invalid(
                "Plugin archive contains duplicate, special or unsafe entries",
            ));
        }
        if name == "manifest.json" {
            continue;
        }
        let declared = manifest
            .files
            .get(&name)
            .ok_or_else(|| invalid("Plugin archive contains an undeclared file"))?;
        if entry.size() != declared.size {
            return Err(invalid("Plugin payload size differs from its manifest"));
        }
        let path = staging.path().join(&name);
        fs::create_dir_all(
            path.parent()
                .ok_or_else(|| invalid("Invalid payload path"))?,
        )?;
        let mut output = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&path)?;
        let mut hasher = Sha256::new();
        let mut total = 0u64;
        let mut buffer = [0u8; 64 * 1024];
        loop {
            let count = entry.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            total = total
                .checked_add(count as u64)
                .ok_or_else(|| invalid("Payload size overflow"))?;
            if total > declared.size {
                return Err(invalid("Plugin payload exceeds declared size"));
            }
            hasher.update(&buffer[..count]);
            output.write_all(&buffer[..count])?;
        }
        if total != declared.size || hex::encode(hasher.finalize()) != declared.sha256 {
            return Err(invalid("Plugin payload digest differs from its manifest"));
        }
        output.sync_all()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(
                &path,
                fs::Permissions::from_mode(if name == manifest.backend {
                    0o700
                } else {
                    0o600
                }),
            )?;
        }
    }
    let installed = Installed {
        manifest,
        digest,
        enabled: true,
    };
    let destination = payload_path(root, &installed);
    if !destination.exists() {
        fs::rename(staging.path(), &destination)?;
    }
    Ok(installed)
}

pub(super) fn planned_index(
    previous: &[Installed],
    mut installed: Installed,
) -> Result<(Vec<Installed>, Installed), AppError> {
    let mut index = previous.to_vec();
    if let Some(previous) = index
        .iter()
        .find(|previous| previous.manifest.id == installed.manifest.id)
    {
        installed.enabled = previous.enabled;
    }
    if index.iter().any(|previous| {
        previous.manifest.id != installed.manifest.id
            && (previous.manifest.provenance && installed.manifest.provenance
                || previous
                    .manifest
                    .contributions
                    .iter()
                    .any(|id| installed.manifest.contributions.contains(id)))
    }) {
        return Err(invalid(
            "Plugin contribution or provenance provider is already installed",
        ));
    }
    index.retain(|previous| previous.manifest.id != installed.manifest.id);
    index.push(installed.clone());
    validate_index(&index)?;
    super::service_graph::validate_enabled(&index)?;
    if serde_json::to_vec(&index)
        .map_err(|error| invalid(error.to_string()))?
        .len()
        > 1024 * 1024
    {
        return Err(invalid("Installed plugin index exceeds size limit"));
    }
    Ok((index, installed))
}

#[cfg(test)]
pub(super) fn publish(root: &Path, installed: Installed) -> Result<Installed, AppError> {
    let (index, installed) = planned_index(&list(root)?, installed)?;
    write_index(root, &index)?;
    Ok(installed)
}

pub(super) fn frontend_asset(root: &Path, path: &str) -> Result<(Vec<u8>, &'static str), AppError> {
    let segments: Vec<_> = path.trim_start_matches('/').split('/').collect();
    if segments.len() < 3 {
        return Err(invalid("Invalid plugin asset path"));
    }
    let installed = list(root)?
        .into_iter()
        .find(|entry| entry.manifest.id == segments[0] && entry.digest == segments[1])
        .ok_or_else(|| invalid("Plugin asset is not installed"))?;
    let relative = segments[2..].join("/");
    let mime = if relative == installed.manifest.frontend {
        "text/javascript"
    } else if relative == installed.manifest.styles {
        "text/css"
    } else {
        return Err(invalid("Plugin asset is not public"));
    };
    let base = fs::canonicalize(payload_path(root, &installed))?;
    let asset = fs::canonicalize(base.join(&relative))?;
    if !asset.starts_with(&base) {
        return Err(invalid("Plugin asset escapes payload"));
    }
    let declaration = &installed.manifest.files[&relative];
    let bytes = read_regular(&asset, declaration.size.min(5 * 1024 * 1024))?;
    if bytes.len() as u64 != declaration.size
        || hex::encode(Sha256::digest(&bytes)) != declaration.sha256
    {
        return Err(invalid("Installed plugin asset changed"));
    }
    Ok((bytes, mime))
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    fn archive(directory: &Path, mutate: impl FnOnce(&mut Manifest)) -> PathBuf {
        archive_named(directory, "fixture.teplugin", mutate)
    }
    /// A valid package archive for this host target; `mutate` edits its manifest.
    pub(in super::super) fn archive_named(
        directory: &Path,
        file_name: &str,
        mutate: impl FnOnce(&mut Manifest),
    ) -> PathBuf {
        let contents = [
            ("frontend/index.js", b"export const plugins=[];".as_slice()),
            ("frontend/index.css", b"body{}".as_slice()),
            ("backend/worker", b"native fixture".as_slice()),
        ];
        let mut manifest = Manifest {
            format_version: 1,
            id: "example.plugin".into(),
            name: "Example".into(),
            description: "Fixture".into(),
            version: "1.0.0".into(),
            sdk_version: 1,
            svelte_version: SVELTE_VERSION.into(),
            target: target(),
            frontend: "frontend/index.js".into(),
            styles: "frontend/index.css".into(),
            backend: "backend/worker".into(),
            contributions: vec!["example".into()],
            ui_protocol: None,
            contributes: None,
            services: vec![],
            service_dependencies: vec![],
            provenance: false,
            entry_lineage: None,
            initial_data_files: vec![],
            state_files: vec!["history.sqlite".into()],
            files: contents
                .iter()
                .map(|(name, bytes)| {
                    (
                        name.to_string(),
                        Payload {
                            size: bytes.len() as u64,
                            sha256: hex::encode(Sha256::digest(bytes)),
                        },
                    )
                })
                .collect(),
        };
        mutate(&mut manifest);
        let path = directory.join(file_name);
        let mut zip = zip::ZipWriter::new(File::create(&path).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file("manifest.json", options).unwrap();
        serde_json::to_writer(&mut zip, &manifest).unwrap();
        for (name, bytes) in contents {
            zip.start_file(name, options).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap();
        path
    }
    #[test]
    fn installing_serves_only_declared_frontend_assets() {
        let profile = tempfile::tempdir().unwrap();
        let root = profile.path().join("plugins");
        let input = archive(profile.path(), |_| {});
        let installed = publish(&root, prepare(&root, &input).unwrap()).unwrap();
        assert_eq!(list(&root).unwrap().len(), 1);
        let base = format!("/{}/{}/", installed.manifest.id, installed.digest);
        assert_eq!(
            frontend_asset(&root, &format!("{base}frontend/index.js"))
                .unwrap()
                .0,
            b"export const plugins=[];"
        );
        assert!(frontend_asset(&root, &format!("{base}backend/worker")).is_err());
        assert!(frontend_asset(&root, &format!("{base}../installed.json")).is_err());
    }
    #[test]
    fn incompatible_or_corrupted_archives_never_activate() {
        for invalid_case in 0..4 {
            let profile = tempfile::tempdir().unwrap();
            let root = profile.path().join("plugins");
            let input = archive(profile.path(), |manifest| match invalid_case {
                0 => manifest.svelte_version = "5.56.2".into(),
                1 => manifest.target = "different-target".into(),
                2 => manifest.files.get_mut("backend/worker").unwrap().sha256 = "0".repeat(64),
                _ => manifest.frontend = "../outside.js".into(),
            });
            assert!(prepare(&root, &input).is_err());
            assert!(list(&root).unwrap().is_empty());
        }
    }
    #[test]
    fn edited_backend_payload_is_rejected_before_execution() {
        let profile = tempfile::tempdir().unwrap();
        let root = profile.path().join("plugins");
        let input = archive(profile.path(), |_| {});
        let installed = publish(&root, prepare(&root, &input).unwrap()).unwrap();
        fs::write(
            payload_path(&root, &installed).join("backend/worker"),
            b"altered worker",
        )
        .unwrap();
        assert!(backend_path(&root, &installed).is_err());
    }
    #[test]
    fn entry_lineage_declaration_validates_id_title_method_and_contribution() {
        let profile = tempfile::tempdir().unwrap();
        let root = profile.path().join("plugins");
        let valid = archive(profile.path(), |manifest| {
            manifest.contributions = vec!["trace".into()];
            manifest.entry_lineage = Some(EntryLineageDeclaration {
                id: "trace.lineage".into(),
                title: "Traces".into(),
                method: "entry_lineage".into(),
            });
        });
        let installed = publish(&root, prepare(&root, &valid).unwrap()).unwrap();
        assert_eq!(
            installed.manifest.entry_lineage,
            Some(EntryLineageDeclaration {
                id: "trace.lineage".into(),
                title: "Traces".into(),
                method: "entry_lineage".into(),
            })
        );
        for case in 0..4 {
            let bad_profile = tempfile::tempdir().unwrap();
            let bad_root = bad_profile.path().join("plugins");
            let bad = archive(bad_profile.path(), |manifest| {
                manifest.contributions = vec!["trace.lineage".into()];
                manifest.entry_lineage = Some(match case {
                    0 => EntryLineageDeclaration {
                        id: "undeclared.lineage".into(),
                        title: "Traces".into(),
                        method: "entry_lineage".into(),
                    },
                    1 => EntryLineageDeclaration {
                        id: "trace.lineage".into(),
                        title: "   ".into(),
                        method: "entry_lineage".into(),
                    },
                    2 => EntryLineageDeclaration {
                        id: "trace.lineage".into(),
                        title: "Traces".into(),
                        method: "bad method!".into(),
                    },
                    _ => EntryLineageDeclaration {
                        id: "Bad_Id".into(),
                        title: "Traces".into(),
                        method: "entry_lineage".into(),
                    },
                });
            });
            assert!(prepare(&bad_root, &bad).is_err(), "case {case}");
        }
    }

    #[test]
    fn sdk_v4_supports_dual_mode_and_native_only_packages_and_rejects_misuse() {
        use super::super::ui_protocol::{
            CommandAction, CommandDecl, Contributes, DialogDecl, UI_PROTOCOL_VERSION,
        };
        let profile = tempfile::tempdir().unwrap();
        let root = profile.path().join("plugins");

        // Dual-mode SDK 4: keeps web frontend + declares uiProtocol and contributes.
        let dual = archive(profile.path(), |m| {
            m.sdk_version = 4;
            m.ui_protocol = Some(UI_PROTOCOL_VERSION);
            m.contributes = Some(Contributes {
                commands: vec![CommandDecl {
                    id: "plugin.example.open".into(),
                    label: "Example: Open".into(),
                    category: "Plugins".into(),
                    keywords: vec![],
                    shortcut: None,
                    hidden: false,
                    when: None,
                    action: CommandAction::OpenDialog {
                        dialog_id: "example.main".into(),
                        params: serde_json::Value::Null,
                    },
                }],
                dialogs: vec![DialogDecl {
                    id: "example.main".into(),
                    title: "Example".into(),
                    surface_id: "main".into(),
                    width: Some(640.0),
                    scope: Default::default(),
                }],
                ..Default::default()
            });
        });
        let installed = publish(&root, prepare(&root, &dual).unwrap()).unwrap();
        assert_eq!(installed.manifest.sdk_version, 4);
        assert_eq!(installed.manifest.ui_protocol, Some(UI_PROTOCOL_VERSION));

        // SDK 3 cannot declare uiProtocol.
        let bad_sdk3 = archive(profile.path(), |m| {
            m.sdk_version = 3;
            m.ui_protocol = Some(UI_PROTOCOL_VERSION);
        });
        assert!(prepare(&root, &bad_sdk3).is_err());

        // Native-only SDK 4 (no frontend/styles/svelteVersion) validates cleanly.
        let native_only = Manifest {
            format_version: 1,
            id: "example.native".into(),
            name: "Native Only".into(),
            description: "Pure SDK 4".into(),
            version: "1.0.0".into(),
            sdk_version: 4,
            svelte_version: String::new(),
            target: target(),
            frontend: String::new(),
            styles: String::new(),
            backend: "backend/worker".into(),
            contributions: vec!["native".into()],
            ui_protocol: Some(UI_PROTOCOL_VERSION),
            contributes: Some(Contributes::default()),
            services: vec![],
            service_dependencies: vec![],
            provenance: false,
            entry_lineage: None,
            initial_data_files: vec![],
            state_files: vec![],
            files: [(
                "backend/worker".into(),
                Payload {
                    size: 10,
                    sha256: "a".repeat(64),
                },
            )]
            .into_iter()
            .collect(),
        };
        assert!(native_only.validate().is_ok());

        // Only what the manifest declares, and no fewer files.
        let pack = |names: &[&str]| {
            let mut manifest = native_only.clone();
            let payload = b"0123456789";
            manifest.files.get_mut("backend/worker").unwrap().sha256 =
                hex::encode(Sha256::digest(payload));
            let path = profile.path().join("native.teplugin");
            let mut zip = zip::ZipWriter::new(File::create(&path).unwrap());
            let options = zip::write::SimpleFileOptions::default();
            zip.start_file("manifest.json", options).unwrap();
            serde_json::to_writer(&mut zip, &manifest).unwrap();
            for name in names {
                zip.start_file(*name, options).unwrap();
                zip.write_all(payload).unwrap();
            }
            zip.finish().unwrap();
            path
        };
        let installed = prepare(&root, &pack(&["backend/worker"])).unwrap();
        assert!(backend_path(&root, &installed).is_ok());
        assert!(prepare(&root, &pack(&[])).is_err());
        assert!(prepare(&root, &pack(&["backend/worker", "extra"])).is_err());

        // A startup method came with uiProtocol 4.
        let mut startup = native_only.clone();
        startup.contributes = Some(Contributes {
            startup_method: Some("startup".into()),
            ..Default::default()
        });
        assert!(startup.validate().is_ok());
        startup.ui_protocol = Some(3);
        assert!(startup.validate().is_err());

        // Details columns and file icons came with uiProtocol 5.
        let column = |method: &str, extensions: &[&str]| {
            serde_json::json!({
                "id": "map", "label": "Map", "extensions": extensions, "method": method
            })
        };
        let icon = |svg: &str| serde_json::json!({"id": "rep", "extensions": ["rep"], "svg": svg});
        let with = |columns: serde_json::Value, icons: serde_json::Value, protocol| {
            let mut m = native_only.clone();
            let declared = serde_json::json!({"detailColumns": columns, "fileIcons": icons});
            m.contributes = Some(serde_json::from_value(declared).unwrap());
            m.ui_protocol = Some(protocol);
            m.validate().is_ok()
        };
        let (map, svg) = (column("cells", &["rep"]), icon("<svg></svg>"));
        let none = || serde_json::json!([]);
        assert!(with(serde_json::json!([map]), serde_json::json!([svg]), 5));
        assert!(!with(serde_json::json!([map]), none(), 4), "too new for 4");
        assert!(!with(none(), serde_json::json!([svg]), 4), "too new for 4");
        assert!(!with(serde_json::json!([map, map]), none(), 5), "twice");
        for option in ["sortable", "suppliesLength"] {
            let mut newer = map.clone();
            newer[option] = true.into();
            assert!(with(serde_json::json!([newer]), none(), 6), "{option}");
            assert!(!with(serde_json::json!([newer]), none(), 5), "{option}");
        }
        for bad in [
            column("not a method", &["rep"]),
            column("cells", &[]),
            column("cells", &[".rep"]),
        ] {
            assert!(!with(serde_json::json!([bad]), none(), 5), "{bad}");
        }
        assert!(!with(none(), serde_json::json!([icon("<html>")]), 5));

        // SDK 4 without either web frontend or uiProtocol is refused.
        let mut neither = native_only.clone();
        neither.ui_protocol = None;
        neither.contributes = None;
        assert!(neither.validate().is_err());
    }
}
