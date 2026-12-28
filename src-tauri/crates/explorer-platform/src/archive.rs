//! ZIP compress/extract (#2068) and the read-only preview listing.
//!
//! Compress and extract are admitted mutations: a shell supplies the
//! lifetime [`Owner`] that cancels the job when it retires, the recovery
//! [`admission::Runtime`] that claims the output and inputs, and an optional
//! [`ProgressSink`] for `zip-progress` / `unzip-progress`. [`run`] returns the
//! forward [`MutationOutcome`] the shell's file history settles; the Tauri
//! app keeps the commands, the renderer owner and its history service.
//! Issue: tauri-explorer-0xr, tauri-explorer-kez

use crate::error::AppError;
use crate::file_history::{ForwardEffect, MutationOutcome};
use crate::files::admission;
use crate::files::archive_plan::{ArchivePlan, CompressRequest, ExtractRequest, Request};
use crate::lifetime::Owner;
use crate::progress::ProgressSink;
use crate::task_registry::TaskRegistry;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use zip::write::FileOptions;

mod listing;
pub use listing::{list_archive_contents, list_archive_contents_sync, ArchiveListing};

/// Cancellable compression jobs, keyed by client-generated job id so the
/// frontend can cancel while the compress_to_zip invoke is still pending.
static COMPRESS_TASKS: TaskRegistry = TaskRegistry::new();
/// Cancellable extraction jobs (same scheme, separate namespace).
static EXTRACT_TASKS: TaskRegistry = TaskRegistry::new();

/// Aggregate cap on total declared (uncompressed) bytes an archive may expand
/// to. Per-entry caps already stop a single zip-bomb entry from inflating past
/// its declared size, but a malicious archive can still declare thousands of
/// modest entries that together exhaust the disk. This is a defence-in-depth
/// backstop checked in the pre-scan, before a single byte is written.
///
/// We use a fixed generous cap rather than querying real free space: portable
/// free-space detection needs a new dependency (fs2/sysinfo — neither is in the
/// tree, `libc`'s statvfs is Unix-only) and free space is racy anyway (it can
/// drop between the check and the write). 100 GiB clears any legitimate archive
/// while still refusing the petabyte-scale totals a crafted bomb declares.
const MAX_EXTRACT_TOTAL_BYTES: u64 = 100 * 1024 * 1024 * 1024;

/// Byte-level progress + cancellation, threaded through the zip walk. Emits
/// `zip-progress` (compress) or `unzip-progress` (extract) events with the
/// job id, running byte count, and current file.
use crate::progress::ProgressTracker as ZipTracker;

/// Where a job's `zip-progress` / `unzip-progress` events go: the shell's
/// event bus (the Tauri app passes its `progress::AppEvents`). `None` emits
/// nothing.
pub type ProgressEvents = Box<dyn ProgressSink + Send>;

/// Cancel a running compression job. The job fails with "Compression
/// cancelled" and the partial archive is removed.
pub fn cancel_compress(job_id: u64) {
    COMPRESS_TASKS.cancel(job_id);
}

/// Cancel a running extraction job. The job fails with "Extraction
/// cancelled" and the partial output is removed.
pub fn cancel_extract(job_id: u64) {
    EXTRACT_TASKS.cancel(job_id);
}

/// One archive operation: which registry owns its cancellation, and which
/// progress event it emits.
pub enum Job {
    /// Compress files/directories into a ZIP archive in the same directory as
    /// the first source path. A single directory names the ZIP after itself;
    /// several items name it "Archive.zip" (with dedup).
    Compress(CompressRequest),
    /// Extract a ZIP archive. `here` extracts directly into the archive's
    /// parent directory, failing before writing anything if any entry would
    /// overwrite an existing file. Otherwise it extracts into a new
    /// uniquely-named folder (named after the archive) beside the archive.
    Extract { request: ExtractRequest, here: bool },
}

impl Job {
    /// Choose the operation's single public output. This probes the filesystem
    /// for a free name, so it runs on a blocking worker before admission; the
    /// resulting plan is pure and is what admission actually claims.
    fn select(self) -> ArchivePlan {
        match self {
            Job::Compress(request) => {
                let output = find_unique_path(request.parent(), request.base_name(), "zip");
                request.plan(output)
            }
            Job::Extract {
                request,
                here: true,
            } => request.here(),
            Job::Extract {
                request,
                here: false,
            } => {
                let output = find_unique_path(request.parent(), request.folder_name(), "");
                request.into_folder(output)
            }
        }
    }
}

/// One admission path for both archive families: the forward work a shell's
/// file history settles (the Tauri app runs it under `run_forward`).
///
/// Ownership is bounded by construction: the shell acquires `supervisor`
/// before any effect, its retirement cancels the running job, and the
/// recovery reservation is retired after the blocking worker joins on every
/// exit — success, ordinary failure, cancellation and panic alike. `job_id`
/// (client-generated) keys progress events and [`cancel_compress`] /
/// [`cancel_extract`]. Every archive effect runs through `admitted_execute`.
pub async fn run(
    supervisor: Owner,
    runtime: admission::Runtime,
    events: Option<ProgressEvents>,
    job_id: Option<u64>,
    job: Job,
) -> MutationOutcome<String> {
    let plan = match crate::files::run_blocking(move || Ok(job.select())).await {
        Ok(plan) => plan,
        Err(error) => return rejected(error),
    };
    admission::admitted_execute(plan, &runtime, |plan, admitted| async move {
        Archived(execute(plan, events, job_id, supervisor, admitted).await)
    })
    .await
    .0
}

