//! Contiguous Structure-of-Arrays (SoA) directory arena (#2007).
//!
//! Stores an entire directory's entries in a handful of flat `Vec`s instead of
//! per-entry heap `String`s (`name`, `path`, `modified`). This cuts Rust memory
//! usage ~15-20x on 100k-500k directories, eliminates `drop()` latency spikes
//! (~0.1-2 ms contiguous free vs ~140-200 ms scattered drops), and provides a
//! zero-copy `RowRef<'a>` read API usable directly by both `explorer-tauri` and
//! any future in-process UI shell (e.g. GPUI).

use crate::collation::{NameCollator, NameKeys, NameSortKeys};
use crate::name_index::NameIndex;
use crate::wire_path;
use chrono::{DateTime, Datelike, Local, TimeZone, Timelike};
use rayon::iter::{IntoParallelRefIterator, ParallelIterator};
use rayon::slice::ParallelSliceMut;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::cmp::Ordering;
#[cfg(windows)]
use std::path::MAIN_SEPARATOR;
use std::sync::OnceLock;

pub const FLAG_DIRECTORY: u8 = 1 << 0;
pub const FLAG_SYMLINK: u8 = 1 << 1;
pub const FLAG_GIT_REPO: u8 = 1 << 2;
pub const FLAG_STATED: u8 = 1 << 3;
/// Two bits (bits 4..=5): 0 = unknown, 1 = not empty, 2 = empty.
pub const EMPTY_SHIFT: u8 = 4;
const EMPTY_MASK: u8 = 0b11 << EMPTY_SHIFT;

const PARALLEL_SORT_THRESHOLD: usize = 8_192;
/// Top-k builds collation keys in parallel above this many rows (#2073).
const PARALLEL_KEY_THRESHOLD: usize = 2_048;

/// Sentinel for an unset/unavailable modification timestamp.
pub const MTIME_UNKNOWN: i64 = i64::MIN;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SortField {
    Name,
    Size,
    Modified,
    Type,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SortDirection {
    Asc,
    Desc,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SortSpec {
    pub field: SortField,
    pub direction: SortDirection,
}

impl Default for SortSpec {
    fn default() -> Self {
        Self {
            field: SortField::Name,
            direction: SortDirection::Asc,
        }
    }
}

/// Contiguous, immutable directory snapshot in Structure-of-Arrays form.
/// Two scans are equal when they read the same entries in the same order.
#[derive(Debug, Clone)]
pub struct DirArena {
    dir_path_wire: String,
    path_prefix: String,
    /// Contiguous raw entry names (NUL-terminated so Unix `fstatat` can read
    /// pointers directly without copying).
    names: Vec<u8>,
    offsets: Vec<u32>,
    lens: Vec<u16>,
    flags: Vec<u8>,
    sizes: Vec<u64>,
    mtimes: Vec<i64>,
    /// Nanoseconds past `mtimes` (0 when the time is unknown or whole). Kept
    /// apart so sorting and formatting stay on whole seconds, while change
    /// detection and content versions see a same-second rewrite (#2046).
    mtime_nanos: Vec<u32>,
    /// Sparse sorted table of `(entry_index, wire_symlink_target)`.
    symlink_targets: Vec<(u32, Box<str>)>,
    /// The names' collation keys by entry index, built as sorts need them.
    name_keys: NameKeys,
    /// The entries by name, built at the first lookup ([`Self::index_of`]).
    name_index: OnceLock<NameIndex>,
}

impl PartialEq for DirArena {
    fn eq(&self, other: &Self) -> bool {
        let Self {
            dir_path_wire,
            path_prefix,
            names,
            offsets,
            lens,
            flags,
            sizes,
            mtimes,
            mtime_nanos,
            symlink_targets,
            // Derived from `names`.
            name_keys: _,
            name_index: _,
        } = self;
        *dir_path_wire == other.dir_path_wire
            && *path_prefix == other.path_prefix
            && *names == other.names
            && *offsets == other.offsets
            && *lens == other.lens
            && *flags == other.flags
            && *sizes == other.sizes
            && *mtimes == other.mtimes
            && *mtime_nanos == other.mtime_nanos
            && *symlink_targets == other.symlink_targets
    }
}

impl Eq for DirArena {}

/// Zero-copy borrowed view of one entry in a [`DirArena`].
#[derive(Debug, Clone, Copy)]
pub struct RowRef<'a> {
    arena: &'a DirArena,
    index: u32,
}

impl<'a> RowRef<'a> {
    #[inline]
    pub fn index(self) -> u32 {
        self.index
    }

    #[inline]
    pub fn name_bytes(self) -> &'a [u8] {
        self.arena.name_bytes(self.index as usize)
    }

    /// Canonical wire name (borrowed zero-copy for valid non-reserved UTF-8).
    #[inline]
    pub fn name_wire(self) -> Cow<'a, str> {
        wire_path::encode_bytes(self.name_bytes())
    }

    /// Canonical wire path (`dir_path` + separator + `name_wire`).
    pub fn path_wire(self) -> String {
        let name = self.name_wire();
        let mut out = String::with_capacity(self.arena.path_prefix.len() + name.len());
        out.push_str(&self.arena.path_prefix);
        out.push_str(&name);
        out
    }

    #[inline]
    pub fn is_dir(self) -> bool {
        self.arena.flags[self.index as usize] & FLAG_DIRECTORY != 0
    }

    #[inline]
    pub fn is_symlink(self) -> bool {
        self.arena.flags[self.index as usize] & FLAG_SYMLINK != 0
    }

    #[inline]
    pub fn is_git_repo(self) -> bool {
        self.arena.flags[self.index as usize] & FLAG_GIT_REPO != 0
    }

    #[inline]
    pub fn is_stated(self) -> bool {
        self.arena.flags[self.index as usize] & FLAG_STATED != 0
    }

    #[inline]
    pub fn is_empty(self) -> Option<bool> {
        match (self.arena.flags[self.index as usize] & EMPTY_MASK) >> EMPTY_SHIFT {
            1 => Some(false),
            2 => Some(true),
            _ => None,
        }
    }

    #[inline]
    pub fn size(self) -> u64 {
        self.arena.sizes[self.index as usize]
    }

    #[inline]
    pub fn mtime_secs(self) -> Option<i64> {
        let raw = self.arena.mtimes[self.index as usize];
        (raw != MTIME_UNKNOWN).then_some(raw)
    }

    /// Nanoseconds past [`Self::mtime_secs`] (`0..1_000_000_000`); 0 when the
    /// time is unknown. Part of the entry's content version: two writes within
    /// one second differ here (#2046).
    #[inline]
    pub fn mtime_subsec_nanos(self) -> u32 {
        self.arena.mtime_nanos[self.index as usize]
    }

    /// Local ISO-8601 timestamp (`YYYY-MM-DDTHH:MM:SS`), matching `files::mod`.
    pub fn formatted_modified(self) -> String {
        self.mtime_secs().map(format_local_iso).unwrap_or_default()
    }

    #[inline]
    pub fn symlink_target(self) -> Option<&'a str> {
        if !self.is_symlink() || self.arena.symlink_targets.is_empty() {
            return None;
        }
        self.arena
            .symlink_targets
            .binary_search_by_key(&self.index, |&(idx, _)| idx)
            .ok()
            .map(|pos| self.arena.symlink_targets[pos].1.as_ref())
    }

    #[inline]
    pub fn is_dot_hidden(self) -> bool {
        self.name_bytes().first() == Some(&b'.')
    }
}

