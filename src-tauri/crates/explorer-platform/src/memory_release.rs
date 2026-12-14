//! Return freed heap memory to the OS after large directory listings (#1416).
//!
//! A large listing allocates hundreds of megabytes for a moment: the parallel
//! scan's per-entry paths and metadata on rayon workers, the sort keys, the
//! entry vector and the encoded reply. glibc retained most of it:
//!
//! - It serves each thread from its own arena (up to eight per core) and keeps
//!   freed memory in the arena that allocated it. `free` returns only an
//!   arena's top beyond the trim threshold; free pages between live chunks
//!   stay resident until `malloc_trim` walks the arena.
//! - Its mmap threshold is dynamic: freeing one large mmapped buffer raises the
//!   threshold to that size (up to 32 MiB) and the trim threshold to twice it,
//!   so every later multi-megabyte buffer (scan vectors, the reply) comes from
//!   an arena heap, and up to 64 MiB of free top per arena stays resident.
//!
//! Measured on the release build, each 100k-entry folder opened left 30-90 MB
//! more in the app process, still there after navigating away. Fixing both
//! thresholds at glibc's own defaults (which disables the dynamic raise) keeps
//! large buffers in mmap, returned when freed, and lets `free` trim arena tops;
//! `malloc_trim(0)` after a large listing returns the free pages inside every
//! arena. Neither changed folder-open time (see docs/performance.md).
//!
//! Linux/glibc only (the module is compiled nowhere else): other platforms'
//! allocators were not measured here. A shell calls [`configure_allocator`]
//! once at startup and [`listing_encoded`] once it has encoded or consumed
//! each directory listing (#2168).
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

/// Listings at least this large release memory once they are encoded. A 10k
/// listing's transient allocations are a few megabytes; smaller ones are noise.
const LARGE_LISTING_ENTRIES: usize = 10_000;

/// When to release, as a pure function of completed listings.
///
/// A large listing releases right after its reply is encoded, which returns
/// the scan's transient memory; the reply bytes are freed only once the
/// webview has taken them. (In the Tauri app a large listing's entries are
/// freed by `files::listing_reaper`, which releases on its own through
/// [`listing_freed`]; smaller or still-cached ones are freed inline.) That
/// memory is owed one more release, paid when the next listing of any size is
/// encoded, by which time the previous reply has been delivered.
#[derive(Debug, Default)]
struct ReleasePolicy {
    owed: bool,
}

impl ReleasePolicy {
    /// Record an encoded listing of `entries` entries; true when freed memory
    /// should be returned now.
    fn listing_encoded(&mut self, entries: usize) -> bool {
        let large = entries >= LARGE_LISTING_ENTRIES;
        let release = large || self.owed;
        self.owed = large;
        release
    }
}

static POLICY: Mutex<ReleasePolicy> = Mutex::new(ReleasePolicy { owed: false });
/// Coalesces releases: one queued release covers every listing before it runs.
static QUEUED: AtomicBool = AtomicBool::new(false);

/// Called once a directory listing of `entries` entries has been encoded (or,
/// in a shell without an encoded reply, consumed).
pub fn listing_encoded(entries: usize) {
    let release = POLICY
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .listing_encoded(entries);
    if !release || QUEUED.swap(true, Ordering::AcqRel) {
        return;
    }
    // Off the IPC path: trimming walks every arena (a few milliseconds).
    crate::executor::spawn_blocking(|| {
        QUEUED.store(false, Ordering::Release);
        release_freed_memory();
    });
}

/// Called once a deferred listing's entries have been freed off the reply
/// path (the app's `files::listing_reaper`, #1417), on the freeing thread, so
/// the release costs no reply time.
pub fn listing_freed(entries: usize) {
    if entries >= LARGE_LISTING_ENTRIES {
        release_freed_memory();
    }
}

/// glibc's default mmap and trim thresholds (128 KiB), set explicitly so they
/// stay fixed instead of rising after the first large free.
const FIXED_THRESHOLD: libc::c_int = 128 * 1024;

/// Call once at startup, before any large allocation.
pub fn configure_allocator() {
    // SAFETY: mallopt only adjusts allocator tuning parameters; a rejected
    // value leaves the previous setting in place.
    unsafe {
        libc::mallopt(libc::M_MMAP_THRESHOLD, FIXED_THRESHOLD);
        libc::mallopt(libc::M_TRIM_THRESHOLD, FIXED_THRESHOLD);
    }
}

fn release_freed_memory() {
    // SAFETY: malloc_trim only returns free pages to the kernel; it takes each
    // arena's lock and has no preconditions on the caller.
    unsafe {
        libc::malloc_trim(0);
    }
}

#[cfg(test)]
#[path = "../test_support/memory_release.rs"]
mod tests;