/// Nothing was dispatched, so there is no filesystem effect to publish.
fn rejected(error: AppError) -> MutationOutcome<String> {
    MutationOutcome {
        result: Err(error),
        effect: ForwardEffect::Unchanged,
        warning: None,
        affected: Vec::new(),
    }
}

struct Archived(MutationOutcome<String>);

impl admission::Settle for Archived {
    fn refused(error: AppError) -> Self {
        Self(rejected(error))
    }

    fn unretired(&mut self, error: AppError) {
        let warning = admission::unretired_warning("Archive operation", &error);
        log::warn!("{warning}");
        self.0.warning = Some(warning);
    }
}

fn registry_for(request: &Request) -> &'static TaskRegistry {
    match request {
        Request::Compress { .. } => &COMPRESS_TASKS,
        Request::Extract { .. } => &EXTRACT_TASKS,
    }
}

async fn execute(
    plan: ArchivePlan,
    events: Option<ProgressEvents>,
    job_id: Option<u64>,
    supervisor: Owner,
    admitted: admission::Owner,
) -> MutationOutcome<String> {
    let registry = registry_for(plan.request());
    // Registration is owned by this async supervisor, so a duplicate client id
    // is refused and the entry is released on every exit including a panic.
    let registration = match job_id.map(|id| registry.register(id)).transpose() {
        Ok(registration) => registration,
        Err(error) => return rejected(error),
    };
    let cancelled: Arc<AtomicBool> = registration
        .as_ref()
        .map(|registration| registration.flag())
        .unwrap_or_default();
    let affected = plan.affected_dirs();
    let flag = Arc::clone(&cancelled);
    let mut task = Box::pin(crate::executor::spawn_blocking(move || {
        let sink = events.as_deref().map(|events| events as &dyn ProgressSink);
        let result = run_plan(&plan, sink, job_id.unwrap_or(0), &flag);
        // The admission's claim lives as long as this worker, not only the
        // supervising future: dropping the supervisor must not release
        // ownership while the blocking job is still writing.
        let _ = &admitted;
        result
    }));
    // A retired renderer must not leave an archive job writing into a
    // directory nobody is watching. The blocking worker owns its own cleanup.
    let joined = tokio::select! {
        biased;
        _ = supervisor.retired() => {
            cancelled.store(true, Ordering::Relaxed);
            (&mut task).await
        }
        result = &mut task => result,
    };
    drop(registration);
    match joined {
        Ok((result, touched)) => {
            let effect = if result.is_ok() || touched {
                ForwardEffect::Changed(None)
            } else {
                ForwardEffect::Unchanged
            };
            let affected = if matches!(effect, ForwardEffect::Unchanged) {
                Vec::new()
            } else {
                affected
            };
            MutationOutcome {
                result,
                effect,
                warning: None,
                affected,
            }
        }
        // A panicked worker's effects are unknown; publish the directories.
        Err(error) => MutationOutcome {
            result: Err(AppError::WorkerFailed(format!(
                "Archive worker failed: {error}"
            ))),
            effect: ForwardEffect::Changed(None),
            warning: None,
            affected,
        },
    }
}

/// Returns the committed output path, plus whether a failure may still have
/// left visible changes behind (so the caller knows to publish a refresh).
fn run_plan(
    plan: &ArchivePlan,
    app: Option<&dyn ProgressSink>,
    job_id: u64,
    cancelled: &AtomicBool,
) -> (Result<String, AppError>, bool) {
    let output = plan.output();
    let (result, touched) = match plan.request() {
        Request::Compress { sources } => {
            // create_new, not create: the name was chosen as free under an
            // owned claim, so an occupant that appeared since belongs to
            // someone else. Truncating it would destroy a file this operation
            // never planned to write, and the cleanup below would then remove
            // an output it did not create.
            let file = match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(output)
            {
                Ok(file) => file,
                Err(error) => return (Err(occupied(output, error)), false),
            };
            let total = estimate_total_bytes(sources);
            let mut tracker = ZipTracker::new(
                app,
                "zip-progress",
                "Compression cancelled",
                job_id,
                total,
                Some(cancelled),
            );
            match write_zip(file, sources, &mut tracker) {
                Ok(()) => {
                    log::info!("Compressed {} items to ZIP", sources.len());
                    (Ok(()), false)
                }
                // Don't leave a corrupt half-written archive behind. A removal
                // that itself fails leaves a visible file, so say so.
                Err(error) => (Err(error), fs::remove_file(output).is_err()),
            }
        }
        Request::Extract { archive, here } => {
            if !archive.exists() {
                return (
                    Err(AppError::NotFound(archive.display().to_string())),
                    false,
                );
            }
            if !*here {
                // create_dir, not create_dir_all: same reasoning as above.
                // Merging into an occupant would make the cleanup below delete
                // a directory this operation never created.
                if let Err(error) = fs::create_dir(output) {
                    return (Err(occupied(output, error)), false);
                }
            }
            match extract_entries(
                app,
                archive,
                output,
                *here,
                job_id,
                Some(cancelled),
                MAX_EXTRACT_TOTAL_BYTES,
            ) {
                Ok(()) => (Ok(()), false),
                Err(error) => {
                    // Extract-here writes into a pre-existing directory, so a
                    // partial result is visible and must not be removed.
                    let touched = if *here {
                        true
                    } else {
                        fs::remove_dir_all(output).is_err()
                    };
                    (Err(error), touched)
                }
            }
        }
    };
    (
        // Report the caller's spelling: the renderer derives its refresh
        // broadcast from this path, and native publication already covers the
        // resolved parent through `affected_dirs`.
        result.map(|()| crate::wire_path::encode_path(plan.presented_output()).into_owned()),
        touched,
    )
}

