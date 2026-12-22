//! Crop source revision, capture and save planning (#2043, #2079): one
//! retained handle observes, reads and re-verifies an image, so a save
//! replaces exactly the bytes the editor captured. The recovery replacement
//! rechecks [`SourceRevision`] directly; capture and [`SavePlan`] execution
//! sit behind `native-codecs` with `crate::image_crop`.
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

#[cfg(feature = "native-codecs")]
mod save {
    use super::{read_source, verify_source, SourceRevision, MAX_CAPTURE_BYTES};
    use crate::{error::AppError, image_crop};
    use base64::{engine::general_purpose::STANDARD, Engine};
    use serde::{Deserialize, Serialize};
    use sha2::{Digest, Sha256};
    use std::{
        fs,
        io::Write,
        path::{Path, PathBuf},
    };

    pub struct CapturedBytes {
        pub path: PathBuf,
        pub revision: SourceRevision,
        pub format: &'static str,
        pub mime: &'static str,
        pub preview: Vec<u8>,
    }

    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    pub struct Capture {
        pub path: String,
        pub revision: SourceRevision,
        pub data_url: String,
        pub format: &'static str,
    }

    pub fn capture_bytes(path: PathBuf) -> Result<CapturedBytes, AppError> {
        capture_bytes_with_limit(path, MAX_CAPTURE_BYTES)
    }

    pub fn capture_bytes_with_limit(
        path: PathBuf,
        preview_limit: u64,
    ) -> Result<CapturedBytes, AppError> {
        let parent = fs::canonicalize(
            path.parent()
                .ok_or_else(|| AppError::InvalidPath("Image has no parent directory".into()))?,
        )?;
        let path = parent.join(
            path.file_name()
                .ok_or_else(|| AppError::InvalidPath("Image has no filename".into()))?,
        );
        let (bytes, revision, _) = read_source(&path)?;
        let extension = path
            .extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        let (format, mime) = match extension.as_str() {
            "jpg" | "jpeg" => ("JPEG", "image/jpeg"),
            "png" => ("PNG", "image/png"),
            "gif" => ("GIF", "image/gif"),
            "webp" => ("WebP", "image/webp"),
            "bmp" => ("BMP", "image/bmp"),
            "svg" => ("SVG", "image/svg+xml"),
            "avif" => ("AVIF", "image/png"),
            "icns" => ("ICNS", "image/png"),
            _ => {
                return Err(AppError::Other(
                    "This image format cannot be cropped".into(),
                ))
            }
        };
        if image_crop::format_name(&bytes)? != format {
            return Err(AppError::Other("The image contents do not match its filename extension; correct the extension before cropping".into()));
        }
        let preview = if format == "ICNS" {
            image_crop::icon_preview(&bytes)?
        } else {
            image_crop::canonical_preview(&bytes)?.unwrap_or(bytes)
        };
        if preview.len() as u64 > preview_limit {
            return Err(AppError::Other(
                "Normalized image preview exceeds the crop capture size limit".into(),
            ));
        }
        Ok(CapturedBytes {
            path,
            revision,
            format,
            mime,
            preview,
        })
    }

    pub fn capture(path: PathBuf) -> Result<Capture, AppError> {
        capture_with_preview_limit(path, MAX_CAPTURE_BYTES)
    }

    pub(super) fn capture_with_preview_limit(
        path: PathBuf,
        preview_limit: u64,
    ) -> Result<Capture, AppError> {
        let captured = capture_bytes_with_limit(path, preview_limit)?;
        Ok(Capture {
            path: captured.path.to_string_lossy().into_owned(),
            revision: captured.revision,
            format: captured.format,
            data_url: format!(
                "data:{};base64,{}",
                captured.mime,
                STANDARD.encode(captured.preview)
            ),
        })
    }

    #[derive(Clone, Deserialize)]
    #[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
    pub enum Destination {
        Copy { name: String },
        Replace,
    }