/// Format Unix epoch seconds into local `YYYY-MM-DDTHH:MM:SS`.
pub fn format_local_iso(secs: i64) -> String {
    let mut fmt = MtimeFormatter::new();
    fmt.format_string(secs)
}

/// Fast DST-exact local ISO-8601 (`YYYY-MM-DDTHH:MM:SS`) formatter with a
/// 64-entry direct-mapped minute cache.
///
/// Formats timestamps without `chrono::format`'s format-string parser and
/// eliminates repeated `localtime_r` mutex contention when many entries share
/// the same modification minute (typical for 10k-500k directory scans).
pub struct MtimeFormatter {
    /// Cached `(minute_bucket, valid, b"YYYY-MM-DDTHH:MM:")` slots.
    cache: [(i64, bool, [u8; 17]); 64],
}

impl Default for MtimeFormatter {
    fn default() -> Self {
        Self::new()
    }
}

impl MtimeFormatter {
    pub fn new() -> Self {
        Self {
            cache: [(i64::MIN, false, [0u8; 17]); 64],
        }
    }

    /// Format `secs` into a stack 19-byte ASCII buffer (`YYYY-MM-DDTHH:MM:SS`),
    /// or `None` if `secs` is outside `chrono`'s valid range.
    #[inline]
    pub fn format_bytes(&mut self, secs: i64) -> Option<[u8; 19]> {
        let minute = secs.div_euclid(60);
        let second = secs.rem_euclid(60) as u8;
        let slot_idx = (minute as usize) & 63;
        let slot = &mut self.cache[slot_idx];
        if slot.0 != minute {
            if let Some(utc) = chrono::Utc
                .timestamp_opt(minute.checked_mul(60)?, 0)
                .single()
            {
                let local: DateTime<Local> = utc.with_timezone(&Local);
                let year = local.year();
                if (0..=9999).contains(&year) {
                    let mut p = [0u8; 17];
                    let y = year as u32;
                    p[0] = b'0' + ((y / 1000) % 10) as u8;
                    p[1] = b'0' + ((y / 100) % 10) as u8;
                    p[2] = b'0' + ((y / 10) % 10) as u8;
                    p[3] = b'0' + (y % 10) as u8;
                    p[4] = b'-';
                    let mo = local.month();
                    p[5] = b'0' + (mo / 10) as u8;
                    p[6] = b'0' + (mo % 10) as u8;
                    p[7] = b'-';
                    let d = local.day();
                    p[8] = b'0' + (d / 10) as u8;
                    p[9] = b'0' + (d % 10) as u8;
                    p[10] = b'T';
                    let h = local.hour();
                    p[11] = b'0' + (h / 10) as u8;
                    p[12] = b'0' + (h % 10) as u8;
                    p[13] = b':';
                    let mi = local.minute();
                    p[14] = b'0' + (mi / 10) as u8;
                    p[15] = b'0' + (mi % 10) as u8;
                    p[16] = b':';
                    *slot = (minute, true, p);
                } else {
                    // Fall back to uncached chrono formatting for negative/5-digit years.
                    return None;
                }
            } else {
                *slot = (minute, false, [0u8; 17]);
            }
        }
        if !slot.1 {
            return None;
        }
        let mut out = [0u8; 19];
        out[..17].copy_from_slice(&slot.2);
        out[17] = b'0' + (second / 10);
        out[18] = b'0' + (second % 10);
        Some(out)
    }