/// An exclusive create that loses to an occupant is the deliberate fail-closed
/// case, not an anonymous IO error. Say which name was taken.
fn occupied(path: &Path, error: std::io::Error) -> AppError {
    if error.kind() == std::io::ErrorKind::AlreadyExists {
        return AppError::AlreadyExists(format!(
            "{} already exists; it was created after this operation chose its name",
            path.display()
        ));
    }
    AppError::from(error)
}

/// Sum file sizes the same way the zip walk will visit them (symlinks
/// skipped), so byte progress reaches ~100% exactly at completion.
fn estimate_total_bytes(paths: &[PathBuf]) -> u64 {
    fn walk(path: &Path, acc: &mut u64) {
        let Ok(md) = fs::symlink_metadata(path) else {
            return;
        };
        if md.file_type().is_symlink() {
            return;
        }
        if md.is_dir() {
            if let Ok(entries) = fs::read_dir(path) {
                for entry in entries.flatten() {
                    walk(&entry.path(), acc);
                }
            }
        } else {
            *acc += md.len();
        }
    }

    let mut total = 0u64;
    for p in paths {
        walk(p, &mut total);
    }
    total
}

/// The name an entry gets in the archive. ZIP names are text to every reader,
/// so bytes that are not text become U+FFFD; two names that then coincide are
/// refused by the writer (a duplicate entry), never merged.
fn entry_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.display().to_string())
        .unwrap_or_default()
}

/// `file` is the exclusively created output; the caller owns its removal.
fn write_zip(file: fs::File, paths: &[PathBuf], tracker: &mut ZipTracker) -> Result<(), AppError> {
    let mut zip_writer = zip::ZipWriter::new(file);
    let options = FileOptions::<()>::default().compression_method(zip::CompressionMethod::Deflated);

    for path in paths {
        let entry_name = entry_name(path);

        if path.is_dir() {
            add_directory_to_zip(&mut zip_writer, path, &entry_name, options, tracker)?;
        } else {
            add_file_to_zip(&mut zip_writer, path, &entry_name, options, tracker)?;
        }
    }

    zip_writer
        .finish()
        .map_err(|e| AppError::Other(format!("Failed to finalize ZIP: {}", e)))?;

    Ok(())
}

/// Verify that an existing path resolves inside `canon_root` after following
/// symlinks. Catches symlinked directory components that a lexical
/// `starts_with` on the unresolved path cannot see.
fn ensure_within(canon_root: &Path, path: &Path) -> Result<(), AppError> {
    let resolved = fs::canonicalize(path)?;
    if !resolved.starts_with(canon_root) {
        return Err(AppError::InvalidPath(
            "ZIP entry resolves outside the destination directory".into(),
        ));
    }
    Ok(())
}

