//! The crop source revision (#2043): one retained handle observes, reads and
//! re-verifies an image, so a save replaces exactly the bytes the renderer
//! edited. The app's `files::image_crop` captures and saves through it; the
//! recovery replacement rechecks it before publishing.
#![allow(clippy::disallowed_methods)] // Retire-when: #1638 closed (non-UTF-8 names, ADR 0031)
use crate::error::AppError;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::Read,
    path::Path,
    time::UNIX_EPOCH,
};

// Keep the IPC capture bounded independently of the encoder's output limit.
pub const MAX_CAPTURE_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SourceRevision {
    pub digest: String,
    pub size: u64,
    pub modified_seconds: u64,
    pub modified_nanos: u32,
    pub identity: String,
    pub readonly: bool,
}

pub fn changed() -> AppError {
    AppError::Other("The original image changed. Close the crop editor and open it again.".into())
}

pub fn observation(file: &File) -> Result<SourceRevision, AppError> {
    let metadata = file.metadata()?;
    if !metadata.is_file()
        || metadata.file_type().is_symlink()
        || metadata.len() > MAX_CAPTURE_BYTES
    {
        return Err(AppError::Other(
            "Crop requires a regular image file of at most 32 MiB".into(),
        ));
    }
    let modified = metadata
        .modified()?
        .duration_since(UNIX_EPOCH)
        .map_err(|error| AppError::Other(error.to_string()))?;
    #[cfg(unix)]
    let identity = {
        use std::os::unix::fs::MetadataExt;
        format!(
            "{}:{}:{}:{}:{}",
            metadata.dev(),
            metadata.ino(),
            metadata.mode(),
            metadata.uid(),
            metadata.gid()
        )
    };
    #[cfg(windows)]
    let identity = {
        use std::{mem::size_of, os::windows::io::AsRawHandle};
        use windows::Win32::{
            Foundation::HANDLE,
            Storage::FileSystem::{FileIdInfo, GetFileInformationByHandleEx, FILE_ID_INFO},
        };
        let mut info = FILE_ID_INFO::default();
        // SAFETY: borrowed live handle and exact writable FILE_ID_INFO buffer.
        unsafe {
            GetFileInformationByHandleEx(
                HANDLE(file.as_raw_handle()),
                FileIdInfo,
                (&mut info as *mut FILE_ID_INFO).cast(),
                size_of::<FILE_ID_INFO>() as u32,
            )
        }
        .map_err(|error| AppError::Other(error.to_string()))?;
        format!(
            "{}:{}",
            info.VolumeSerialNumber,
            hex::encode(info.FileId.Identifier)
        )
    };
    #[cfg(not(any(unix, windows)))]
    return Err(AppError::Other(
        "Image crop is unsupported on this host".into(),
    ));
    #[cfg(any(unix, windows))]
    Ok(SourceRevision {
        digest: String::new(),
        size: metadata.len(),
        modified_seconds: modified.as_secs(),
        modified_nanos: modified.subsec_nanos(),
        identity,
        readonly: metadata.permissions().readonly(),
    })
}

/// Retain one file handle across observation, bounded reading and final checks.
/// A symlink leaf is refused; parent aliases are resolved once at capture.
pub fn read_source(path: &Path) -> Result<(Vec<u8>, SourceRevision, fs::Permissions), AppError> {
    if fs::symlink_metadata(path)?.file_type().is_symlink() {
        return Err(AppError::Other(
            "Open the image itself to crop it; symbolic links cannot be cropped".into(),
        ));
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(windows::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT.0);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let mut file = options.open(path)?;
    let mut before = observation(&file)?;
    let permissions = file.metadata()?.permissions();
    let mut bytes = Vec::with_capacity(before.size as usize);
    (&mut file)
        .take(MAX_CAPTURE_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_CAPTURE_BYTES
        || before != observation(&file)?
        || bytes.len() as u64 != before.size
    {
        return Err(changed());
    }
    // Reopening is a namespace check only. All returned bytes came from the
    // retained handle; a replacement with identical contents still changes ID.
    if before != observation(&options.open(path)?)? {
        return Err(changed());
    }
    before.digest = hex::encode(Sha256::digest(&bytes));
    Ok((bytes, before, permissions))
}

pub fn verify_source(
    path: &Path,
    expected: &SourceRevision,
) -> Result<(Vec<u8>, fs::Permissions), AppError> {
    let (bytes, revision, permissions) = read_source(path)?;
    if &revision != expected {
        return Err(changed());
    }
    Ok((bytes, permissions))
}