    /// Format `secs` as an owned `String` matching `chrono`'s `%Y-%m-%dT%H:%M:%S`.
    #[inline]
    pub fn format_string(&mut self, secs: i64) -> String {
        if let Some(buf) = self.format_bytes(secs) {
            // SAFETY: `format_bytes` writes only ASCII digits and '-', 'T', ':'.
            return String::from_utf8(buf.to_vec()).expect("ASCII timestamp");
        }
        let Some(utc) = chrono::Utc.timestamp_opt(secs, 0).single() else {
            return String::new();
        };
        let local: DateTime<Local> = utc.with_timezone(&Local);
        local.format("%Y-%m-%dT%H:%M:%S").to_string()
    }

    /// Append formatted `secs` directly into `out` with zero intermediate heap allocation.
    #[inline]
    pub fn push_into(&mut self, secs: i64, out: &mut Vec<u8>) -> usize {
        if let Some(buf) = self.format_bytes(secs) {
            out.extend_from_slice(&buf);
            return 19;
        }
        let s = self.format_string(secs);
        let len = s.len();
        out.extend_from_slice(s.as_bytes());
        len
    }
}

/// Compute the shared path prefix for joining directory path with child wire names.
pub fn compute_path_prefix(dir_path_wire: &str) -> String {
    if dir_path_wire.is_empty() {
        return String::new();
    }
    #[cfg(not(windows))]
    {
        if dir_path_wire.ends_with('/') {
            dir_path_wire.to_owned()
        } else {
            let mut out = String::with_capacity(dir_path_wire.len() + 1);
            out.push_str(dir_path_wire);
            out.push('/');
            out
        }
    }
    #[cfg(windows)]
    {
        if dir_path_wire.ends_with('/') || dir_path_wire.ends_with('\\') {
            dir_path_wire.to_owned()
        } else {
            // A POSIX-rooted path (`/root`, the test doubles' paths) has no
            // drive to be a Windows path; only `//server` is.
            let posix = dir_path_wire.starts_with('/') && !dir_path_wire.starts_with("//");
            let sep = if dir_path_wire.contains('\\') && !dir_path_wire.contains('/') {
                '\\'
            } else if posix {
                '/'
            } else {
                MAIN_SEPARATOR
            };
            let mut out = String::with_capacity(dir_path_wire.len() + 1);
            out.push_str(dir_path_wire);
            out.push(sep);
            out
        }
    }
}

/// Builder for constructing a [`DirArena`] without per-entry `String` allocations.
pub struct DirArenaBuilder {
    dir_path_wire: String,
    path_prefix: String,
    names: Vec<u8>,
    offsets: Vec<u32>,
    lens: Vec<u16>,
    flags: Vec<u8>,
    sizes: Vec<u64>,
    mtimes: Vec<i64>,
    mtime_nanos: Vec<u32>,
    symlink_targets: Vec<(u32, Box<str>)>,
}

/// Nanoseconds past the whole second, clamped to `0..1_000_000_000`; 0 when
/// the time itself is unknown.
fn subsec_nanos(mtime_secs: Option<i64>, nanos: u32) -> u32 {
    if mtime_secs.is_some() {
        nanos.min(999_999_999)
    } else {
        0
    }
}

impl DirArenaBuilder {
    pub fn with_capacity(dir_path_wire: String, est_entries: usize) -> Self {
        let path_prefix = compute_path_prefix(&dir_path_wire);
        Self {
            dir_path_wire,
            path_prefix,
            names: Vec::with_capacity(est_entries.saturating_mul(24)),
            offsets: Vec::with_capacity(est_entries),
            lens: Vec::with_capacity(est_entries),
            flags: Vec::with_capacity(est_entries),
            sizes: Vec::with_capacity(est_entries),
            mtimes: Vec::with_capacity(est_entries),
            mtime_nanos: Vec::with_capacity(est_entries),
            symlink_targets: Vec::new(),
        }
    }