    #[derive(Clone, Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    pub struct SaveRequest {
        pub path: String,
        pub revision: SourceRevision,
        pub rect: image_crop::CropRect,
        pub viewport: image_crop::SvgViewport,
        pub destination: Destination,
    }

    pub struct SavePlan {
        source: PathBuf,
        target: PathBuf,
        request: SaveRequest,
        trace_run: Option<crate::installed_plugins::provenance::TraceRunHandle>,
    }

    impl SavePlan {
        pub fn with_trace_run(
            mut self,
            run: Option<crate::installed_plugins::provenance::TraceRunHandle>,
        ) -> Self {
            self.trace_run = run;
            self
        }

        pub fn trace_metadata(&self) -> crate::installed_plugins::provenance::CropMetadata {
            crate::installed_plugins::provenance::CropMetadata {
                source_path: self.source.to_string_lossy().into_owned(),
                source_digest: self.request.revision.digest.clone(),
                rect: self.request.rect,
                viewport: self.request.viewport,
            }
        }

        pub fn source(&self) -> &Path {
            &self.source
        }

        pub fn target(&self) -> &Path {
            &self.target
        }

        pub fn new(mut request: SaveRequest) -> Result<Self, AppError> {
            // Phase 1 of #1592: crops take native text paths and copy names,
            // refusing non-UTF-8 before any probe.
            request.path = crate::wire_path::native_text(&request.path)?.into_owned();
            if let Destination::Copy { name } = &mut request.destination {
                *name = crate::wire_path::native_text(name)?.into_owned();
            }
            let source = PathBuf::from(&request.path);
            if !source.is_absolute() {
                return Err(AppError::InvalidPath(
                    "Crop requires an absolute source path".into(),
                ));
            }
            image_crop::dimensions(request.viewport.width, request.viewport.height)?;
            request
                .rect
                .validate(request.viewport.width, request.viewport.height)?;
            if request.revision.digest.len() != 64
                || !request
                    .revision
                    .digest
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit())
                || request.revision.identity.len() > 128
                || request.revision.size > MAX_CAPTURE_BYTES
                || request.revision.modified_nanos >= 1_000_000_000
            {
                return Err(AppError::Other("Invalid captured image revision".into()));
            }
            let target = match &request.destination {
                Destination::Replace => source.clone(),
                Destination::Copy { name } => {
                    crate::files::entry_plan::validate_entry_name(name)?;
                    let source_extension = source
                        .extension()
                        .and_then(|extension| extension.to_str())
                        .unwrap_or_default();
                    let extension = Path::new(name)
                        .extension()
                        .and_then(|extension| extension.to_str())
                        .unwrap_or_default();
                    if !source_extension.eq_ignore_ascii_case(extension) {
                        return Err(AppError::Other(
                            "Keep the original image extension when saving a crop".into(),
                        ));
                    }
                    let target = source
                        .parent()
                        .ok_or_else(|| {
                            AppError::InvalidPath("Image has no parent directory".into())
                        })?
                        .join(name);
                    if target == source {
                        return Err(AppError::Other(
                            "Choose a separate copy filename, or confirm replacement of the original"
                                .into(),
                        ));
                    }
                    target
                }
            };
            Ok(Self {
                source,
                target,
                request,
                trace_run: None,
            })
        }

        pub fn affected_dirs(&self) -> Vec<String> {
            self.target
                .parent()
                .map(|path| path.to_string_lossy().into_owned())
                .into_iter()
                .collect()
        }

        fn execute(
            self,
            runtime: &crate::files::admission::Runtime,
        ) -> Result<crate::files::mutation::FileMutationReceipt, AppError> {
            let run = self.trace_run.as_ref().filter(|run| run.recording());
            let (bytes, permissions) = verify_source(&self.source, &self.request.revision)?;
            let encoded = image_crop::encode_with_viewport(
                &bytes,
                self.request.rect,
                Some(self.request.viewport),
            )?;
            let output_digest = hex::encode(Sha256::digest(&encoded));
            // Unsupported codecs and invalid crops fail before any filesystem effect.
            drop(bytes);
            verify_source(&self.source, &self.request.revision)?;
            let parent = self
                .target
                .parent()
                .ok_or_else(|| AppError::InvalidPath("Crop destination has no parent".into()))?;
            #[cfg(target_os = "linux")]
            let parent_identity = crate::files::file_identity::of_file(
                &crate::files::native_directory::Directory::open(parent)?.file,
            )?;
            let mut stage = crate::files::publication::StagedEntry::prepare(parent, |path| {
                let mut writer = fs::OpenOptions::new()
                    .create_new(true)
                    .write(true)
                    .open(path)?;
                writer.write_all(&encoded)?;
                writer.set_permissions(permissions)?;
                writer.sync_all()?;
                Ok(())
            })?;
            verify_source(&self.source, &self.request.revision)?;
            #[cfg(target_os = "linux")]
            let durable_replace = matches!(self.request.destination, Destination::Replace)
                && crate::files::recovery::Runtime::DURABLE;
            // Durable replacement publishes a copied recovery object; prepare its
            // evidence inside that executor after staging and before displacement.
            #[cfg(target_os = "linux")]
            let prepare_here = !durable_replace;
            #[cfg(not(target_os = "linux"))]
            let prepare_here = true;
            if let Some(run) = run.filter(|_| prepare_here) {
                let anchor = stage.trace_anchor()?;
                crate::installed_plugins::provenance::prepare_crop_output(
                    run,
                    &self.target,
                    &output_digest,
                    Some(&anchor),
                )?;
                if run.recording() {
                    stage.retain_trace_anchor();
                }
            }
            #[cfg(target_os = "linux")]
            if durable_replace {
                // Keep the independent generated source and its parent alive through
                // displacement AND publication. Completed Undo owns journal artifacts.
                return runtime.replace_generated(
                    stage.payload(),
                    &self.target,
                    &self.request.revision,
                    run,
                    &output_digest,
                );
            }
            let _ = runtime;
            let publish = || {
                #[cfg(target_os = "linux")]
                {
                    let publication =
                        stage.publish_observed_in(&self.target, Some(&parent_identity))?;
                    let mut receipt =
                        crate::files::mutation::FileMutationReceipt::committed(&publication.path);
                    receipt.publication = Some(publication.into());
                    Ok(receipt)
                }
                #[cfg(not(target_os = "linux"))]
                {
                    stage.publish(&self.target)?;
                    Ok(crate::files::mutation::FileMutationReceipt::committed(
                        &self.target,
                    ))
                }
            };
            let receipt = match self.request.destination {
                Destination::Copy { .. } => publish(),
                Destination::Replace => {
                    let (mut receipt, displaced) = crate::files::replacement::replace_verified(
                        &self.target,
                        |held| verify_source(held, &self.request.revision).map(|_| ()),
                        publish,
                    )?;
                    // Transient replacement has no retained native undo authority.
                    // A Copy inverse would incorrectly delete the replacement.
                    receipt.publication = None;
                    displaced.discard();
                    Ok(receipt)
                }
            }?;
            Ok(receipt)
        }
    }

    impl crate::files::admission::Plan for SavePlan {
        #[cfg(target_os = "linux")]
        fn resources(&self) -> Vec<crate::files::recovery::ResourceRequest> {
            use crate::files::recovery::{Access, ResourceRequest, Scope};
            vec![
                ResourceRequest {
                    path: self.target.clone(),
                    access: Access::Write,
                    scope: Scope::Subtree,
                },
                ResourceRequest {
                    path: self.source.clone(),
                    access: Access::Read,
                    scope: Scope::Entry,
                },
            ]
        }

        #[cfg(target_os = "linux")]
        fn resolve(mut self, paths: impl Iterator<Item = PathBuf>) -> Result<Self, AppError> {
            let [target, source]: [_; 2] = paths
                .collect::<Vec<_>>()
                .try_into()
                .map_err(|_| AppError::Other("Invalid crop admission bindings".into()))?;
            if source.parent() != target.parent()
                || source.file_name() != self.source.file_name()
                || target.file_name() != self.target.file_name()
                || (matches!(self.request.destination, Destination::Replace) && source != target)
            {
                return Err(AppError::Other(
                    "Image crop paths changed during admission".into(),
                ));
            }
            self.source = source;
            self.target = target;
            Ok(self)
        }
    }

    pub struct Outcome {
        pub completion: crate::files::WorkerCompletion<crate::files::mutation::FileMutationReceipt>,
        pub affected: Vec<String>,
    }

    fn completed(
        completion: crate::files::WorkerCompletion<crate::files::mutation::FileMutationReceipt>,
        affected: Vec<String>,
    ) -> Outcome {
        Outcome {
            completion,
            affected,
        }
    }

    impl crate::files::admission::Settle for Outcome {
        fn refused(error: AppError) -> Self {
            Self {
                completion: crate::files::WorkerCompletion {
                    result: Err(error),
                    warning: None,
                },
                affected: Vec::new(),
            }
        }

        fn unretired(&mut self, error: AppError) {
            let warning = crate::files::admission::unretired_warning("Image crop", &error);
            self.completion.warning = Some(match self.completion.warning.take() {
                Some(previous) => format!("{previous}\n{warning}"),
                None => warning,
            });
        }
    }

    pub async fn execute(plan: SavePlan, runtime: &crate::files::admission::Runtime) -> Outcome {
        let worker_runtime = runtime.clone();
        #[cfg(target_os = "linux")]
        if crate::files::recovery::Runtime::DURABLE
            && matches!(plan.request.destination, Destination::Replace)
        {
            // Durable replacement reserves its own exact source/target/artifact
            // claims. An outer transient reservation would conflict with them.
            let affected = plan.affected_dirs();
            let completion =
                crate::files::run_blocking_context((Some(plan), worker_runtime), |work| {
                    work.0.take().expect("crop executes once").execute(&work.1)
                })
                .await;
            return completed(completion, affected);
        }
        crate::files::admission::admitted_execute(plan, runtime, move |plan, owner| async move {
            let affected = plan.affected_dirs();
            let completion =
                crate::files::run_blocking_context((Some(plan), worker_runtime, owner), |work| {
                    work.0.take().expect("crop executes once").execute(&work.1)
                })
                .await;
            completed(completion, affected)
        })
        .await
    }
}

#[cfg(feature = "native-codecs")]
pub use save::{
    capture, capture_bytes, capture_bytes_with_limit, execute, Capture, CapturedBytes, Destination,
    Outcome, SavePlan, SaveRequest,
};

#[cfg(all(test, feature = "native-codecs"))]
#[path = "../../test_support/image_crop_capture.rs"]
mod tests;
