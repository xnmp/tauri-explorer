//! One file copied by Windows itself, which keeps its modified time,
//! attributes and alternate streams (such as the mark of a download).

use super::windows_io::io_error;
use crate::error::AppError;
use std::{ffi::c_void, path::Path, ptr};
use windows::{
    core::HSTRING,
    Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{
            CopyFileExW, COPYPROGRESSROUTINE_PROGRESS, COPY_FILE_ALLOW_DECRYPTED_DESTINATION,
            COPY_FILE_FAIL_IF_EXISTS, LPPROGRESS_ROUTINE_CALLBACK_REASON, PROGRESS_CANCEL,
            PROGRESS_CONTINUE,
        },
    },
};

struct Report<'a> {
    advance: &'a mut dyn FnMut(u64) -> Result<(), AppError>,
    done: u64,
    refused: Option<AppError>,
}

/// Copies the file `source` to the free name `target`; both paths are physical
/// (`\\?\`), so of any length. `advance` is given the bytes of its content as
/// they are written, or with 0 in between, and its error ends the copy and
/// removes `target`.
pub fn copy_file(
    source: &Path,
    target: &Path,
    advance: &mut dyn FnMut(u64) -> Result<(), AppError>,
) -> Result<(), AppError> {
    let mut report = Report {
        advance,
        done: 0,
        refused: None,
    };
    // SAFETY: the names are zero-ended, and `report` outlives this synchronous
    // call, which alone uses it, on this thread.
    let copied = unsafe {
        CopyFileExW(
            &HSTRING::from(source),
            &HSTRING::from(target),
            Some(progress),
            Some(ptr::from_mut(&mut report).cast::<c_void>().cast_const()),
            None,
            COPY_FILE_FAIL_IF_EXISTS | COPY_FILE_ALLOW_DECRYPTED_DESTINATION,
        )
    };
    match report.refused {
        Some(refused) => Err(refused),
        None => copied.map_err(|error| io_error(error).into()),
    }
}

unsafe extern "system" fn progress(
    _total: i64,
    _transferred: i64,
    _stream_size: i64,
    stream_transferred: i64,
    stream: u32,
    _reason: LPPROGRESS_ROUTINE_CALLBACK_REASON,
    _source: HANDLE,
    _target: HANDLE,
    report: *const c_void,
) -> COPYPROGRESSROUTINE_PROGRESS {
    // SAFETY: `copy_file` passes its own `Report`, borrowed by nothing else.
    let report = unsafe { &mut *report.cast_mut().cast::<Report<'_>>() };
    // Folder totals count a file's content, which is its first stream.
    let done = if stream == 1 {
        u64::try_from(stream_transferred).unwrap_or(0)
    } else {
        report.done
    };
    let new = done.saturating_sub(report.done);
    report.done = done.max(report.done);
    match (report.advance)(new) {
        Ok(()) => PROGRESS_CONTINUE,
        Err(error) => {
            report.refused = Some(error);
            PROGRESS_CANCEL
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        time::{Duration, SystemTime},
    };

    fn folder() -> (tempfile::TempDir, std::path::PathBuf) {
        let folder = tempfile::tempdir().unwrap();
        let path = fs::canonicalize(folder.path()).unwrap();
        (folder, path)
    }

    #[test]
    fn keeps_what_belongs_to_the_file_and_counts_its_content() {
        let (_folder, at) = folder();
        // Longer than Windows' 260 characters.
        let long = at.join("l".repeat(200)).join("m".repeat(200));
        fs::create_dir_all(&long).unwrap();
        let (source, target) = (long.join("a.bin"), long.join("b.bin"));
        let content: Vec<u8> = (0..5_000_003u32).map(|i| (i % 251) as u8).collect();
        fs::write(&source, &content).unwrap();
        let stream = |file: &Path| format!("{}:Zone.Identifier", file.display());
        fs::write(stream(&source), "[ZoneTransfer]\r\nZoneId=3").unwrap();
        let modified = SystemTime::now() - Duration::from_secs(100_000);
        let file = fs::OpenOptions::new().write(true).open(&source).unwrap();
        file.set_modified(modified).unwrap();
        let mut permissions = file.metadata().unwrap().permissions();
        permissions.set_readonly(true);
        drop(file);
        fs::set_permissions(&source, permissions).unwrap();

        let mut bytes = 0;
        copy_file(&source, &target, &mut |n| {
            bytes += n;
            Ok(())
        })
        .unwrap();

        assert_eq!(fs::read(&target).unwrap(), content);
        assert_eq!(bytes, content.len() as u64);
        assert!(fs::read_to_string(stream(&target))
            .unwrap()
            .ends_with("ZoneId=3"));
        let copied = fs::metadata(&target).unwrap();
        assert!(copied.permissions().readonly());
        assert_eq!(
            copied.modified().unwrap(),
            fs::metadata(&source).unwrap().modified().unwrap()
        );
    }

    #[test]
    fn a_file_that_another_program_is_writing_is_copied() {
        let (_folder, at) = folder();
        let source = at.join("log");
        fs::write(&source, "so far").unwrap();
        let _writing = fs::OpenOptions::new().append(true).open(&source).unwrap();
        copy_file(&source, &at.join("copy"), &mut |_| Ok(())).unwrap();
        assert_eq!(fs::read_to_string(at.join("copy")).unwrap(), "so far");
    }

    #[test]
    fn a_taken_name_is_kept_and_a_refusal_leaves_nothing() {
        let (_folder, at) = folder();
        let (source, target) = (at.join("a"), at.join("b"));
        fs::write(&source, vec![1; 8 << 20]).unwrap();
        fs::write(&target, "kept").unwrap();
        let error = copy_file(&source, &target, &mut |_| Ok(())).unwrap_err();
        assert!(matches!(error, AppError::AlreadyExists(_)), "{error:?}");
        assert_eq!(fs::read_to_string(&target).unwrap(), "kept");

        let free = at.join("c");
        let mut bytes = 0;
        let error = copy_file(&source, &free, &mut |n| {
            bytes += n;
            match bytes {
                0 => Ok(()),
                _ => Err(AppError::Cancelled("Copy cancelled".into())),
            }
        })
        .unwrap_err();
        assert!(error.to_string().contains("cancelled"), "{error}");
        assert!(bytes < 8 << 20, "cancelled only after {bytes} bytes");
        assert!(!free.exists());
    }
}