    /// Push one entry. Returns its `u32` index inside the arena.
    /// `mtime_nanos` is the modification time's nanoseconds past `mtime_secs`.
    #[allow(clippy::too_many_arguments)]
    pub fn push(
        &mut self,
        name_bytes: &[u8],
        is_dir: bool,
        is_symlink: bool,
        is_git_repo: bool,
        stated: bool,
        is_empty: Option<bool>,
        size: u64,
        mtime_secs: Option<i64>,
        mtime_nanos: u32,
        symlink_target: Option<String>,
    ) -> u32 {
        let idx = self.offsets.len() as u32;
        let off = self.names.len() as u32;
        let clamped_len = name_bytes.len().min(u16::MAX as usize);
        self.names.extend_from_slice(&name_bytes[..clamped_len]);
        self.names.push(0);
        self.offsets.push(off);
        self.lens.push(clamped_len as u16);

        let mut f = 0u8;
        if is_dir {
            f |= FLAG_DIRECTORY;
        }
        if is_symlink {
            f |= FLAG_SYMLINK;
        }
        if is_git_repo {
            f |= FLAG_GIT_REPO;
        }
        if stated {
            f |= FLAG_STATED;
        }
        let empty_bits = match is_empty {
            None => 0,
            Some(false) => 1,
            Some(true) => 2,
        };
        f |= empty_bits << EMPTY_SHIFT;
        self.flags.push(f);
        self.sizes.push(if is_dir { 0 } else { size });
        self.mtimes.push(mtime_secs.unwrap_or(MTIME_UNKNOWN));
        self.mtime_nanos.push(subsec_nanos(mtime_secs, mtime_nanos));

        if let Some(target) = symlink_target {
            self.symlink_targets.push((idx, target.into_boxed_str()));
        }
        idx
    }

    pub fn build(mut self) -> DirArena {
        self.symlink_targets.sort_unstable_by_key(|&(idx, _)| idx);
        DirArena {
            dir_path_wire: self.dir_path_wire,
            path_prefix: self.path_prefix,
            names: self.names,
            offsets: self.offsets,
            lens: self.lens,
            flags: self.flags,
            sizes: self.sizes,
            mtimes: self.mtimes,
            mtime_nanos: self.mtime_nanos,
            symlink_targets: self.symlink_targets,
            name_keys: NameKeys::default(),
            name_index: OnceLock::new(),
        }
    }
}

impl DirArena {
    pub fn empty(dir_path_wire: String) -> Self {
        DirArenaBuilder::with_capacity(dir_path_wire, 0).build()
    }

    #[inline]
    pub fn dir_path_wire(&self) -> &str {
        &self.dir_path_wire
    }

    #[inline]
    pub fn path_prefix(&self) -> &str {
        &self.path_prefix
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.offsets.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.offsets.is_empty()
    }