fn extract_entries(
    app: Option<&dyn ProgressSink>,
    archive: &Path,
    dest: &Path,
    extract_here: bool,
    job_id: u64,
    cancelled: Option<&AtomicBool>,
    max_total_bytes: u64,
) -> Result<(), AppError> {
    let file = fs::File::open(archive)?;
    let mut zip = zip::ZipArchive::new(file)
        .map_err(|e| AppError::Other(format!("Failed to read ZIP archive: {}", e)))?;

    // Resolve the destination once up front. Per-entry containment checks
    // below compare against this real path, so a symlinked directory inside
    // dest can't redirect writes outside it (zip-slip via symlink, which a
    // purely lexical starts_with() on the unresolved path would miss).
    let canon_dest = fs::canonicalize(dest)?;

    // Pre-scan: validate every entry and detect conflicts BEFORE writing anything.
    // entry_paths[i] = (destination path, is_dir)
    let mut entry_paths: Vec<(PathBuf, bool)> = Vec::with_capacity(zip.len());
    // Total uncompressed bytes, so progress reaches ~100% at completion.
    let mut total_bytes: u64 = 0;
    for i in 0..zip.len() {
        let entry = zip
            .by_index(i)
            .map_err(|e| AppError::Other(format!("Failed to read ZIP entry: {}", e)))?;

        let entry_path = dest.join(
            entry
                .enclosed_name()
                .ok_or_else(|| AppError::InvalidPath("Invalid entry name in archive".into()))?,
        );

        // Security: ensure we don't extract outside dest
        if !entry_path.starts_with(dest) {
            return Err(AppError::InvalidPath(
                "ZIP entry contains path traversal".into(),
            ));
        }

        // Existing directories merge harmlessly; existing files would be
        // silently overwritten, so refuse up front. symlink_metadata (not
        // exists()) so a dangling symlink at the target also counts as
        // occupied instead of being silently followed on create.
        if !entry.is_dir() && fs::symlink_metadata(&entry_path).is_ok() {
            return Err(AppError::AlreadyExists(entry_path.display().to_string()));
        }

        if !entry.is_dir() {
            // saturating: declared sizes are attacker-controlled u64s, so a
            // crafted archive could wrap the sum past 2^64 and slip under the
            // aggregate cap below.
            total_bytes = total_bytes.saturating_add(entry.size());
        }
        entry_paths.push((entry_path, entry.is_dir()));
    }

    // Aggregate zip-bomb guard, checked before any write. The per-entry cap
    // during extraction only stops a single entry inflating past its declared
    // size; an archive can still *declare* an exhaustive total across many
    // entries and fill the disk honestly.
    if total_bytes > max_total_bytes {
        return Err(AppError::Other(format!(
            "Archive declares {} bytes of uncompressed data, exceeding the {} byte extraction limit; refusing to extract",
            total_bytes, max_total_bytes
        )));
    }

    log::info!(
        "Extracting archive ({} entries, extract_here={})",
        zip.len(),
        extract_here
    );
    let mut tracker = ZipTracker::new(
        app,
        "unzip-progress",
        "Extraction cancelled",
        job_id,
        total_bytes,
        cancelled,
    );
    let result = (|| -> Result<(), AppError> {
        for (i, (entry_path, is_dir)) in entry_paths.iter().enumerate() {
            tracker.check_cancelled()?;
            let mut entry = zip
                .by_index(i)
                .map_err(|e| AppError::Other(format!("Failed to read ZIP entry: {}", e)))?;

            if *is_dir {
                fs::create_dir_all(entry_path)?;
                ensure_within(&canon_dest, entry_path)?;
            } else {
                if let Some(parent) = entry_path.parent() {
                    fs::create_dir_all(parent)?;
                    ensure_within(&canon_dest, parent)?;
                }
                // create_new: never follow a symlink planted at the target
                // between the pre-scan and this write, and never truncate a
                // file that appeared in that window.
                let mut outfile = fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(entry_path)?;
                // Stream in chunks so each one reports progress and observes
                // cancellation, instead of one opaque std::io::copy.
                // Cap output at the size declared in the central directory:
                // a zip bomb's entries inflate far past what they declare.
                let declared = entry.size();
                let mut written: u64 = 0;
                let mut buf = vec![0u8; 1024 * 1024];
                loop {
                    let n = entry.read(&mut buf)?;
                    if n == 0 {
                        break;
                    }
                    written += n as u64;
                    if written > declared {
                        return Err(AppError::Other(format!(
                            "ZIP entry expands past its declared size of {} bytes; refusing to extract",
                            declared
                        )));
                    }
                    std::io::Write::write_all(&mut outfile, &buf[..n])?;
                    tracker.advance(n as u64, entry_path)?;
                }
            }

            // Restore unix permissions (e.g. +x) stored in the archive
            #[cfg(unix)]
            if let Some(mode) = entry.unix_mode() {
                if mode != 0 {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = fs::set_permissions(entry_path, fs::Permissions::from_mode(mode));
                }
            }
        }
        Ok(())
    })();

    if let Err(e) = result {
        if extract_here {
            // Best-effort cleanup: the pre-scan guaranteed these files didn't
            // exist before, so anything present now was created by us.
            for (path, is_dir) in entry_paths.iter().rev() {
                if *is_dir {
                    let _ = fs::remove_dir(path); // only removes if empty
                } else {
                    let _ = fs::remove_file(path);
                }
            }
        }
        return Err(e);
    }

    Ok(())
}

fn add_file_to_zip(
    zip: &mut zip::ZipWriter<fs::File>,
    path: &Path,
    name: &str,
    options: FileOptions<()>,
    tracker: &mut ZipTracker,
) -> Result<(), AppError> {
    // Preserve unix permissions (e.g. +x) in the archive
    #[cfg(unix)]
    let options = {
        use std::os::unix::fs::PermissionsExt;
        match fs::metadata(path) {
            Ok(md) => options.unix_permissions(md.permissions().mode()),
            Err(_) => options,
        }
    };

    tracker.check_cancelled()?;
    zip.start_file(name, options)
        .map_err(|e| AppError::Other(format!("Failed to add file to ZIP: {}", e)))?;

    // Stream the file into the archive in chunks instead of buffering it in
    // memory; each chunk advances byte progress and observes cancellation.
    let mut file = fs::File::open(path)?;
    let mut buf = vec![0u8; 1024 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        std::io::Write::write_all(zip, &buf[..n])?;
        tracker.advance(n as u64, path)?;
    }

    Ok(())
}

