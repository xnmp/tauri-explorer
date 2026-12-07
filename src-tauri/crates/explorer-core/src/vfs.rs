//! Virtual Filesystem (`Vfs`) seam: OS-fast `OsVfs` + deterministic `MemoryVfs` (#2007).
//!
//! `OsVfs` uses raw `getdents64` + parallel `fstatat(dir_fd, ...)` on Linux to scan
//! directly into a contiguous [`DirArena`] without per-entry `PathBuf` or `String`
//! allocations, and falls back to parallel `read_dir` + `symlink_metadata` on other OSes.
//! `MemoryVfs` enables deterministic sub-millisecond unit testing of watch, refresh,
//! reconciliation, and delta invariants.

use crate::dir_arena::{DirArena, DirArenaBuilder};
#[cfg(target_os = "linux")]
use crate::dir_arena::{FLAG_DIRECTORY, FLAG_GIT_REPO, FLAG_STATED, FLAG_SYMLINK, MTIME_UNKNOWN};
use crate::error::CoreError;
use crate::wire_path;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
#[cfg(not(target_os = "linux"))]
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
#[cfg(not(target_os = "linux"))]
use std::time::UNIX_EPOCH;

const MAX_SCAN_ERROR_SAMPLES: usize = 3;

/// Bounded per-scan error diagnostics (matching `files::dir_listing`).
#[derive(Debug, Default, Clone)]
pub struct ScanDiagnostics {
    pub error_count: usize,
    pub samples: Vec<String>,
}

impl ScanDiagnostics {
    pub fn record(&mut self, error: impl std::fmt::Display) {
        self.error_count += 1;
        if self.samples.len() < MAX_SCAN_ERROR_SAMPLES {
            self.samples.push(error.to_string());
        }
    }

    pub fn merge(&mut self, mut other: Self) {
        self.error_count += other.error_count;
        let capacity = MAX_SCAN_ERROR_SAMPLES.saturating_sub(self.samples.len());
        let take = capacity.min(other.samples.len());
        self.samples.extend(other.samples.drain(..take));
    }
}

/// Whether `scan_dir` eagerly stats every entry or defers non-symlink `stat` calls
/// until requested by viewport hydration (Name sort fast path).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScanMode {
    /// Stat every entry in parallel (required when shipping full TEL1 or sorting by Size/Modified).
    Full,
    /// Read directory entries via `getdents64` (`d_type`) and stat ONLY symlinks / `DT_UNKNOWN`
    /// during scan; call [`OsVfs::hydrate_indices`] for visible viewport rows.
    LazyName,
}

/// Optional git-repository validation hook (injected by `explorer-tauri` using `git2`
/// so `explorer-core` stays free of `git2` / C dependencies).
pub type GitRepoValidator = Arc<dyn Fn(&Path) -> bool + Send + Sync>;

/// Native scan phases reported to an optional observer (e.g. slow-load traces #1022).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScanPhase {
    RootMetadata,
    ReadDir,
    EntryMetadata,
}

/// Optional scan-phase callback so hosts can time `RootMetadata`, `ReadDir`, and
/// `EntryMetadata` accurately without coupling `explorer-core` to host diagnostics.
pub type ScanPhaseObserver = Arc<dyn Fn(ScanPhase) + Send + Sync>;

/// Options controlling a directory scan.
#[derive(Clone)]
pub struct ScanOptions {
    pub mode: ScanMode,
    pub probe_git_repos: bool,
    pub git_repo_validator: Option<GitRepoValidator>,
    pub phase_observer: Option<ScanPhaseObserver>,
}

impl Default for ScanOptions {
    fn default() -> Self {
        Self {
            mode: ScanMode::Full,
            probe_git_repos: true,
            git_repo_validator: None,
            phase_observer: None,
        }
    }
}

impl ScanOptions {
    #[inline]
    fn notify_phase(&self, phase: ScanPhase) {
        if let Some(observer) = &self.phase_observer {
            observer(phase);
        }
    }
}

/// Filesystem abstraction for `explorer-core`.
pub trait Vfs: Send + Sync {
    /// Scan `dir_path_wire` into a contiguous [`DirArena`].
    fn scan_dir(
        &self,
        dir_path_wire: &str,
        options: &ScanOptions,
    ) -> Result<(DirArena, ScanDiagnostics), CoreError>;

    /// Hydrate metadata (`size`, `mtime`, `is_git_repo`, `symlink_target`) for a subset of
    /// indices in a lazily scanned [`DirArena`].
    fn hydrate_indices(
        &self,
        arena: &mut DirArena,
        indices: &[u32],
        options: &ScanOptions,
    ) -> Result<(), CoreError>;
}

/// Production OS filesystem implementation.
#[derive(Debug, Default, Clone, Copy)]
pub struct OsVfs;