    #[inline]
    pub fn row(&self, index: u32) -> Option<RowRef<'_>> {
        ((index as usize) < self.offsets.len()).then_some(RowRef { arena: self, index })
    }

    #[inline]
    pub fn row_unchecked(&self, index: u32) -> RowRef<'_> {
        debug_assert!((index as usize) < self.offsets.len());
        RowRef { arena: self, index }
    }

    #[inline]
    pub fn name_bytes(&self, index: usize) -> &[u8] {
        let off = self.offsets[index] as usize;
        let len = self.lens[index] as usize;
        &self.names[off..off + len]
    }

    /// The entry with the wire name `name`.
    pub fn index_of(&self, name: &str) -> Option<u32> {
        let native = wire_path::decode_bytes(name).ok()?;
        self.name_index()
            .find(&native, |entry| self.name_bytes(entry as usize))
    }

    /// The entry whose wire path is `path`.
    pub fn index_of_path(&self, path: &str) -> Option<u32> {
        self.index_of(path.strip_prefix(self.path_prefix())?)
    }

    /// Builds what [`Self::index_of`] looks in, which the first call does
    /// otherwise: for a reader's thread, ahead of the UI's.
    pub fn prepare_lookups(&self) {
        self.name_index();
    }

    fn name_index(&self) -> &NameIndex {
        self.name_index
            .get_or_init(|| NameIndex::build(self.len(), |entry| self.name_bytes(entry as usize)))
    }

    #[cfg(target_os = "linux")]
    #[inline]
    pub(crate) fn name_cstr_ptr(&self, index: usize) -> *const libc::c_char {
        // SAFETY: every name in `self.names` is followed by a NUL byte written by `push`.
        unsafe { self.names.as_ptr().add(self.offsets[index] as usize) as *const libc::c_char }
    }

    /// Approximate heap bytes retained by this arena (for cache budgets).
    pub fn memory_bytes(&self) -> usize {
        self.dir_path_wire.capacity()
            + self.path_prefix.capacity()
            + self.names.capacity()
            + self.offsets.capacity() * std::mem::size_of::<u32>()
            + self.lens.capacity() * std::mem::size_of::<u16>()
            + self.flags.capacity()
            + self.sizes.capacity() * std::mem::size_of::<u64>()
            + self.mtimes.capacity() * std::mem::size_of::<i64>()
            + self.mtime_nanos.capacity() * std::mem::size_of::<u32>()
            + self
                .symlink_targets
                .iter()
                .map(|(_, s)| std::mem::size_of::<(u32, Box<str>)>() + s.len())
                .sum::<usize>()
            + self.name_keys.memory_bytes()
            + self.name_index.get().map_or(0, NameIndex::memory_bytes)
    }

    /// Construct from pre-populated raw SoA vectors (used by `OsVfs` parallel scan).
    #[cfg(target_os = "linux")]
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn from_raw_parts(
        dir_path_wire: String,
        names: Vec<u8>,
        offsets: Vec<u32>,
        lens: Vec<u16>,
        flags: Vec<u8>,
        sizes: Vec<u64>,
        mtimes: Vec<i64>,
        mtime_nanos: Vec<u32>,
        mut symlink_targets: Vec<(u32, Box<str>)>,
    ) -> Self {
        let path_prefix = compute_path_prefix(&dir_path_wire);
        symlink_targets.sort_unstable_by_key(|&(idx, _)| idx);
        Self {
            dir_path_wire,
            path_prefix,
            names,
            offsets,
            lens,
            flags,
            sizes,
            mtimes,
            mtime_nanos,
            symlink_targets,
            name_keys: NameKeys::default(),
            name_index: OnceLock::new(),
        }
    }

    /// Mutable access for lazy metadata hydration (`OsVfs::hydrate_indices`).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn update_entry_metadata(
        &mut self,
        index: usize,
        is_dir: bool,
        is_symlink: bool,
        is_git_repo: bool,
        size: u64,
        mtime_secs: Option<i64>,
        mtime_nanos: u32,
        symlink_target: Option<String>,
    ) {
        let mut f = self.flags[index] & EMPTY_MASK;
        if is_dir {
            f |= FLAG_DIRECTORY;
        }
        if is_symlink {
            f |= FLAG_SYMLINK;
        }
        if is_git_repo {
            f |= FLAG_GIT_REPO;
        }
        f |= FLAG_STATED;
        self.flags[index] = f;
        self.sizes[index] = if is_dir { 0 } else { size };
        self.mtimes[index] = mtime_secs.unwrap_or(MTIME_UNKNOWN);
        self.mtime_nanos[index] = subsec_nanos(mtime_secs, mtime_nanos);
        if let Some(target) = symlink_target {
            let key = index as u32;
            match self.symlink_targets.binary_search_by_key(&key, |&(i, _)| i) {
                Ok(pos) => self.symlink_targets[pos].1 = target.into_boxed_str(),
                Err(pos) => self
                    .symlink_targets
                    .insert(pos, (key, target.into_boxed_str())),
            }
        }
    }

    /// Return all indices `0..len` matching `show_hidden` and optional case-insensitive substring `filter`.
    pub fn filter_indices(&self, show_hidden: bool, filter: &str) -> Vec<u32> {
        let trimmed = filter.trim();
        let filter_lower = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_lowercase())
        };
        let mut out = Vec::with_capacity(self.len());
        for i in 0..self.len() {
            let name_bytes = self.name_bytes(i);
            if !show_hidden && is_hidden_name(name_bytes) {
                continue;
            }
            if let Some(needle) = &filter_lower {
                if !name_contains_ci(name_bytes, needle) {
                    continue;
                }
            }
            out.push(i as u32);
        }
        out
    }

    /// Sort `indices` in-place according to `spec` (directories always first).
    pub fn sort_indices(&self, spec: SortSpec, indices: &mut [u32]) {
        if indices.len() <= 1 {
            return;
        }
        let collator = NameCollator::system();
        let names = NameSortKeys::new(collator, self.len(), &self.name_keys);
        let name_order = |a: &u32, b: &u32| {
            let (ia, ib) = (*a as usize, *b as usize);
            names.compare_native(ia, self.name_bytes(ia), ib, self.name_bytes(ib))
        };
        let directed = |ord: Ordering| match spec.direction {
            SortDirection::Asc => ord,
            SortDirection::Desc => ord.reverse(),
        };
        match spec.field {
            SortField::Name => self.sort_indices_by_name(collator, &names, indices, spec.direction),
            SortField::Size => self.sort_rows(indices, |a, b| {
                self.dirs_first(a, b).then_with(|| {
                    directed(self.sizes[*a as usize].cmp(&self.sizes[*b as usize]))
                        .then_with(|| name_order(a, b))
                })
            }),
            SortField::Modified => self.sort_rows(indices, |a, b| {
                self.dirs_first(a, b).then_with(|| {
                    directed(self.mtimes[*a as usize].cmp(&self.mtimes[*b as usize]))
                        .then_with(|| name_order(a, b))
                })
            }),
            SortField::Type => self.sort_rows(indices, |a, b| {
                self.dirs_first(a, b).then_with(|| {
                    let ea = extension_bytes(self.name_bytes(*a as usize));
                    let eb = extension_bytes(self.name_bytes(*b as usize));
                    // `sortEntries` compares lowercased extensions with `<`
                    // (UTF-16 code units), then names with the collator.
                    directed(cmp_extension(ea, eb).then_with(|| name_order(a, b)))
                })
            }),
        }
    }

    /// Where entry `i`'s collation key is, once built.
    #[cfg(test)]
    pub(crate) fn name_key_ptr(&self, i: usize) -> Option<*const u8> {
        self.name_keys.built(i).map(<[u8]>::as_ptr)
    }

    #[inline]
    fn dirs_first(&self, a: &u32, b: &u32) -> Ordering {
        self.is_not_dir(*a as usize)
            .cmp(&self.is_not_dir(*b as usize))
    }

    /// Stable sort of `indices` by `cmp`.
    fn sort_rows(&self, indices: &mut [u32], cmp: impl Fn(&u32, &u32) -> Ordering + Sync) {
        if indices.len() >= PARALLEL_SORT_THRESHOLD {
            indices.par_sort_by(cmp);
        } else {
            indices.sort_by(cmp);
        }
    }

    /// O(N) Introselect for the exact top-`k` indices under `SortField::Name` (ascending/descending).
    /// Places the sorted top-`k` rows in `indices[..k.min(len)]`.
    pub fn top_k_indices(&self, spec: SortSpec, indices: &mut [u32], k: usize) {
        let n = indices.len();
        if n <= 1 || k == 0 {
            return;
        }
        if k >= n || spec.field != SortField::Name {
            self.sort_indices(spec, indices);
            return;
        }
        let collator = NameCollator::system();
        let names = NameSortKeys::new(collator, self.len(), &self.name_keys);
        let mut slots: Vec<NameSlot> = indices
            .iter()
            .enumerate()
            .map(|(pos, &idx)| self.name_slot(collator, idx, pos))
            .collect();
        // Selection runs on one thread; when the packed prefixes cannot order
        // some names, build every key in parallel first rather than one per
        // comparison. (A name unranked only past its 8th byte still gets its
        // key on demand.)
        if n >= PARALLEL_KEY_THRESHOLD && slots.iter().any(|s| s.prefix & PREFIX_SLOW_BIT != 0) {
            slots.par_iter().for_each(|s| {
                names.prepare_native(s.idx as usize, self.name_bytes(s.idx as usize));
            });
        }
        // The name order is total over distinct names; the position tie-break
        // keeps `top_k_indices` equal to stable `sort_indices[..k]` even for a
        // repeated index.
        let cmp = |a: &NameSlot, b: &NameSlot| {
            self.cmp_name_slot(&names, *a, *b, spec.direction)
                .then_with(|| a.pos.cmp(&b.pos))
        };
        slots.select_nth_unstable_by(k, cmp);
        slots[..k].sort_unstable_by(cmp);
        for (dst, slot) in indices.iter_mut().zip(slots) {
            *dst = slot.idx;
        }
    }

    fn sort_indices_by_name(
        &self,
        collator: &NameCollator,
        names: &NameSortKeys<'_>,
        indices: &mut [u32],
        direction: SortDirection,
    ) {
        // Pack 8-byte inline prefix key so >98% of comparisons avoid chasing `self.names`.
        let mut slots: Vec<NameSlot> = indices
            .iter()
            .enumerate()
            .map(|(pos, &idx)| self.name_slot(collator, idx, pos))
            .collect();
        let cmp = |a: &NameSlot, b: &NameSlot| self.cmp_name_slot(names, *a, *b, direction);
        if slots.len() >= PARALLEL_SORT_THRESHOLD {
            slots.par_sort_by(cmp);
        } else {
            slots.sort_by(cmp);
        }
        for (dst, slot) in indices.iter_mut().zip(slots) {
            *dst = slot.idx;
        }
    }

    #[inline]
    fn is_not_dir(&self, index: usize) -> bool {
        self.flags[index] & FLAG_DIRECTORY == 0
    }

    #[inline]
    fn name_slot(&self, names: &NameCollator, idx: u32, pos: usize) -> NameSlot {
        let i = idx as usize;
        let (ranks, decisive) = names.prefix_key(self.name_bytes(i));
        let mut prefix = ranks;
        if self.is_not_dir(i) {
            prefix |= 1u64 << 63;
        }
        if !decisive {
            prefix |= PREFIX_SLOW_BIT;
        }
        NameSlot {
            prefix,
            idx,
            pos: pos as u32,
        }
    }

    #[inline]
    fn cmp_name_slot(
        &self,
        names: &NameSortKeys<'_>,
        a: NameSlot,
        b: NameSlot,
        direction: SortDirection,
    ) -> Ordering {
        let a_not_dir = a.prefix >> 63;
        let b_not_dir = b.prefix >> 63;
        if a_not_dir != b_not_dir {
            return a_not_dir.cmp(&b_not_dir);
        }
        // The packed collation ranks decide only when both names are ranked
        // ASCII through their 8th byte (`NameCollator::prefix_key`).
        let a_fast = a.prefix & PREFIX_SLOW_BIT == 0;
        let b_fast = b.prefix & PREFIX_SLOW_BIT == 0;
        if a_fast && b_fast {
            let ord = (a.prefix & PREFIX_BYTES_MASK).cmp(&(b.prefix & PREFIX_BYTES_MASK));
            if ord != Ordering::Equal {
                return match direction {
                    SortDirection::Asc => ord,
                    SortDirection::Desc => ord.reverse(),
                };
            }
        }
        let ord = names.compare_native(
            a.idx as usize,
            self.name_bytes(a.idx as usize),
            b.idx as usize,
            self.name_bytes(b.idx as usize),
        );
        match direction {
            SortDirection::Asc => ord,
            SortDirection::Desc => ord.reverse(),
        }
    }
}