fn add_directory_to_zip(
    zip: &mut zip::ZipWriter<fs::File>,
    dir: &Path,
    prefix: &str,
    options: FileOptions<()>,
    tracker: &mut ZipTracker,
) -> Result<(), AppError> {
    zip.add_directory(format!("{}/", prefix), options)
        .map_err(|e| AppError::Other(format!("Failed to add directory to ZIP: {}", e)))?;

    let entries = fs::read_dir(dir)?;

    for entry in entries.flatten() {
        let entry_path = entry.path();
        let entry_name = entry_name(&entry_path);
        let full_name = format!("{}/{}", prefix, entry_name);

        // Don't follow symlinks: following can recurse forever on cycles
        // and duplicate whole trees. DirEntry::file_type doesn't follow.
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            log::debug!("Skipping symlink in ZIP: {:?}", entry_path);
            continue;
        }

        if file_type.is_dir() {
            add_directory_to_zip(zip, &entry_path, &full_name, options, tracker)?;
        } else {
            add_file_to_zip(zip, &entry_path, &full_name, options, tracker)?;
        }
    }

    Ok(())
}

/// Find a unique path by appending (2), (3), etc. if needed. `base_name` is
/// the wire form of an existing file's stem.
fn find_unique_path(dir: &Path, base_name: &str, extension: &str) -> PathBuf {
    let base_name = crate::wire_path::decode_name(base_name)
        .unwrap_or_else(|_| std::borrow::Cow::Borrowed(base_name.as_ref()));
    let make_path = |suffix: &str| {
        let mut name = base_name.clone().into_owned();
        name.push(suffix);
        if !extension.is_empty() {
            name.push(".");
            name.push(extension);
        }
        dir.join(name)
    };

    let first = make_path("");
    if !first.exists() {
        return first;
    }

    for i in 2..=1000 {
        let path = make_path(&format!(" ({})", i));
        if !path.exists() {
            return path;
        }
    }

    make_path(" (overflow)")
}

/// Drive one archive job through the exact plan/execute path [`run`] uses,
/// without a lifetime owner. Tests own admission separately; this covers the
/// filesystem effect, cancellation and cleanup contract.
#[cfg(test)]
fn run_job_sync(
    app: Option<&dyn ProgressSink>,
    job: Job,
    job_id: Option<u64>,
) -> (Result<String, AppError>, bool) {
    let plan = job.select();
    let registration = match job_id
        .map(|id| registry_for(plan.request()).register(id))
        .transpose()
    {
        Ok(registration) => registration,
        Err(error) => return (Err(error), false),
    };
    let cancelled: Arc<AtomicBool> = registration
        .as_ref()
        .map(|registration| registration.flag())
        .unwrap_or_default();
    run_plan(&plan, app, job_id.unwrap_or(0), &cancelled)
}

#[cfg(test)]
fn compress_to_zip_sync(
    app: Option<&dyn ProgressSink>,
    paths: Vec<String>,
    job_id: Option<u64>,
) -> Result<String, AppError> {
    run_job_sync(app, Job::Compress(CompressRequest::new(paths)?), job_id).0
}

#[cfg(test)]
fn extract_archive_sync(
    app: Option<&dyn ProgressSink>,
    archive_path: String,
    extract_here: bool,
    job_id: Option<u64>,
) -> Result<String, AppError> {
    run_job_sync(
        app,
        Job::Extract {
            request: ExtractRequest::new(archive_path)?,
            here: extract_here,
        },
        job_id,
    )
    .0
}