impl Vfs for OsVfs {
    fn scan_dir(
        &self,
        dir_path_wire: &str,
        options: &ScanOptions,
    ) -> Result<(DirArena, ScanDiagnostics), CoreError> {
        let dir_path = wire_path::decode(dir_path_wire)?.into_owned();
        options.notify_phase(ScanPhase::RootMetadata);
        let metadata = fs::metadata(&dir_path).map_err(|error| {
            std::io::Error::new(
                error.kind(),
                format!("{}: {error}", wire_path::lossy(dir_path_wire)),
            )
        })?;
        if !metadata.is_dir() {
            return Err(CoreError::InvalidPath(format!(
                "Not a directory: {}",
                wire_path::lossy(dir_path_wire)
            )));
        }

        #[cfg(target_os = "linux")]
        {
            scan_linux_getdents(&dir_path, dir_path_wire, options)
        }
        #[cfg(not(target_os = "linux"))]
        {
            scan_portable(&dir_path, dir_path_wire, options)
        }
    }

    fn hydrate_indices(
        &self,
        arena: &mut DirArena,
        indices: &[u32],
        options: &ScanOptions,
    ) -> Result<(), CoreError> {
        if indices.is_empty() {
            return Ok(());
        }
        let dir_path = wire_path::decode(arena.dir_path_wire())?.into_owned();

        #[cfg(target_os = "linux")]
        {
            hydrate_linux_fstatat(&dir_path, arena, indices, options)
        }
        #[cfg(not(target_os = "linux"))]
        {
            hydrate_portable(&dir_path, arena, indices, options)
        }
    }
}

fn check_git_repo(entry_path: &Path, options: &ScanOptions) -> bool {
    if !options.probe_git_repos {
        return false;
    }
    if !entry_path.join(".git").exists() {
        return false;
    }
    match &options.git_repo_validator {
        Some(validate) => validate(entry_path),
        None => true,
    }
}

#[cfg(target_os = "linux")]
fn open_dir_fd_retry(c_dir: &std::ffi::CStr) -> Result<OwnedFd, std::io::Error> {
    loop {
        // SAFETY: `c_dir` is a valid NUL-terminated path; fd is wrapped in `OwnedFd` immediately.
        let raw_fd = unsafe {
            libc::open(
                c_dir.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
            )
        };
        if raw_fd >= 0 {
            return Ok(OwnedFd(raw_fd));
        }
        let err = std::io::Error::last_os_error();
        if err.kind() != std::io::ErrorKind::Interrupted {
            return Err(err);
        }
    }
}

#[cfg(target_os = "linux")]
unsafe fn fstatat_retry(
    dir_fd: libc::c_int,
    name: *const libc::c_char,
    st: &mut libc::stat,
    flags: libc::c_int,
) -> libc::c_int {
    loop {
        let rc = unsafe { libc::fstatat(dir_fd, name, st, flags) };
        if rc == 0 || std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
            return rc;
        }
    }
}