#[derive(Clone, Copy)]
struct NameSlot {
    prefix: u64,
    idx: u32,
    /// Position in the `indices` being sorted.
    pos: u32,
}

/// Bit 63: `is_not_dir` (0 = dir, 1 = file)
/// Bit 62: `1` when the packed ranks cannot decide (a byte up to the 8th has
/// no collation rank: non-ASCII, a control, or a locale without the rank table)
/// Bits 55..0: collation ranks of the first 7 bytes (big-endian packed, 0 past the end)
const PREFIX_SLOW_BIT: u64 = 1u64 << 62;
const PREFIX_BYTES_MASK: u64 = (1u64 << 56) - 1;

/// The Name order of two native names, shared by both shells: the WebView's
/// `Intl.Collator` order of the lowercased wire names, ties broken by code
/// point order (`crate::collation`, #2073). Every name sort must use it.
#[inline]
pub fn cmp_name_ci(a: &[u8], b: &[u8]) -> Ordering {
    crate::collation::cmp_native_names(a, b)
}

/// Extension order of the Type sort: lowercased extensions compared by UTF-16
/// code units, as `sortEntries` compares them with `<`.
fn cmp_extension(a: &[u8], b: &[u8]) -> Ordering {
    if a.is_ascii() && b.is_ascii() {
        return a
            .iter()
            .map(u8::to_ascii_lowercase)
            .cmp(b.iter().map(u8::to_ascii_lowercase));
    }
    let la = wire_path::encode_bytes(a).to_lowercase();
    let lb = wire_path::encode_bytes(b).to_lowercase();
    la.encode_utf16().cmp(lb.encode_utf16())
}