#[cfg(test)]
#[path = "../test_support/archive_admission.rs"]
mod admission_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::FileKind;
    use std::sync::atomic::Ordering;
    use tempfile::tempdir;

    #[test]
    fn test_compress_and_extract() {
        let dir = tempdir().unwrap();
        let src_dir = dir.path().join("source");
        fs::create_dir(&src_dir).unwrap();
        fs::write(src_dir.join("hello.txt"), "hello world").unwrap();
        fs::create_dir(src_dir.join("sub")).unwrap();
        fs::write(src_dir.join("sub/nested.txt"), "nested content").unwrap();

        // Compress
        let zip_path =
            compress_to_zip_sync(None, vec![src_dir.to_string_lossy().to_string()], None).unwrap();
        assert!(PathBuf::from(&zip_path).exists());

        // Extract
        let dest = extract_archive_sync(None, zip_path, false, None).unwrap();
        let dest_path = PathBuf::from(&dest);
        assert!(dest_path.join("source/hello.txt").exists());
        assert!(dest_path.join("source/sub/nested.txt").exists());

        let content = fs::read_to_string(dest_path.join("source/hello.txt")).unwrap();
        assert_eq!(content, "hello world");
    }

    /// Every method an archive may use is listed and extracted (#2555).
    #[test]
    fn test_extracts_every_supported_compression_method() {
        use zip::CompressionMethod as Method;
        let content = "hello ".repeat(20);
        let mut archives: Vec<(&str, Vec<u8>)> = [
            ("stored", Method::Stored),
            ("deflated", Method::Deflated),
            ("bzip2", Method::Bzip2),
            ("zstd", Method::Zstd),
        ]
        .map(|(name, method)| {
            let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
            let options = zip::write::SimpleFileOptions::default().compression_method(method);
            zip.start_file("a.txt", options).unwrap();
            std::io::Write::write_all(&mut zip, content.as_bytes()).unwrap();
            (name, zip.finish().unwrap().into_inner())
        })
        .into();
        // Read only: Python's `zipfile` with `ZIP_LZMA` made it.
        let lzma = "504b03043f0002000e00000021002ffaf8481b0000007800000005000000612e74787409\
                    0405005d0000800000341949ee8de95a55762e2bfffffbc54000504b01023f033f000200\
                    0e00000021002ffaf8481b00000078000000050000000000000000000000800100000000\
                    612e747874504b05060000000001000100330000003e0000000000";
        archives.push(("lzma", hex::decode(lzma).unwrap()));
        for (name, bytes) in archives {
            let dir = tempfile::tempdir().unwrap();
            let archive = dir.path().join("a.zip");
            fs::write(&archive, bytes).unwrap();
            let listing = list_archive_contents_sync(&crate::wire_path::encode_path(&archive));
            assert_eq!(listing.unwrap().entries.len(), 1, "{name}");
            extract_entries(None, &archive, dir.path(), true, 0, None, u64::MAX).unwrap();
            let got = fs::read_to_string(dir.path().join("a.txt")).unwrap();
            assert_eq!(got, content, "{name}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn test_extract_rejects_symlinked_dir_escape() {
        // Zip contains data/inner.txt. At the destination, "data" is a
        // symlink pointing outside — extraction must refuse rather than
        // follow it and write outside the destination (zip-slip variant).
        let dir = tempdir().unwrap();
        let build = dir.path().join("build");
        fs::create_dir_all(build.join("data")).unwrap();
        fs::write(build.join("data/inner.txt"), "payload").unwrap();
        let zip_path = compress_to_zip_sync(
            None,
            vec![build.join("data").to_string_lossy().to_string()],
            None,
        )
        .unwrap();

        let dest = dir.path().join("dest");
        fs::create_dir(&dest).unwrap();
        let moved_zip = dest.join("data.zip");
        fs::rename(&zip_path, &moved_zip).unwrap();
        let outside = dir.path().join("outside");
        fs::create_dir(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, dest.join("data")).unwrap();

        let err = extract_archive_sync(None, moved_zip.to_string_lossy().to_string(), true, None)
            .unwrap_err();
        assert!(matches!(err, AppError::InvalidPath(_)), "got {err:?}");
        assert!(
            !outside.join("inner.txt").exists(),
            "extraction escaped the destination directory"
        );
    }

    #[cfg(unix)]
    #[test]
    fn test_extract_refuses_dangling_symlink_at_target() {
        // A dangling symlink occupying an entry's path must count as an
        // existing file, not be followed and created elsewhere.
        let dir = tempdir().unwrap();
        let build = dir.path().join("build");
        fs::create_dir(&build).unwrap();
        fs::write(build.join("hello.txt"), "hi").unwrap();
        let zip_path = compress_to_zip_sync(
            None,
            vec![build.join("hello.txt").to_string_lossy().to_string()],
            None,
        )
        .unwrap();

        let dest = dir.path().join("dest");
        fs::create_dir(&dest).unwrap();
        let moved_zip = dest.join("hello.zip");
        fs::rename(&zip_path, &moved_zip).unwrap();
        let target = dir.path().join("planted");
        std::os::unix::fs::symlink(&target, dest.join("hello.txt")).unwrap();

        let err = extract_archive_sync(None, moved_zip.to_string_lossy().to_string(), true, None)
            .unwrap_err();
        assert!(matches!(err, AppError::AlreadyExists(_)), "got {err:?}");
        assert!(!target.exists(), "write went through the planted symlink");
    }

    #[test]
    fn test_list_archive_contents_descends_into_sole_root_folder() {
        let dir = tempdir().unwrap();
        let src = dir.path().join("root");
        fs::create_dir(&src).unwrap();
        fs::write(src.join("readme.txt"), "hi").unwrap();
        fs::write(src.join("data.bin"), vec![0u8; 1234]).unwrap();
        fs::create_dir(src.join("nested")).unwrap();
        fs::write(src.join("nested/deep.txt"), "deep").unwrap();

        // Zipping the dir yields root/, root/readme.txt, root/nested/deep.txt
        // — the sole top-level item is the directory "root", so we descend
        // into it and show ITS contents, reporting root_folder = "root".
        let zip_path =
            compress_to_zip_sync(None, vec![src.to_string_lossy().to_string()], None).unwrap();
        let listing = list_archive_contents_sync(&zip_path).unwrap();
        assert_eq!(listing.root_folder.as_deref(), Some("root"));
        let names: Vec<&str> = listing.entries.iter().map(|e| e.name.as_str()).collect();
        // nested (dir) first, then files alphabetically.
        assert_eq!(names, vec!["nested", "data.bin", "readme.txt"]);
        let data = listing
            .entries
            .iter()
            .find(|e| e.name == "data.bin")
            .unwrap();
        assert!(matches!(data.kind, FileKind::File));
        assert_eq!(data.size, 1234);
        // Synthetic paths carry the descended prefix.
        assert!(data.path.ends_with("!/root/data.bin"));
        let nested = listing.entries.iter().find(|e| e.name == "nested").unwrap();
        assert!(matches!(nested.kind, FileKind::Directory));
    }

    #[test]
    fn test_list_archive_contents_descends_through_nested_single_folders() {
        // root/only/deep/{a.txt,b.txt} — each level above "deep" has a single
        // sub-directory, so descent continues until it reaches real content.
        let dir = tempdir().unwrap();
        let root = dir.path().join("root");
        let deep = root.join("only").join("deep");
        fs::create_dir_all(&deep).unwrap();
        fs::write(deep.join("a.txt"), "a").unwrap();
        fs::write(deep.join("b.txt"), "b").unwrap();

        let zip_path =
            compress_to_zip_sync(None, vec![root.to_string_lossy().to_string()], None).unwrap();
        let listing = list_archive_contents_sync(&zip_path).unwrap();
        assert_eq!(listing.root_folder.as_deref(), Some("root/only/deep"));
        let names: Vec<&str> = listing.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec!["a.txt", "b.txt"]);
        let a = listing.entries.iter().find(|e| e.name == "a.txt").unwrap();
        assert!(a.path.ends_with("!/root/only/deep/a.txt"));
    }

    #[test]
    fn test_list_archive_contents_multiple_top_level_no_descent() {
        let dir = tempdir().unwrap();
        let src = dir.path().join("root");
        fs::create_dir(&src).unwrap();
        fs::write(src.join("readme.txt"), "hi").unwrap();
        fs::write(src.join("data.bin"), vec![0u8; 1234]).unwrap();
        fs::create_dir(src.join("nested")).unwrap();
        fs::write(src.join("nested/deep.txt"), "deep").unwrap();

        // Zip the files/dir directly → multiple top-level entries → no descent.
        let files = vec![
            src.join("readme.txt").to_string_lossy().to_string(),
            src.join("data.bin").to_string_lossy().to_string(),
            src.join("nested").to_string_lossy().to_string(),
        ];
        let zip = compress_to_zip_sync(None, files, None).unwrap();
        let listing = list_archive_contents_sync(&zip).unwrap();
        assert_eq!(listing.root_folder, None);
        let names: Vec<&str> = listing.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec!["nested", "data.bin", "readme.txt"]);
        let nested = listing.entries.iter().find(|e| e.name == "nested").unwrap();
        assert!(nested.path.ends_with("!/nested"));
    }

    #[test]
    fn test_list_archive_contents_single_top_level_file_no_descent() {
        // A lone top-level *file* (not a folder) must not trigger descent.
        let dir = tempdir().unwrap();
        let f = dir.path().join("solo.txt");
        fs::write(&f, "hi").unwrap();
        let zip = compress_to_zip_sync(None, vec![f.to_string_lossy().to_string()], None).unwrap();
        let listing = list_archive_contents_sync(&zip).unwrap();
        assert_eq!(listing.root_folder, None);
        assert_eq!(listing.entries.len(), 1);
        assert_eq!(listing.entries[0].name, "solo.txt");
    }

    #[test]
    fn test_list_archive_contents_missing_file() {
        let err = list_archive_contents_sync("/no/such/archive.zip").expect_err("must error");
        assert!(matches!(err, AppError::NotFound(_)));
    }

    #[test]
    fn test_cancelled_compress_fails_and_removes_partial_zip() {
        let dir = tempdir().unwrap();
        let src_dir = dir.path().join("source");
        fs::create_dir(&src_dir).unwrap();
        // Multi-chunk file so cancellation is observed mid-write.
        fs::write(src_dir.join("big.bin"), vec![0u8; 3 * 1024 * 1024]).unwrap();

        let job_id = 999_001;
        // Cancel before the command registers, exactly as a client can: the
        // registry's tombstone makes the job start already cancelled.
        COMPRESS_TASKS.cancel(job_id);

        let (result, touched) = run_job_sync(
            None,
            Job::Compress(
                CompressRequest::new(vec![src_dir.to_string_lossy().to_string()]).unwrap(),
            ),
            Some(job_id),
        );
        let err = result.expect_err("cancelled compression must fail");
        assert!(err.to_string().contains("cancelled"));
        // The partial archive was removed, so nothing became visible.
        assert!(!touched);
        assert!(!dir.path().join("source.zip").exists());
        COMPRESS_TASKS.cleanup(job_id);
    }

    #[test]
    fn test_cancelled_extract_aborts_without_writing() {
        let dir = tempdir().unwrap();
        let src_dir = dir.path().join("source");
        fs::create_dir(&src_dir).unwrap();
        fs::write(src_dir.join("big.bin"), vec![0u8; 3 * 1024 * 1024]).unwrap();
        let zip_path =
            compress_to_zip_sync(None, vec![src_dir.to_string_lossy().to_string()], None).unwrap();

        let job_id = 999_002;
        let flag = EXTRACT_TASKS.start_with_id(job_id).unwrap();
        flag.store(true, Ordering::Relaxed);

        // Bypass extract_archive_sync's own duplicate registration and drive
        // extract_entries directly with the pre-cancelled flag. With
        // extract_here=true, extract_entries owns best-effort cleanup.
        let dest = dir.path().join("out");
        fs::create_dir_all(&dest).unwrap();
        let err = extract_entries(
            None,
            Path::new(&zip_path),
            &dest,
            true,
            job_id,
            Some(&flag),
            MAX_EXTRACT_TOTAL_BYTES,
        )
        .expect_err("cancelled extraction must fail");
        assert!(err.to_string().contains("cancelled"));
        // Aborted before writing anything.
        assert!(!dest.join("source/big.bin").exists());
        EXTRACT_TASKS.cleanup(job_id);
    }

    #[test]
    fn test_extract_refuses_archive_declaring_more_than_total_cap() {
        // An archive whose entries together declare more output than the
        // aggregate cap must be refused during the pre-scan, before any
        // write. The cap is injected small here so the test doesn't need a
        // real 100 GiB archive; the production call site passes
        // MAX_EXTRACT_TOTAL_BYTES through the same parameter.
        let dir = tempdir().unwrap();
        let src_dir = dir.path().join("source");
        fs::create_dir(&src_dir).unwrap();
        fs::write(src_dir.join("a.bin"), vec![0u8; 4096]).unwrap();
        fs::write(src_dir.join("b.bin"), vec![0u8; 4096]).unwrap();
        let zip_path =
            compress_to_zip_sync(None, vec![src_dir.to_string_lossy().to_string()], None).unwrap();

        let dest = dir.path().join("out");
        fs::create_dir_all(&dest).unwrap();
        // Each entry is under this cap; only the aggregate exceeds it.
        let err = extract_entries(None, Path::new(&zip_path), &dest, true, 0, None, 6000)
            .expect_err("archive declaring more than the cap must be refused");
        assert!(err.to_string().contains("extraction limit"), "got {err:?}");
        // Refused before writing anything.
        assert!(!dest.join("source").exists());
        assert!(!dest.join("source/a.bin").exists());
    }

    #[test]
    fn test_estimate_total_bytes_matches_file_sizes() {
        let dir = tempdir().unwrap();
        let src_dir = dir.path().join("source");
        fs::create_dir(&src_dir).unwrap();
        fs::write(src_dir.join("a.txt"), vec![1u8; 1000]).unwrap();
        fs::create_dir(src_dir.join("sub")).unwrap();
        fs::write(src_dir.join("sub/b.txt"), vec![2u8; 500]).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(src_dir.join("a.txt"), src_dir.join("link.txt")).unwrap();

        let total = estimate_total_bytes(std::slice::from_ref(&src_dir));
        assert_eq!(total, 1500, "symlinks must not count toward total");
    }

    #[test]
    fn test_extract_here_refuses_to_overwrite_existing_file() {
        let dir = tempdir().unwrap();
        let src_dir = dir.path().join("source");
        fs::create_dir(&src_dir).unwrap();
        fs::write(src_dir.join("a.txt"), "from archive").unwrap();
        fs::write(src_dir.join("b.txt"), "also from archive").unwrap();

        let zip_path =
            compress_to_zip_sync(None, vec![src_dir.to_string_lossy().to_string()], None).unwrap();

        // Extract into a separate dir where "source/b.txt" already exists
        let target = dir.path().join("target");
        fs::create_dir_all(target.join("source")).unwrap();
        fs::write(target.join("source/b.txt"), "precious user data").unwrap();
        let moved_zip = target.join("archive.zip");
        fs::rename(&zip_path, &moved_zip).unwrap();

        let result =
            extract_archive_sync(None, moved_zip.to_string_lossy().to_string(), true, None);
        let err = result.expect_err("conflicting extraction must fail");
        assert!(
            err.to_string().contains("b.txt"),
            "error should name the conflicting path, got: {}",
            err
        );

        // Pre-scan must fail before writing anything: a.txt was never created
        // and the existing file is untouched.
        assert!(!target.join("source/a.txt").exists());
        assert_eq!(
            fs::read_to_string(target.join("source/b.txt")).unwrap(),
            "precious user data"
        );
    }

    #[cfg(unix)]
    #[test]
    fn test_compress_skips_symlinks() {
        let dir = tempdir().unwrap();
        let src_dir = dir.path().join("source");
        fs::create_dir(&src_dir).unwrap();
        fs::write(src_dir.join("real.txt"), "real").unwrap();
        // Symlink cycle: source/loop -> source
        std::os::unix::fs::symlink(&src_dir, src_dir.join("loop")).unwrap();

        let zip_path =
            compress_to_zip_sync(None, vec![src_dir.to_string_lossy().to_string()], None).unwrap();

        let dest = extract_archive_sync(None, zip_path, false, None).unwrap();
        let dest_path = PathBuf::from(&dest);
        assert!(dest_path.join("source/real.txt").exists());
        assert!(
            !dest_path.join("source/loop").exists(),
            "symlink should be skipped"
        );
    }

    #[cfg(unix)]
    #[test]
    fn test_extract_restores_unix_mode() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempdir().unwrap();
        let src_dir = dir.path().join("source");
        fs::create_dir(&src_dir).unwrap();
        let script = src_dir.join("run.sh");
        fs::write(&script, "#!/bin/sh\necho hi\n").unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();

        let zip_path =
            compress_to_zip_sync(None, vec![src_dir.to_string_lossy().to_string()], None).unwrap();
        let dest = extract_archive_sync(None, zip_path, false, None).unwrap();

        let extracted = PathBuf::from(&dest).join("source/run.sh");
        let mode = fs::metadata(&extracted).unwrap().permissions().mode();
        assert_eq!(
            mode & 0o111,
            0o111,
            "executable bits should survive extraction"
        );
    }
}