#[cfg(target_os = "linux")]
fn scan_linux_getdents(
    dir_path: &Path,
    dir_path_wire: &str,
    options: &ScanOptions,
) -> Result<(DirArena, ScanDiagnostics), CoreError> {
    use rayon::prelude::*;
    use std::ffi::{CStr, CString};
    use std::os::unix::ffi::OsStrExt;

    options.notify_phase(ScanPhase::ReadDir);
    let c_dir = CString::new(dir_path.as_os_str().as_bytes())
        .map_err(|_| CoreError::InvalidPath("Directory path contains interior NUL".into()))?;
    let dir_fd = open_dir_fd_retry(&c_dir)?;

    let mut names = Vec::with_capacity(64 * 1024);
    let mut offsets = Vec::with_capacity(1024);
    let mut lens = Vec::with_capacity(1024);
    let mut dtypes = Vec::with_capacity(1024);
    // 8-byte aligned 256 KiB buffer for `struct linux_dirent64`.
    let mut aligned_buf = vec![0u64; 32 * 1024];

    loop {
        let buf_ptr = aligned_buf.as_mut_ptr() as *mut u8;
        let buf_len = aligned_buf.len() * std::mem::size_of::<u64>();
        let nread = loop {
            // SAFETY: `dir_fd.0` is an open directory descriptor and `aligned_buf` is valid writable memory.
            let r = unsafe { libc::syscall(libc::SYS_getdents64, dir_fd.0, buf_ptr, buf_len) };
            if r >= 0 || std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
                break r;
            }
        };
        if nread < 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        if nread == 0 {
            break;
        }
        let nread = nread as usize;
        // SAFETY: `nread <= buf_len` bytes were written by `getdents64`.
        let buf = unsafe { std::slice::from_raw_parts(buf_ptr as *const u8, nread.min(buf_len)) };
        let mut pos = 0usize;
        while pos + 19 < buf.len() {
            // `struct linux_dirent64`: d_ino (8), d_off (8), d_reclen (2), d_type (1), d_name (...)
            let reclen = u16::from_ne_bytes([buf[pos + 16], buf[pos + 17]]) as usize;
            if reclen < 20 || pos.checked_add(reclen).is_none_or(|end| end > buf.len()) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!("malformed linux_dirent64 record (reclen={reclen})"),
                )
                .into());
            }
            let dtype = buf[pos + 18];
            let name_slice = &buf[pos + 19..pos + reclen];
            let Ok(c_name) = CStr::from_bytes_until_nul(name_slice) else {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "unterminated d_name in linux_dirent64 record",
                )
                .into());
            };
            let nb = c_name.to_bytes();
            if !(nb == b"." || nb == b"..") {
                let off = names.len() as u32;
                let clamped = nb.len().min(u16::MAX as usize);
                names.extend_from_slice(&nb[..clamped]);
                names.push(0);
                offsets.push(off);
                lens.push(clamped as u16);
                dtypes.push(dtype);
            }
            pos += reclen;
        }
    }

    options.notify_phase(ScanPhase::EntryMetadata);
    let n = offsets.len();
    let mut flags = vec![0u8; n];
    let mut sizes = vec![0u64; n];
    let mut mtimes = vec![MTIME_UNKNOWN; n];
    let mut mtime_nanos = vec![0u32; n];
    let mut diagnostics = ScanDiagnostics::default();
    let mut symlink_targets: Vec<(u32, Box<str>)> = Vec::new();

    match options.mode {
        ScanMode::LazyName => {
            let mut st: libc::stat = unsafe { std::mem::zeroed() };
            for i in 0..n {
                let dt = dtypes[i];
                if dt == libc::DT_DIR {
                    flags[i] = FLAG_DIRECTORY;
                } else if dt == libc::DT_LNK {
                    let cptr =
                        unsafe { names.as_ptr().add(offsets[i] as usize) as *const libc::c_char };
                    let mut f = FLAG_SYMLINK;
                    if unsafe { fstatat_retry(dir_fd.0, cptr, &mut st, 0) } == 0
                        && (st.st_mode & libc::S_IFMT) == libc::S_IFDIR
                    {
                        f |= FLAG_DIRECTORY;
                    }
                    flags[i] = f;
                } else if dt == libc::DT_UNKNOWN {
                    let cptr =
                        unsafe { names.as_ptr().add(offsets[i] as usize) as *const libc::c_char };
                    if unsafe { fstatat_retry(dir_fd.0, cptr, &mut st, libc::AT_SYMLINK_NOFOLLOW) }
                        == 0
                    {
                        let mode = st.st_mode & libc::S_IFMT;
                        if mode == libc::S_IFDIR {
                            flags[i] = FLAG_DIRECTORY;
                        } else if mode == libc::S_IFLNK {
                            let mut f = FLAG_SYMLINK;
                            if unsafe { fstatat_retry(dir_fd.0, cptr, &mut st, 0) } == 0
                                && (st.st_mode & libc::S_IFMT) == libc::S_IFDIR
                            {
                                f |= FLAG_DIRECTORY;
                            }
                            flags[i] = f;
                        }
                    }
                }
            }
        }
        ScanMode::Full => {
            let fd = dir_fd.0;
            let names_ref: &[u8] = &names;
            let offsets_ref: &[u32] = &offsets;
            let lens_ref: &[u16] = &lens;

            struct StatRowOutcome {
                flags: u8,
                size: u64,
                mtime: i64,
                mtime_nanos: u32,
                symlink_target: Option<Box<str>>,
                error: Option<String>,
            }

            // Parallel `fstatat(dir_fd, name, AT_SYMLINK_NOFOLLOW)` across rayon threads.
            let results: Vec<StatRowOutcome> = (0..n)
                .into_par_iter()
                .map(|i| {
                    let off = offsets_ref[i] as usize;
                    let len = lens_ref[i] as usize;
                    let cptr = unsafe { names_ref.as_ptr().add(off) as *const libc::c_char };
                    let mut st: libc::stat = unsafe { std::mem::zeroed() };
                    let rc = unsafe { fstatat_retry(fd, cptr, &mut st, libc::AT_SYMLINK_NOFOLLOW) };
                    if rc != 0 {
                        let err = std::io::Error::last_os_error();
                        let encoded = wire_path::encode_bytes(&names_ref[off..off + len]);
                        let name_lossy = wire_path::lossy(&encoded);
                        return StatRowOutcome {
                            flags: 0,
                            size: 0,
                            mtime: MTIME_UNKNOWN,
                            mtime_nanos: 0,
                            symlink_target: None,
                            error: Some(format!("metadata error for {name_lossy}: {err}")),
                        };
                    }
                    let is_symlink = (st.st_mode & libc::S_IFMT) == libc::S_IFLNK;
                    let mut effective_st = st;
                    if is_symlink {
                        let mut target_st: libc::stat = unsafe { std::mem::zeroed() };
                        if unsafe { fstatat_retry(fd, cptr, &mut target_st, 0) } == 0 {
                            effective_st = target_st;
                        }
                    }
                    let is_dir = (effective_st.st_mode & libc::S_IFMT) == libc::S_IFDIR;
                    let is_git_repo = if is_dir && options.probe_git_repos {
                        let child_os = std::ffi::OsStr::from_bytes(&names_ref[off..off + len]);
                        check_git_repo(&dir_path.join(child_os), options)
                    } else {
                        false
                    };
                    let symlink_target = if is_symlink {
                        let child_os = std::ffi::OsStr::from_bytes(&names_ref[off..off + len]);
                        fs::read_link(dir_path.join(child_os))
                            .ok()
                            .map(|t| wire_path::encode_path(&t).into_owned().into_boxed_str())
                    } else {
                        None
                    };
                    let mut f = FLAG_STATED;
                    if is_dir {
                        f |= FLAG_DIRECTORY;
                    }
                    if is_symlink {
                        f |= FLAG_SYMLINK;
                    }
                    if is_git_repo {
                        f |= FLAG_GIT_REPO;
                    }
                    let sz = if is_dir {
                        0
                    } else {
                        u64::try_from(effective_st.st_size).unwrap_or(0)
                    };
                    StatRowOutcome {
                        flags: f,
                        size: sz,
                        mtime: effective_st.st_mtime,
                        mtime_nanos: stat_mtime_nanos(&effective_st),
                        symlink_target,
                        error: None,
                    }
                })
                .collect();

            // Compact out entries that failed `fstatat` while keeping successful ones.
            let mut failed_any = false;
            for (i, row) in results.into_iter().enumerate() {
                if let Some(msg) = row.error {
                    diagnostics.record(msg);
                    failed_any = true;
                    continue;
                }
                flags[i] = row.flags;
                sizes[i] = row.size;
                mtimes[i] = row.mtime;
                mtime_nanos[i] = row.mtime_nanos;
                if let Some(t) = row.symlink_target {
                    symlink_targets.push((i as u32, t));
                }
            }
            if failed_any {
                let mut builder = DirArenaBuilder::with_capacity(dir_path_wire.to_owned(), n);
                let mut targets_map: BTreeMap<u32, String> = symlink_targets
                    .into_iter()
                    .map(|(idx, s)| (idx, s.into_string()))
                    .collect();
                for i in 0..n {
                    if flags[i] & FLAG_STATED == 0 {
                        continue;
                    }
                    let off = offsets[i] as usize;
                    let len = lens[i] as usize;
                    builder.push(
                        &names[off..off + len],
                        flags[i] & FLAG_DIRECTORY != 0,
                        flags[i] & FLAG_SYMLINK != 0,
                        flags[i] & FLAG_GIT_REPO != 0,
                        true,
                        None,
                        sizes[i],
                        (mtimes[i] != MTIME_UNKNOWN).then_some(mtimes[i]),
                        mtime_nanos[i],
                        targets_map.remove(&(i as u32)),
                    );
                }
                return Ok((builder.build(), diagnostics));
            }
        }
    }

    let arena = DirArena::from_raw_parts(
        dir_path_wire.to_owned(),
        names,
        offsets,
        lens,
        flags,
        sizes,
        mtimes,
        mtime_nanos,
        symlink_targets,
    );
    Ok((arena, diagnostics))
}

