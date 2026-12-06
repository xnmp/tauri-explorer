//! Immutable image capture and validation. The renderer edits captured bytes,
//! never a mutable asset URL. Save execution rechecks this exact source.
#![allow(clippy::disallowed_methods)] // Retire-when: #1638 closed (non-UTF-8 names, ADR 0031)
use crate::{error::AppError, image_crop};
use base64::{engine::general_purpose::STANDARD, Engine};
pub(crate) use explorer_platform::files::image_crop::{
    read_source, verify_source, SourceRevision, MAX_CAPTURE_BYTES,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Capture {
    path: String,
    revision: SourceRevision,
    data_url: String,
    format: &'static str,
}

fn capture(path: PathBuf) -> Result<Capture, AppError> {
    capture_with_preview_limit(path, MAX_CAPTURE_BYTES)
}

fn capture_with_preview_limit(path: PathBuf, preview_limit: u64) -> Result<Capture, AppError> {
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
    Ok(Capture {
        path: path.to_string_lossy().into_owned(),
        revision,
        format,
        data_url: format!("data:{mime};base64,{}", STANDARD.encode(preview)),
    })
}

#[tauri::command]
pub(crate) async fn capture_image_crop(
    window: tauri::Window,
    session_id: String,
    path: String,
) -> Result<Capture, AppError> {
    let path = crate::wire_path::native_text(&path)?.into_owned();
    let owner = crate::renderer_owner::acquire_owner(&window, &session_id)?;
    super::worker::run_blocking_owned(owner, move || capture(PathBuf::from(path))).await
}

#[derive(Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub(crate) enum Destination {
    Copy { name: String },
    Replace,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct SaveRequest {
    path: String,
    revision: SourceRevision,
    rect: image_crop::CropRect,
    viewport: image_crop::SvgViewport,
    destination: Destination,
}

pub(crate) struct SavePlan {
    source: PathBuf,
    target: PathBuf,
    request: SaveRequest,
    trace_run: Option<crate::installed_plugins::provenance::TraceRunHandle>,
}

impl SavePlan {
    pub(crate) fn with_trace_run(
        mut self,
        run: Option<crate::installed_plugins::provenance::TraceRunHandle>,
    ) -> Self {
        self.trace_run = run;
        self
    }

    pub(crate) fn trace_metadata(&self) -> crate::installed_plugins::provenance::CropMetadata {
        crate::installed_plugins::provenance::CropMetadata {
            source_path: self.source.to_string_lossy().into_owned(),
            source_digest: self.request.revision.digest.clone(),
            rect: self.request.rect,
            viewport: self.request.viewport,
        }
    }

    pub(crate) fn new(mut request: SaveRequest) -> Result<Self, AppError> {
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
                super::entry_plan::validate_entry_name(name)?;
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
                    .ok_or_else(|| AppError::InvalidPath("Image has no parent directory".into()))?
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
    pub(crate) fn affected_dirs(&self) -> Vec<String> {
        self.target
            .parent()
            .map(|path| path.to_string_lossy().into_owned())
            .into_iter()
            .collect()
    }
    fn execute(
        self,
        runtime: &super::admission::Runtime,
    ) -> Result<super::mutation::FileMutationReceipt, AppError> {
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
        let parent_identity =
            super::file_identity::of_file(&super::native_directory::Directory::open(parent)?.file)?;
        let mut stage = super::publication::StagedEntry::prepare(parent, |path| {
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
            && super::recovery::Runtime::DURABLE;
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
                    super::mutation::FileMutationReceipt::committed(&publication.path);
                receipt.publication = Some(publication.into());
                Ok(receipt)
            }
            #[cfg(not(target_os = "linux"))]
            {
                stage.publish(&self.target)?;
                Ok(super::mutation::FileMutationReceipt::committed(
                    &self.target,
                ))
            }
        };
        let receipt = match self.request.destination {
            Destination::Copy { .. } => publish(),
            Destination::Replace => {
                let (mut receipt, displaced) = super::replacement::replace_verified(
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

impl super::admission::Plan for SavePlan {
    #[cfg(target_os = "linux")]
    fn resources(&self) -> Vec<super::recovery::ResourceRequest> {
        use super::recovery::{Access, ResourceRequest, Scope};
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

pub(crate) struct Outcome {
    pub(crate) completion: super::WorkerCompletion<super::mutation::FileMutationReceipt>,
    pub(crate) affected: Vec<String>,
}

fn completed(
    completion: super::WorkerCompletion<super::mutation::FileMutationReceipt>,
    affected: Vec<String>,
) -> Outcome {
    Outcome {
        completion,
        affected,
    }
}
impl super::admission::Settle for Outcome {
    fn refused(error: AppError) -> Self {
        Self {
            completion: super::WorkerCompletion {
                result: Err(error),
                warning: None,
            },
            affected: Vec::new(),
        }
    }
    fn unretired(&mut self, error: AppError) {
        let warning = super::admission::unretired_warning("Image crop", &error);
        self.completion.warning = Some(match self.completion.warning.take() {
            Some(previous) => format!("{previous}\n{warning}"),
            None => warning,
        });
    }
}
pub(crate) async fn execute(plan: SavePlan, runtime: &super::admission::Runtime) -> Outcome {
    let worker_runtime = runtime.clone();
    #[cfg(target_os = "linux")]
    if super::recovery::Runtime::DURABLE && matches!(plan.request.destination, Destination::Replace)
    {
        // Durable replacement reserves its own exact source/target/artifact
        // claims. An outer transient reservation would conflict with them.
        let affected = plan.affected_dirs();
        let completion = super::run_blocking_context((Some(plan), worker_runtime), |work| {
            work.0.take().expect("crop executes once").execute(&work.1)
        })
        .await;
        return completed(completion, affected);
    }
    super::admission::admitted_execute(plan, runtime, move |plan, owner| async move {
        let affected = plan.affected_dirs();
        let completion = super::run_blocking_context((Some(plan), worker_runtime, owner), |work| {
            work.0.take().expect("crop executes once").execute(&work.1)
        })
        .await;
        completed(completion, affected)
    })
    .await
}

#[cfg(test)]
#[path = "../../test_support/image_crop_capture.rs"]
mod tests;
