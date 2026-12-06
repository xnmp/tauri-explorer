//! Read-only file commands: home directory, text and image reads, size
//! estimates and existence checks. The file CRUD, copy and move engine they
//! sat beside is the platform's (`explorer_platform::files::file_ops`, #2043)
//! and is re-exported here at its old path.
pub use explorer_platform::files::file_ops::*;

use super::{run_blocking, SizeEstimate};
use crate::error::AppError;
use std::fs;
use std::io::Read;
use std::path::Path;

/// Get the user's home directory.
#[tauri::command]
pub async fn get_home_directory() -> Result<String, AppError> {
    dirs::home_dir()
        .map(|p| crate::wire_path::encode_path(&p).into_owned())
        .ok_or_else(|| AppError::NotFound("Home directory not found".to_string()))
}

/// Read a text file's contents with a size limit (default 1MB).
#[tauri::command]
pub async fn read_text_file(path: String, max_bytes: Option<u64>) -> Result<String, AppError> {
    let started_at = std::time::Instant::now();
    let log_path = path.clone();
    match run_blocking(move || read_text_file_impl(path, max_bytes)).await {
        Ok(content) => {
            log::debug!(
                "preview read_text_file completed: path={log_path:?}, bytes={}, elapsed={:?}",
                content.len(),
                started_at.elapsed()
            );
            Ok(content)
        }
        Err(error) => {
            log::warn!(
                "preview read_text_file failed: path={log_path:?}, max_bytes={max_bytes:?}, elapsed={:?}, error={error}",
                started_at.elapsed()
            );
            Err(error)
        }
    }
}

fn read_text_file_impl(path: String, max_bytes: Option<u64>) -> Result<String, AppError> {
    let file_path = crate::wire_path::decode(&path)?.into_owned();
    let limit = max_bytes.unwrap_or(1_048_576);

    let metadata = match fs::metadata(&file_path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(AppError::NotFound(path)),
        Err(e) => return Err(AppError::from(e)),
    };

    // Reject non-regular files (directories, FIFOs, sockets, devices) up
    // front — opening a FIFO for reading would block forever.
    if !metadata.is_file() {
        return Err(AppError::InvalidPath(format!(
            "Not a regular file: {}",
            path
        )));
    }

    if metadata.len() > limit {
        return Err(AppError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!(
                "File too large: {} bytes (limit: {})",
                metadata.len(),
                limit
            ),
        )));
    }

    // Read through a limited reader so a file that grows between the size
    // check and the read can't blow past the limit.
    let file = fs::File::open(&file_path)?;
    let mut content = Vec::with_capacity(metadata.len() as usize);
    file.take(limit.saturating_add(1))
        .read_to_end(&mut content)?;
    if content.len() as u64 > limit {
        return Err(AppError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("File too large: exceeds limit of {} bytes", limit),
        )));
    }

    String::from_utf8(content).map_err(|_| {
        AppError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "File contains invalid UTF-8 (likely binary)",
        ))
    })
}

/// Read an image file and return it as a `data:` URI.
///
/// Fallback path for previewing images that the `asset:` protocol can't serve
/// — most notably files on virtual/cloud filesystems (Google Drive, OneDrive)
/// whose placeholder paths the asset server fails to stream. Reading the bytes
/// through a normal `fs` read forces the cloud client to hydrate the file, then
/// we hand the webview a self-contained data URI. Capped at `max_bytes` (default
/// 32 MB) so we don't base64 an enormous file into memory.
#[tauri::command]
pub async fn read_image_data_url(path: String, max_bytes: Option<u64>) -> Result<String, AppError> {
    let started_at = std::time::Instant::now();
    let log_path = path.clone();
    match run_blocking(move || read_image_data_url_impl(path, max_bytes)).await {
        Ok(data_url) => {
            log::debug!(
                "preview read_image_data_url completed: path={log_path:?}, data_url_bytes={}, elapsed={:?}",
                data_url.len(),
                started_at.elapsed()
            );
            Ok(data_url)
        }
        Err(error) => {
            log::warn!(
                "preview read_image_data_url failed: path={log_path:?}, max_bytes={max_bytes:?}, elapsed={:?}, error={error}",
                started_at.elapsed()
            );
            Err(error)
        }
    }
}