#[cfg(target_os = "linux")]
fn hydrate_linux_fstatat(
    dir_path: &Path,
    arena: &mut DirArena,
    indices: &[u32],
    options: &ScanOptions,
) -> Result<(), CoreError> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    let c_dir = CString::new(dir_path.as_os_str().as_bytes())
        .map_err(|_| CoreError::InvalidPath("Directory path contains interior NUL".into()))?;
    let dir_fd = open_dir_fd_retry(&c_dir)?;
    let mut st: libc::stat = unsafe { std::mem::zeroed() };

    for &idx_u32 in indices {
        let i = idx_u32 as usize;
        if i >= arena.len() || arena.row_unchecked(idx_u32).is_stated() {
            continue;
        }
        let cptr = arena.name_cstr_ptr(i);
        if unsafe { fstatat_retry(dir_fd.0, cptr, &mut st, libc::AT_SYMLINK_NOFOLLOW) } != 0 {
            continue;
        }
        let is_symlink = (st.st_mode & libc::S_IFMT) == libc::S_IFLNK;
        let mut eff = st;
        if is_symlink {
            let mut target_st: libc::stat = unsafe { std::mem::zeroed() };
            if unsafe { fstatat_retry(dir_fd.0, cptr, &mut target_st, 0) } == 0 {
                eff = target_st;
            }
        }
        let is_dir = (eff.st_mode & libc::S_IFMT) == libc::S_IFDIR;
        let name_copy = arena.name_bytes(i).to_vec();
        let child_path = dir_path.join(std::ffi::OsStr::from_bytes(&name_copy));
        let is_git_repo = is_dir && check_git_repo(&child_path, options);
        let symlink_target = if is_symlink {
            fs::read_link(&child_path)
                .ok()
                .map(|t| wire_path::encode_path(&t).into_owned())
        } else {
            None
        };
        let sz = if is_dir {
            0
        } else {
            u64::try_from(eff.st_size).unwrap_or(0)
        };
        arena.update_entry_metadata(
            i,
            is_dir,
            is_symlink,
            is_git_repo,
            sz,
            Some(eff.st_mtime),
            stat_mtime_nanos(&eff),
            symlink_target,
        );
    }
    Ok(())
}