const SYSTEM_HIDDEN_NAMES: &[&[u8]] = &[
    b"$recycle.bin",
    b"$recycler",
    b"recycler",
    b"recycled",
    b"system volume information",
    b"$winreagent",
    b"$sysreset",
    b"$getcurrent",
    b"config.msi",
    b"documents and settings",
    b"msocache",
    b"recovery",
    b"found.000",
    b"desktop.ini",
    b"thumbs.db",
];

/// Matches `src/lib/domain/file.ts::filterHidden`: dotfiles, `~$` temp files,
/// and well-known OS/system hidden names.
pub fn is_hidden_name(name: &[u8]) -> bool {
    if name.first() == Some(&b'.') || name.starts_with(b"~$") {
        return true;
    }
    let len = name.len();
    if !(8..=25).contains(&len) {
        return false;
    }
    SYSTEM_HIDDEN_NAMES
        .iter()
        .any(|&candidate| candidate.len() == len && name.eq_ignore_ascii_case(candidate))
}

fn extension_bytes(name: &[u8]) -> &[u8] {
    // Dot-files like `.gitignore` have no extension; `.foo.txt` has `txt`.
    let start = usize::from(name.first() == Some(&b'.'));
    match name[start..].iter().rposition(|&b| b == b'.') {
        Some(pos) => &name[start + pos + 1..],
        None => b"",
    }
}