fn read_image_data_url_impl(path: String, max_bytes: Option<u64>) -> Result<String, AppError> {
    use base64::Engine as _;

    let file_path = crate::wire_path::decode(&path)?.into_owned();
    let limit = max_bytes.unwrap_or(32 * 1024 * 1024);

    let metadata = match fs::metadata(&file_path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(AppError::NotFound(path)),
        Err(e) => return Err(AppError::from(e)),
    };
    if !metadata.is_file() {
        return Err(AppError::InvalidPath(format!(
            "Not a regular file: {}",
            path
        )));
    }
    if metadata.len() > limit {
        return Err(AppError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!(
                "Image too large for preview: {} bytes (limit: {})",
                metadata.len(),
                limit
            ),
        )));
    }

    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    fs::File::open(&file_path)?
        .take(limit.saturating_add(1))
        .read_to_end(&mut bytes)?;

    // Webviews cannot decode an ICNS container. Use its validated largest
    // representation at native resolution, including cropped transparent padding.
    let (mime, bytes) = if file_path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("icns"))
    {
        ("image/png", crate::image_crop::icon_preview(&bytes)?)
    } else if file_path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("avif"))
    {
        ("image/png", crate::image_crop::avif_preview(&bytes)?)
    } else {
        (mime_for_extension(&file_path), bytes)
    };
    if bytes.len() as u64 > limit {
        return Err(AppError::Other(
            "Normalized image exceeds the preview size limit".into(),
        ));
    }
    let encoded = base64::engine::general_purpose::STANDARD.encode(&bytes);
    Ok(format!("data:{};base64,{}", mime, encoded))
}

/// Best-effort image MIME type from a file extension. Defaults to a generic
/// image type so the browser sniffs the actual format.
fn mime_for_extension(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .as_deref()
    {
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("bmp") => "image/bmp",
        Some("svg") => "image/svg+xml",
        Some("avif") => "image/avif",
        Some("ico") => "image/x-icon",
        _ => "application/octet-stream",
    }
}

/// Estimate total file count and size for a list of paths.
#[tauri::command]
pub async fn estimate_size(paths: Vec<String>) -> Result<SizeEstimate, AppError> {
    run_blocking(move || {
        let mut file_count: u64 = 0;
        let mut total_bytes: u64 = 0;

        for path_str in &paths {
            let path = crate::wire_path::decode(path_str)?;
            if !entry_exists(&path) {
                return Err(AppError::NotFound(path_str.clone()));
            }
            estimate_path_size(&path, &mut file_count, &mut total_bytes);
        }

        Ok(SizeEstimate {
            file_count,
            total_bytes,
        })
    })
    .await
}

fn path_matches_kind(path: &Path, directory: Option<bool>) -> bool {
    match directory {
        None => entry_exists(path),
        Some(want_directory) => fs::metadata(path).is_ok_and(|metadata| {
            if want_directory {
                metadata.is_dir()
            } else {
                metadata.is_file()
            }
        }),
    }
}

/// Batch-check which paths exist on the filesystem.
/// Uses lstat so broken symlinks still count as existing entries.
#[tauri::command]
pub async fn check_paths_exist(paths: Vec<String>, directory: Option<bool>) -> Vec<bool> {
    // lstat per path can stall on slow mounts; keep it off the async executor.
    let count = paths.len();
    run_blocking(move || {
        Ok(paths
            .iter()
            .map(|p| {
                crate::wire_path::decode(p).is_ok_and(|path| path_matches_kind(&path, directory))
            })
            .collect())
    })
    .await
    .unwrap_or_else(|_| vec![false; count])
}