/// A `stat`'s nanoseconds past `st_mtime`, as stored in the arena.
#[cfg(target_os = "linux")]
fn stat_mtime_nanos(st: &libc::stat) -> u32 {
    u32::try_from(st.st_mtime_nsec).unwrap_or(0)
}

#[cfg(target_os = "linux")]
struct OwnedFd(libc::c_int);

#[cfg(target_os = "linux")]
impl Drop for OwnedFd {
    fn drop(&mut self) {
        unsafe {
            libc::close(self.0);
        }
    }
}

/// Whole epoch seconds, floored, and the nanoseconds past them.
#[cfg(not(target_os = "linux"))]
fn system_time_to_epoch(t: std::time::SystemTime) -> Option<(i64, u32)> {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => Some((i64::try_from(d.as_secs()).ok()?, d.subsec_nanos())),
        Err(e) => {
            let d = e.duration();
            let secs = i64::try_from(d.as_secs()).ok()?;
            // Floor negative sub-second timestamps toward -infinity so formatting matches
            // DateTime; the nanoseconds then count forward from that floor.
            let nanos = d.subsec_nanos();
            let extra = i64::from(nanos > 0);
            let floored = secs.checked_add(extra)?.checked_neg()?;
            Some((floored, if nanos > 0 { 1_000_000_000 - nanos } else { 0 }))
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn raw_name_bytes(name: &std::ffi::OsStr) -> Vec<u8> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        name.as_bytes().to_vec()
    }
    #[cfg(not(unix))]
    {
        #[allow(clippy::disallowed_methods)]
        {
            name.to_string_lossy().into_owned().into_bytes()
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn scan_portable(
    dir_path: &Path,
    dir_path_wire: &str,
    options: &ScanOptions,
) -> Result<(DirArena, ScanDiagnostics), CoreError> {
    use rayon::prelude::*;

    options.notify_phase(ScanPhase::ReadDir);
    let mut diagnostics = ScanDiagnostics::default();
    let mut paths: Vec<PathBuf> = Vec::new();
    for entry_res in fs::read_dir(dir_path)? {
        match entry_res {
            Ok(entry) => paths.push(entry.path()),
            Err(error) => diagnostics.record(format!("walk error: {error}")),
        }
    }
    options.notify_phase(ScanPhase::EntryMetadata);

    struct RawEntry {
        name_bytes: Vec<u8>,
        is_dir: bool,
        is_symlink: bool,
        is_git_repo: bool,
        size: u64,
        mtime: Option<(i64, u32)>,
        symlink_target: Option<String>,
    }

    let (items, meta_diag) = paths
        .par_iter()
        .fold(
            || (Vec::<RawEntry>::new(), ScanDiagnostics::default()),
            |(mut acc, mut diag), path| {
                match fs::symlink_metadata(path) {
                    Ok(sym_meta) => {
                        let is_symlink = sym_meta.file_type().is_symlink();
                        let resolved = if is_symlink {
                            fs::metadata(path).ok()
                        } else {
                            None
                        };
                        let eff = resolved.as_ref().unwrap_or(&sym_meta);
                        let is_dir = eff.is_dir() || (is_symlink && fs::read_dir(path).is_ok());
                        let is_git_repo = is_dir && check_git_repo(path, options);
                        let size = if is_dir { 0 } else { eff.len() };
                        let mtime = eff.modified().ok().and_then(system_time_to_epoch);
                        let symlink_target = if is_symlink {
                            fs::read_link(path)
                                .ok()
                                .map(|t| wire_path::encode_path(&t).into_owned())
                        } else {
                            None
                        };
                        let name_bytes = path.file_name().map(raw_name_bytes).unwrap_or_default();
                        acc.push(RawEntry {
                            name_bytes,
                            is_dir,
                            is_symlink,
                            is_git_repo,
                            size,
                            mtime,
                            symlink_target,
                        });
                    }
                    Err(error) => {
                        let encoded = wire_path::encode_path(path);
                        let disp = wire_path::lossy(&encoded);
                        diag.record(format!("metadata error for {disp}: {error}"));
                    }
                }
                (acc, diag)
            },
        )
        .reduce(
            || (Vec::new(), ScanDiagnostics::default()),
            |(mut a, mut da), (mut b, db)| {
                a.append(&mut b);
                da.merge(db);
                (a, da)
            },
        );
    diagnostics.merge(meta_diag);

    let mut builder = DirArenaBuilder::with_capacity(dir_path_wire.to_owned(), items.len());
    for item in items {
        builder.push(
            &item.name_bytes,
            item.is_dir,
            item.is_symlink,
            item.is_git_repo,
            true,
            None,
            item.size,
            item.mtime.map(|(secs, _)| secs),
            item.mtime.map_or(0, |(_, nanos)| nanos),
            item.symlink_target,
        );
    }
    Ok((builder.build(), diagnostics))
}

#[cfg(not(target_os = "linux"))]
fn hydrate_portable(
    dir_path: &Path,
    arena: &mut DirArena,
    indices: &[u32],
    options: &ScanOptions,
) -> Result<(), CoreError> {
    for &idx_u32 in indices {
        let i = idx_u32 as usize;
        if i >= arena.len() || arena.row_unchecked(idx_u32).is_stated() {
            continue;
        }
        let name = arena.row_unchecked(idx_u32).name_wire().into_owned();
        let Ok(os_name) = wire_path::decode_name(&name) else {
            continue;
        };
        let path = dir_path.join::<&std::ffi::OsStr>(os_name.as_ref());
        let Ok(sym_meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        let is_symlink = sym_meta.file_type().is_symlink();
        let resolved = if is_symlink {
            fs::metadata(&path).ok()
        } else {
            None
        };
        let eff = resolved.as_ref().unwrap_or(&sym_meta);
        let is_dir = eff.is_dir() || (is_symlink && fs::read_dir(&path).is_ok());
        let is_git_repo = is_dir && check_git_repo(&path, options);
        let size = if is_dir { 0 } else { eff.len() };
        let mtime = eff.modified().ok().and_then(system_time_to_epoch);
        let symlink_target = if is_symlink {
            fs::read_link(&path)
                .ok()
                .map(|t| wire_path::encode_path(&t).into_owned())
        } else {
            None
        };
        arena.update_entry_metadata(
            i,
            is_dir,
            is_symlink,
            is_git_repo,
            size,
            mtime.map(|(secs, _)| secs),
            mtime.map_or(0, |(_, nanos)| nanos),
            symlink_target,
        );
    }
    Ok(())
}

// ============================================================================
// Deterministic in-memory Vfs (`MemoryVfs`) for headless core unit tests
// ============================================================================

#[derive(Debug, Clone)]
pub struct MemoryEntry {
    pub name: String,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub is_git_repo: bool,
    pub size: u64,
    pub mtime_secs: i64,
    pub symlink_target: Option<String>,
}

/// Deterministic in-memory filesystem for sub-millisecond unit testing of
/// `PaneModel`, watch/refresh scheduling, and delta reconciliation.
#[derive(Debug, Default, Clone)]
pub struct MemoryVfs {
    dirs: Arc<Mutex<BTreeMap<String, BTreeMap<String, MemoryEntry>>>>,
}

impl MemoryVfs {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn create_dir(&self, dir_path: &str) {
        let mut guard = self.dirs.lock().expect("MemoryVfs lock");
        guard.entry(dir_path.to_owned()).or_default();
    }

    pub fn upsert_file(&self, dir_path: &str, name: &str, size: u64, mtime_secs: i64) {
        let mut guard = self.dirs.lock().expect("MemoryVfs lock");
        guard.entry(dir_path.to_owned()).or_default().insert(
            name.to_owned(),
            MemoryEntry {
                name: name.to_owned(),
                is_dir: false,
                is_symlink: false,
                is_git_repo: false,
                size,
                mtime_secs,
                symlink_target: None,
            },
        );
    }

    pub fn upsert_subdir(&self, dir_path: &str, name: &str, is_git_repo: bool, mtime_secs: i64) {
        let mut guard = self.dirs.lock().expect("MemoryVfs lock");
        guard.entry(dir_path.to_owned()).or_default().insert(
            name.to_owned(),
            MemoryEntry {
                name: name.to_owned(),
                is_dir: true,
                is_symlink: false,
                is_git_repo,
                size: 0,
                mtime_secs,
                symlink_target: None,
            },
        );
    }

    pub fn remove_entry(&self, dir_path: &str, name: &str) -> bool {
        let mut guard = self.dirs.lock().expect("MemoryVfs lock");
        guard
            .get_mut(dir_path)
            .and_then(|entries| entries.remove(name))
            .is_some()
    }
}

impl Vfs for MemoryVfs {
    fn scan_dir(
        &self,
        dir_path_wire: &str,
        options: &ScanOptions,
    ) -> Result<(DirArena, ScanDiagnostics), CoreError> {
        let guard = self.dirs.lock().expect("MemoryVfs lock");
        let entries = guard
            .get(dir_path_wire)
            .ok_or_else(|| CoreError::NotFound(dir_path_wire.to_owned()))?;
        let mut builder = DirArenaBuilder::with_capacity(dir_path_wire.to_owned(), entries.len());
        let stated = options.mode == ScanMode::Full;
        for entry in entries.values() {
            builder.push(
                entry.name.as_bytes(),
                entry.is_dir,
                entry.is_symlink,
                entry.is_git_repo && options.probe_git_repos,
                stated,
                None,
                if stated { entry.size } else { 0 },
                if stated { Some(entry.mtime_secs) } else { None },
                0,
                if stated {
                    entry.symlink_target.clone()
                } else {
                    None
                },
            );
        }
        Ok((builder.build(), ScanDiagnostics::default()))
    }

    fn hydrate_indices(
        &self,
        arena: &mut DirArena,
        indices: &[u32],
        options: &ScanOptions,
    ) -> Result<(), CoreError> {
        let guard = self.dirs.lock().expect("MemoryVfs lock");
        let Some(entries) = guard.get(arena.dir_path_wire()) else {
            return Err(CoreError::NotFound(arena.dir_path_wire().to_owned()));
        };
        for &idx in indices {
            let i = idx as usize;
            if i >= arena.len() || arena.row_unchecked(idx).is_stated() {
                continue;
            }
            let name = arena.row_unchecked(idx).name_wire().into_owned();
            if let Some(entry) = entries.get(&name) {
                arena.update_entry_metadata(
                    i,
                    entry.is_dir,
                    entry.is_symlink,
                    entry.is_git_repo && options.probe_git_repos,
                    entry.size,
                    Some(entry.mtime_secs),
                    0,
                    entry.symlink_target.clone(),
                );
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    /// #2046: two writes within one second that keep the size must still
    /// change the scanned row, or every version derived from it (thumbnail
    /// keys, the pane's `updated` delta) keeps serving the first write.
    #[test]
    fn a_same_second_same_size_rewrite_is_a_changed_row() {
        use crate::pane_model::{PaneModel, ReconcileOutcome, MAX_CHANNEL_DELTA_BYTES};
        use std::time::{Duration, SystemTime};

        let dir = tempdir().unwrap();
        let file = dir.path().join("photo.png");
        let second = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        let write = |bytes: &[u8], at: SystemTime| {
            fs::write(&file, bytes).unwrap();
            fs::File::options()
                .write(true)
                .open(&file)
                .unwrap()
                .set_modified(at)
                .unwrap();
        };
        write(b"first", second + Duration::from_millis(100));

        let wire = wire_path::encode_path(dir.path()).into_owned();
        for lazy in [false, true] {
            let options = ScanOptions {
                mode: if lazy {
                    ScanMode::LazyName
                } else {
                    ScanMode::Full
                },
                ..ScanOptions::default()
            };
            let scan = |options: &ScanOptions| {
                let (mut arena, _) = OsVfs.scan_dir(&wire, options).unwrap();
                if lazy {
                    OsVfs.hydrate_indices(&mut arena, &[0], options).unwrap();
                }
                arena
            };
            write(b"first", second + Duration::from_millis(100));
            let mut pane = PaneModel::new(
                Arc::new(scan(&options)),
                Default::default(),
                false,
                String::new(),
            );
            write(b"other", second + Duration::from_millis(600));
            match pane.reconcile_arena(Arc::new(scan(&options)), MAX_CHANNEL_DELTA_BYTES) {
                ReconcileOutcome::Delta(delta) => {
                    assert_eq!(delta.updated.len(), 1, "lazy: {lazy}");
                    assert_eq!(delta.updated[0].name, "photo.png");
                    assert_eq!(delta.updated[0].modified_nanos, 600_000_000);
                    let row = pane.arena().row_unchecked(0);
                    assert_eq!(row.mtime_secs(), Some(1_700_000_000));
                    assert_eq!(row.mtime_subsec_nanos(), 600_000_000);
                }
                other => panic!("lazy {lazy}: the rewrite was not seen: {other:?}"),
            }
        }
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn epoch_times_floor_whole_seconds_and_count_nanoseconds_forward() {
        use std::time::Duration;
        let at = |secs: u64, nanos: u32| UNIX_EPOCH + Duration::new(secs, nanos);
        let before = |secs: u64, nanos: u32| UNIX_EPOCH - Duration::new(secs, nanos);
        // Windows FILETIME has 100 ns ticks, so fixtures use whole ticks.
        assert_eq!(
            system_time_to_epoch(at(5, 250_000_000)),
            Some((5, 250_000_000))
        );
        assert_eq!(system_time_to_epoch(at(5, 0)), Some((5, 0)));
        assert_eq!(
            system_time_to_epoch(before(1, 300_000_000)),
            Some((-2, 700_000_000))
        );
        assert_eq!(system_time_to_epoch(before(1, 0)), Some((-1, 0)));
    }

    #[test]
    fn os_vfs_scans_full_and_lazy_consistently() {
        let dir = tempdir().unwrap();
        fs::create_dir(dir.path().join("alpha_dir")).unwrap();
        fs::write(dir.path().join("beta.txt"), b"hello world").unwrap();
        fs::write(dir.path().join(".dotfile"), b"secret").unwrap();

        let wire = wire_path::encode_path(dir.path()).into_owned();
        let (full, diag) = OsVfs.scan_dir(&wire, &ScanOptions::default()).unwrap();
        assert_eq!(diag.error_count, 0);
        assert_eq!(full.len(), 3);

        let (mut lazy, diag2) = OsVfs
            .scan_dir(
                &wire,
                &ScanOptions {
                    mode: ScanMode::LazyName,
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(diag2.error_count, 0);
        assert_eq!(lazy.len(), 3);
        let all: Vec<u32> = (0..lazy.len() as u32).collect();
        OsVfs
            .hydrate_indices(&mut lazy, &all, &ScanOptions::default())
            .unwrap();
        for i in 0..lazy.len() as u32 {
            assert!(lazy.row_unchecked(i).is_stated());
        }
    }

    #[test]
    fn memory_vfs_supports_lazy_hydration() {
        let vfs = MemoryVfs::new();
        vfs.create_dir("/mem");
        vfs.upsert_file("/mem", "notes.md", 42, 1_700_000_000);
        let (mut arena, _) = vfs
            .scan_dir(
                "/mem",
                &ScanOptions {
                    mode: ScanMode::LazyName,
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(!arena.row_unchecked(0).is_stated());
        vfs.hydrate_indices(&mut arena, &[0], &ScanOptions::default())
            .unwrap();
        let row = arena.row_unchecked(0);
        assert!(row.is_stated());
        assert_eq!(row.size(), 42);
        assert_eq!(row.mtime_secs(), Some(1_700_000_000));
    }

    #[cfg(unix)]
    #[test]
    fn os_vfs_preserves_symlinks_broken_links_and_non_utf8_names() {
        #[cfg(target_os = "linux")]
        use std::ffi::OsStr;
        #[cfg(target_os = "linux")]
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::symlink;

        let dir = tempdir().unwrap();
        let target_dir = dir.path().join("real_dir");
        fs::create_dir(&target_dir).unwrap();
        fs::write(dir.path().join("real.txt"), b"12345").unwrap();
        symlink(&target_dir, dir.path().join("link_to_dir")).unwrap();
        symlink(
            dir.path().join("does_not_exist"),
            dir.path().join("broken_link"),
        )
        .unwrap();
        #[cfg(target_os = "linux")]
        {
            let non_utf8_name = OsStr::from_bytes(b"raw_\xff_file.bin");
            fs::write(dir.path().join(non_utf8_name), b"bytes").unwrap();
        }

        let wire = wire_path::encode_path(dir.path()).into_owned();
        let (arena, diag) = OsVfs.scan_dir(&wire, &ScanOptions::default()).unwrap();
        assert_eq!(diag.error_count, 0);
        #[cfg(target_os = "linux")]
        assert_eq!(arena.len(), 5);
        #[cfg(not(target_os = "linux"))]
        assert_eq!(arena.len(), 4);

        let mut saw_dir_link = false;
        let mut saw_broken_link = false;
        let mut saw_non_utf8 = !cfg!(target_os = "linux");
        for i in 0..arena.len() as u32 {
            let row = arena.row_unchecked(i);
            let name = row.name_wire();
            if name == "link_to_dir" {
                assert!(row.is_dir());
                assert!(row.is_symlink());
                assert!(row.symlink_target().is_some());
                saw_dir_link = true;
            } else if name == "broken_link" {
                assert!(!row.is_dir());
                assert!(row.is_symlink());
                assert!(row.symlink_target().is_some());
                saw_broken_link = true;
            } else if row.name_bytes() == b"raw_\xff_file.bin" {
                assert!(wire_path::has_escape(&name));
                assert_eq!(
                    wire_path::decode_bytes(&name).unwrap().as_ref(),
                    b"raw_\xff_file.bin"
                );
                assert_eq!(row.size(), 5);
                saw_non_utf8 = true;
            }
        }
        assert!(saw_dir_link && saw_broken_link && saw_non_utf8);
    }
}