fn name_contains_ci(name: &[u8], needle_lower: &str) -> bool {
    if needle_lower.is_ascii() && name.is_ascii() {
        let nb = needle_lower.as_bytes();
        if nb.len() > name.len() {
            return false;
        }
        return name.windows(nb.len()).any(|w| {
            w.iter()
                .zip(nb.iter())
                .all(|(&a, &b)| a.to_ascii_lowercase() == b)
        });
    }
    wire_path::encode_bytes(name)
        .to_lowercase()
        .contains(needle_lower)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_are_found_by_wire_name() {
        let names: Vec<Vec<u8>> = (0..1000)
            .map(|i| format!("file {i}.txt").into_bytes())
            .chain([b"bad \xff name".to_vec(), "é".into(), "File 1.txt".into()])
            .collect();
        let mut b = DirArenaBuilder::with_capacity("/tmp/test".into(), names.len());
        for name in &names {
            b.push(
                name, false, false, false, true, None, 0, None, 0, None,
            );
        }
        let arena = b.build();
        for (i, name) in names.iter().enumerate() {
            let wire = wire_path::encode_bytes(name);
            assert_eq!(arena.index_of(&wire), Some(i as u32), "{wire}");
        }
        assert_eq!(arena.index_of_path("/tmp/test/file 7.txt"), Some(7));
        assert_eq!(arena.index_of_path("/tmp/other/file 7.txt"), None);
        assert_eq!(arena.index_of("file 1000.txt"), None);
        assert_eq!(arena.index_of(""), None);
        assert_eq!(DirArena::empty("/tmp".into()).index_of("x"), None);
    }

    #[test]
    fn arena_sort_dirs_first_and_unicode_case_insensitive() {
        let mut b = DirArenaBuilder::with_capacity("/tmp/test".into(), 6);
        b.push(
            b"zebra.txt",
            false,
            false,
            false,
            true,
            None,
            10,
            Some(100),
            0,
            None,
        );
        b.push(
            b"Alpha.txt",
            false,
            false,
            false,
            true,
            None,
            20,
            Some(200),
            0,
            None,
        );
        b.push(
            b"docs",
            true,
            false,
            false,
            true,
            None,
            0,
            Some(50),
            0,
            None,
        );
        b.push(
            b".hidden",
            false,
            false,
            false,
            true,
            None,
            5,
            Some(10),
            0,
            None,
        );
        b.push(
            "Résumé.pdf".as_bytes(),
            false,
            false,
            false,
            true,
            None,
            99,
            Some(300),
            0,
            None,
        );
        b.push(
            "résumé_2.pdf".as_bytes(),
            false,
            false,
            false,
            true,
            None,
            40,
            Some(150),
            0,
            None,
        );
        let arena = b.build();

        let mut visible = arena.filter_indices(false, "");
        arena.sort_indices(SortSpec::default(), &mut visible);
        let names: Vec<String> = visible
            .iter()
            .map(|&i| arena.row_unchecked(i).name_wire().into_owned())
            .collect();
        assert_eq!(
            names,
            vec![
                "docs",
                "Alpha.txt",
                // Intl.Collator: "_" sorts before "." (#2073).
                "résumé_2.pdf",
                "Résumé.pdf",
                "zebra.txt"
            ]
        );

        // Size descending still keeps directories first.
        arena.sort_indices(
            SortSpec {
                field: SortField::Size,
                direction: SortDirection::Desc,
            },
            &mut visible,
        );
        let by_size: Vec<String> = visible
            .iter()
            .map(|&i| arena.row_unchecked(i).name_wire().into_owned())
            .collect();
        assert_eq!(by_size[0], "docs");
        assert_eq!(by_size[1], "Résumé.pdf");
    }

    #[test]
    fn top_k_matches_full_sort_prefix() {
        let mut b = DirArenaBuilder::with_capacity("/bench".into(), 3_000);
        // Above PARALLEL_KEY_THRESHOLD, so non-ASCII keys are built up front.
        for i in 0..3_000u32 {
            let shuffled = (i * 7919) % 3_000;
            let name = if i % 7 == 0 {
                format!("Dir_{shuffled:04}")
            } else if i % 5 == 0 {
                format!("Über_{shuffled:04}.txt")
            } else {
                format!("file_{shuffled:04}.txt")
            };
            b.push(
                name.as_bytes(),
                i % 7 == 0,
                false,
                false,
                true,
                None,
                u64::from(shuffled),
                Some(i64::from(shuffled)),
                0,
                None,
            );
        }
        let arena = b.build();

        let mut full = arena.filter_indices(true, "");
        let mut partial = full.clone();
        arena.sort_indices(SortSpec::default(), &mut full);
        arena.top_k_indices(SortSpec::default(), &mut partial, 25);

        let full_top: Vec<String> = full[..25]
            .iter()
            .map(|&i| arena.row_unchecked(i).name_wire().into_owned())
            .collect();
        let partial_top: Vec<String> = partial[..25]
            .iter()
            .map(|&i| arena.row_unchecked(i).name_wire().into_owned())
            .collect();
        assert_eq!(full_top, partial_top);
    }

    #[test]
    fn mtime_formatter_matches_chrono_across_epochs_and_minutes() {
        let mut fmt = MtimeFormatter::new();
        for &secs in &[
            -86_400i64,
            -1,
            0,
            59,
            60,
            1_700_000_000,
            1_700_000_042,
            1_710_000_000,
            1_720_000_000,
        ] {
            let expected = chrono::Utc
                .timestamp_opt(secs, 0)
                .single()
                .unwrap()
                .with_timezone(&Local)
                .format("%Y-%m-%dT%H:%M:%S")
                .to_string();
            assert_eq!(fmt.format_string(secs), expected, "mismatch at secs={secs}");
        }
    }

    #[test]
    fn greek_sigma_casefolding_and_top_k_case_collisions_match_stable_sort() {
        let mut b = DirArenaBuilder::with_capacity("/tmp".into(), 5);
        for name in ["README.md", "readme.md", "AΣ", "Aς", "Aσ"] {
            b.push(
                name.as_bytes(),
                false,
                false,
                false,
                true,
                None,
                1,
                None,
                0,
                None,
            );
        }
        let arena = b.build();
        let mut full = arena.filter_indices(true, "");
        let mut top = full.clone();
        arena.sort_indices(SortSpec::default(), &mut full);
        arena.top_k_indices(SortSpec::default(), &mut top, 3);
        assert_eq!(&full[..3], &top[..3]);

        // Context-sensitive Greek final sigma: "AΣ".to_lowercase() == "aς", which
        // the collator does not tell from "Aς"; code point order breaks the tie.
        assert_eq!(
            crate::collation::NameCollator::system().collate_wire("AΣ", "Aς"),
            Ordering::Equal
        );
        assert_eq!(
            cmp_name_ci("AΣ".as_bytes(), "Aς".as_bytes()),
            "AΣ".cmp("Aς")
        );
        assert_eq!(
            cmp_name_ci("Aς".as_bytes(), "AΣ".as_bytes()),
            "Aς".cmp("AΣ")
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_posix_rooted_dir_joins_with_a_slash_on_windows() {
        assert_eq!(compute_path_prefix("/root"), "/root/");
        assert_eq!(compute_path_prefix("C:\\x"), "C:\\x\\");
    }

    #[test]
    fn unix_trailing_backslash_and_system_hidden_names_are_handled() {
        #[cfg(not(windows))]
        assert_eq!(compute_path_prefix("/tmp/dir\\"), "/tmp/dir\\/");
        assert!(is_hidden_name(b".env"));
        assert!(is_hidden_name(b"~$doc.docx"));
        assert!(is_hidden_name(b"Desktop.ini"));
        assert!(is_hidden_name(b"Thumbs.db"));
        assert!(is_hidden_name(b"$RECYCLE.BIN"));
        assert!(!is_hidden_name(b"notes.txt"));
    }
}