// Cross-device move recovery and admitted moves through the app's recovery
// runtime (`move_execution`).
#[cfg(test)]
#[path = "../../test_support/file_move_recovery.rs"]
mod move_recovery_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn block_on<F: std::future::Future>(f: F) -> F::Output {
        tokio::runtime::Runtime::new().unwrap().block_on(f)
    }

    #[test]
    fn selection_checks_current_kind_and_follows_valid_symlinks() {
        let root = tempdir().unwrap();
        let path = root.path().join("reused");
        fs::write(&path, b"file").unwrap();
        assert!(path_matches_kind(&path, Some(false)));
        assert!(!path_matches_kind(&path, Some(true)));
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        assert!(!path_matches_kind(&path, Some(false)));
        assert!(path_matches_kind(&path, Some(true)));
        #[cfg(unix)]
        {
            let link = root.path().join("link");
            std::os::unix::fs::symlink(&path, &link).unwrap();
            assert!(path_matches_kind(&link, Some(true)));
            fs::remove_dir(&path).unwrap();
            assert!(!path_matches_kind(&link, Some(true)));
            assert!(path_matches_kind(&link, None));
        }
    }

    #[test]
    fn avif_backend_preview_is_png_and_does_not_modify_the_actual_avif() {
        use base64::Engine;
        let root = tempdir().unwrap();
        let path = root.path().join("oriented.AVIF");
        let input = include_bytes!("../../test_support/fixtures/image-crop-oriented.avif");
        fs::write(&path, input).unwrap();
        let data = read_image_data_url_impl(path.to_string_lossy().into_owned(), None).unwrap();
        let payload = data.strip_prefix("data:image/png;base64,").unwrap();
        let image = image::load_from_memory(
            &base64::engine::general_purpose::STANDARD
                .decode(payload)
                .unwrap(),
        )
        .unwrap()
        .to_rgba8();
        let expected = explorer_avif::decode_frame(input, 0).unwrap();
        assert_eq!(image.dimensions(), (8, 12));
        assert_eq!(image.as_raw(), &expected.pixels);
        assert_eq!(fs::read(path).unwrap(), input);
    }

    #[test]
    fn icns_preview_uses_largest_original_canvas_and_keeps_cropped_padding() {
        use base64::Engine;
        let root = tempdir().unwrap();
        let path = root.path().join("icon.ICNS");
        let input = include_bytes!("../../../e2e-tauri/fixtures/image-crop/quadrants.icns");
        fs::write(&path, input).unwrap();
        let read = || {
            let data = read_image_data_url_impl(path.to_string_lossy().into_owned(), None).unwrap();
            let payload = data.strip_prefix("data:image/png;base64,").unwrap();
            image::load_from_memory(
                &base64::engine::general_purpose::STANDARD
                    .decode(payload)
                    .unwrap(),
            )
            .unwrap()
            .to_rgba8()
        };
        let preview = read();
        assert_eq!(preview.dimensions(), (256, 256));
        assert_eq!(preview.get_pixel(0, 0).0, [231, 76, 60, 255]);
        assert_eq!(preview.get_pixel(128, 128).0[3], 0);
        assert_eq!(fs::read(&path).unwrap(), input);
        assert!(read_image_data_url_impl(
            path.to_string_lossy().into_owned(),
            Some(input.len() as u64 - 1)
        )
        .is_err());
        let crop = crate::image_crop::encode(
            input,
            crate::image_crop::CropRect {
                left: 16,
                top: 16,
                right: 240,
                bottom: 240,
            },
        )
        .unwrap();
        fs::write(&path, crop).unwrap();
        let preview = read();
        assert_eq!(preview.dimensions(), (256, 256));
        assert_eq!(preview.get_pixel(0, 0).0, [0, 0, 0, 0]);
        assert_eq!(preview.get_pixel(16, 16).0, [231, 76, 60, 255]);
    }

    #[test]
    fn test_estimate_size() {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("file1.txt"), "hello").unwrap();
        fs::write(dir.path().join("file2.txt"), "world!").unwrap();
        fs::create_dir(dir.path().join("subdir")).unwrap();
        fs::write(dir.path().join("subdir/nested.txt"), "abc").unwrap();

        let result = block_on(estimate_size(vec![dir
            .path()
            .to_string_lossy()
            .to_string()]))
        .unwrap();
        assert_eq!(result.file_count, 3);
        assert_eq!(result.total_bytes, 14);
    }

    #[cfg(unix)]
    #[test]
    fn test_estimate_size_does_not_follow_symlink_cycle() {
        let dir = tempdir().unwrap();
        let sub = dir.path().join("sub");
        fs::create_dir(&sub).unwrap();
        fs::write(sub.join("file.txt"), "data").unwrap();
        // Cycle: sub/loop -> parent dir
        std::os::unix::fs::symlink(dir.path(), sub.join("loop")).unwrap();

        let result = block_on(estimate_size(vec![dir
            .path()
            .to_string_lossy()
            .to_string()]))
        .unwrap();
        // file.txt + the symlink itself; must terminate.
        assert_eq!(result.file_count, 2);
    }

    #[test]
    fn test_read_text_file_rejects_directory() {
        let dir = tempdir().unwrap();
        let result = block_on(read_text_file(
            dir.path().to_string_lossy().to_string(),
            None,
        ));
        assert!(matches!(result, Err(AppError::InvalidPath(_))));
    }
}
