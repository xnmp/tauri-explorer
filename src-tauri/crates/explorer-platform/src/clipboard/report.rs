//! Report attachments from the clipboard: a copied screenshot, or one copied
//! video file. The image reads are `content::read_report_image`; the
//! attachment format is `user_report`'s. The app's
//! `clipboard_has_report_attachment`/`clipboard_read_report_attachment` Tauri
//! commands forward to the functions of the same name here (#2070).

use super::{
    clipboard_snapshot, read_report_image, reader, ClipboardReader, FileClipboardSnapshot,
};
use crate::error::AppError;

fn report_image_attachment(
    image: Option<(Vec<u8>, &'static str)>,
) -> Result<crate::user_report::ReportAttachment, crate::user_report::SubmitReportError> {
    let (bytes, media_type) = image.ok_or_else(|| {
        crate::user_report::SubmitReportError::new(
            "clipboard_unavailable",
            "No image data in clipboard",
        )
    })?;
    let extension = if media_type == "image/jpeg" {
        "jpg"
    } else {
        "png"
    };
    crate::user_report::attachment_from_image_bytes(
        format!("Clipboard screenshot.{extension}"),
        media_type,
        bytes,
    )
}

/// Shared admission seam for the report command and native regression tests.
pub fn read_report_attachment(
    paths: &[String],
    reader: &dyn ClipboardReader,
) -> Result<crate::user_report::ReportAttachment, crate::user_report::SubmitReportError> {
    // A copied recording wins over any thumbnail offered by its clipboard
    // owner. Multiple files retain the explicit copy-one-file contract.
    if paths.len() > 1
        || paths
            .first()
            .is_some_and(|path| crate::user_report::clipboard_video_media_type(path).is_some())
    {
        return crate::user_report::attachment_from_clipboard_files(paths);
    }
    match read_report_image(reader) {
        None if !paths.is_empty() => crate::user_report::attachment_from_clipboard_files(paths),
        image => report_image_attachment(image),
    }
}

pub fn has_report_attachment(
    paths: &[String],
    reader: &dyn ClipboardReader,
) -> Result<bool, AppError> {
    if paths
        .iter()
        .any(|path| crate::user_report::clipboard_video_media_type(path).is_some())
    {
        Ok(true)
    } else {
        reader.has_image_result()
    }
}

/// Report attachments include clipboard screenshots and copied video files.
pub async fn clipboard_has_report_attachment() -> Result<bool, AppError> {
    let paths = clipboard_snapshot()
        .await
        .map(FileClipboardSnapshot::into_paths)
        .unwrap_or_default();
    tokio::task::spawn_blocking(move || has_report_attachment(&paths, reader().as_ref()))
        .await
        .map_err(|error| AppError::Other(format!("Clipboard task failed: {error}")))?
}

pub async fn clipboard_read_report_attachment(
) -> Result<crate::user_report::ReportAttachment, crate::user_report::SubmitReportError> {
    // A failed file-list probe must not hide either the image or its error.
    let paths = clipboard_snapshot()
        .await
        .map(FileClipboardSnapshot::into_paths)
        .unwrap_or_default();
    tokio::task::spawn_blocking(move || read_report_attachment(&paths, reader().as_ref()))
        .await
        .map_err(|error| {
            crate::user_report::SubmitReportError::new(
                "clipboard_unavailable",
                format!("Clipboard task failed: {error}"),
            )
        })?
}

#[cfg(test)]
#[path = "../../test_support/report_clipboard_routing.rs"]
mod report_routing;
