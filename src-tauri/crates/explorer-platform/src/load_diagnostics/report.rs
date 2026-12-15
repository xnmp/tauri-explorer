//! Slow directory-load diagnosis, reportable record selection, and bounded
//! report formatting (#1022, #2188).
//!
//! Pure mirror of `src/lib/domain/load-diagnostics.ts` so both the WebView and
//! native shells produce identical slow-load report blocks without duplicating
//! formatting rules.

use super::filesystem::Category;
use super::trace::{NativeSnapshot, Outcome};
use super::{phase_name, Source, StoredRecord, IPC_GAP_MIN_MS};

/// A load still pending at this age is recorded while it is stuck.
pub const SLOW_LOAD_THRESHOLD_MS: u64 = 5_000;
/// Report-dialog default: records from the last 24 hours only.
pub const REPORTABLE_SLOW_LOAD_MAX_AGE_MS: f64 = 24.0 * 60.0 * 60.0 * 1000.0;
/// Maximum records included in a user report by default.
pub const MAX_REPORTED_SLOW_LOADS: usize = 3;
/// Must not exceed `MAX_DIAGNOSTICS_UNITS` in `user_report`.
pub const MAX_SLOW_LOAD_REPORT_UNITS: usize = 6_000;

/// The phase that best explains a slow directory load.
#[derive(Clone, Debug, PartialEq)]
pub struct SlowLoadCulprit {
    /// `native ` prefix for native phases, e.g. `native read-dir`.
    pub phase: String,
    pub label: String,
    pub duration_ms: f64,
    pub pending: bool,
}

/// Bounded report text and count of included slow-load records.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FittedSlowLoadReport {
    pub text: String,
    pub included: usize,
}

pub fn describe_phase(phase: &str) -> &str {
    match phase {
        "auto-enter" => "peeking single-subfolder chains before navigating",
        "queued" => "waiting behind an earlier listing in the same pane",
        "watch-ready" => "waiting for the directory-event channel / native session",
        "provider" => "plugin filesystem provider listing",
        "native" => "native listing command",
        "decode" => "decoding the listing",
        "test-hold" => "test probe hold",
        "publish" => "applying the listing",
        "project" => "filtering and sorting entries",
        "select" => "selecting the first entry",
        "owner-acquire" => "renderer ownership check",
        "resolve-path" => "resolving the path spelling",
        "blocking-queue" => "waiting for a native worker thread",
        "watch-lock" => "waiting for the global file-watcher lock",
        "watch-register" => "registering the file watcher",
        "root-metadata" => "stat of the folder itself",
        "read-dir" => "reading directory entries (readdir)",
        "entry-metadata" => "per-entry metadata (stat, symlink targets, git-repo probe)",
        "sort" => "sorting entries",
        "respond" => "handing the reply to Tauri",
        "serialize" => "encoding the reply for the webview",
        "ipc-reply" => "waiting on the IPC reply / webview",
        other => other,
    }
}

/// Diagnoses the phase that explains `record`'s delay: the pending phase while
/// the load is stuck, else the slowest one. Descends into the native breakdown
/// when the frontend's slowest/pending phase is `native` (unless the native
/// command already finished and most of the delay was the IPC reply gap).
pub fn diagnose_slow_load(record: &StoredRecord) -> Option<SlowLoadCulprit> {
    let frontend = record
        .record
        .phases
        .iter()
        .find(|phase| phase.pending)
        .or_else(|| {
            record.record.phases.iter().reduce(|best, span| {
                if span.duration_ms > best.duration_ms {
                    span
                } else {
                    best
                }
            })
        });
    if let (Some(fe), Some(native)) = (frontend, record.native.as_ref()) {
        if fe.phase == "native" && native.outcome != Outcome::Pending {
            let command_ms = native.elapsed_ms as f64;
            let gap = fe.duration_ms - command_ms;
            if gap >= IPC_GAP_MIN_MS && gap >= command_ms {
                return Some(SlowLoadCulprit {
                    phase: "ipc-reply".into(),
                    label: format!(
                        "native command finished in {}; {}",
                        format_seconds(command_ms),
                        describe_phase("ipc-reply")
                    ),
                    duration_ms: gap,
                    pending: fe.pending,
                });
            }
        }
    }
    let native = record.native.as_ref().and_then(|native| {
        native
            .phases
            .iter()
            .find(|phase| phase.pending)
            .or_else(|| {
                native.phases.iter().reduce(|best, span| {
                    if span.duration_ms > best.duration_ms {
                        span
                    } else {
                        best
                    }
                })
            })
    });
    if frontend.is_none_or(|phase| phase.phase == "native") {
        if let Some(native) = native {
            let name = phase_name(native.phase);
            return Some(SlowLoadCulprit {
                phase: format!("native {name}"),
                label: describe_phase(&name).to_owned(),
                duration_ms: native.duration_ms as f64,
                pending: native.pending,
            });
        }
    }
    let fe = frontend?;
    Some(SlowLoadCulprit {
        phase: fe.phase.clone(),
        label: describe_phase(&fe.phase).to_owned(),
        duration_ms: fe.duration_ms,
        pending: fe.pending,
    })
}

/// Formats `<13-digit epoch ms>-<base36 suffix>` trace IDs matching
/// `trace::valid_trace_id`.
pub fn format_trace_id(epoch_ms: u64, suffix: &str) -> String {
    let millis = format!("{epoch_ms:013}");
    let millis = &millis[millis.len() - 13..];
    let clean: String = suffix
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .take(16)
        .collect();
    let clean = if clean.is_empty() { "0" } else { &clean };
    format!("{millis}-{clean}")
}

/// Newest-first records captured within `max_age_ms` of `now_epoch_ms`, capped
/// at `limit`.
pub fn select_reportable_slow_loads(
    records: &[StoredRecord],
    now_epoch_ms: f64,
    max_age_ms: f64,
    limit: usize,
) -> Vec<StoredRecord> {
    let mut kept: Vec<StoredRecord> = records
        .iter()
        .filter(|record| {
            let captured = record.record.captured_at;
            captured.is_finite() && now_epoch_ms - captured <= max_age_ms
        })
        .cloned()
        .collect();
    kept.sort_by(|a, b| b.record.captured_at.total_cmp(&a.record.captured_at));
    kept.truncate(limit);
    kept
}

fn format_seconds(ms: f64) -> String {
    if !ms.is_finite() || ms < 0.0 {
        return "?".into();
    }
    if ms < 1000.0 {
        format!("{} ms", ms.round() as i64)
    } else {
        format!("{:.1} s", ms / 1000.0)
    }
}

fn format_iso_utc(epoch_ms: f64) -> String {
    if !epoch_ms.is_finite() || epoch_ms < 0.0 {
        return "1970-01-01T00:00:00.000Z".into();
    }
    let total_ms = epoch_ms.round() as u64;
    let ms = total_ms % 1000;
    let total_secs = total_ms / 1000;
    let sec = total_secs % 60;
    let min = (total_secs / 60) % 60;
    let hour = (total_secs / 3600) % 24;
    let days = (total_secs / 86_400) as i64;
    // Howard Hinnant's civil-from-days algorithm (UTC).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    format!("{year:04}-{m:02}-{d:02}T{hour:02}:{min:02}:{sec:02}.{ms:03}Z")
}

fn format_frontend_phases(record: &StoredRecord) -> String {
    record
        .record
        .phases
        .iter()
        .map(|phase| {
            format!(
                "{} {}{}",
                phase.phase,
                format_seconds(phase.duration_ms),
                if phase.pending { " (pending)" } else { "" }
            )
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

fn format_native(native: &NativeSnapshot) -> Vec<String> {
    let phases = native
        .phases
        .iter()
        .map(|phase| {
            format!(
                "{} {}{}",
                phase_name(phase.phase),
                format_seconds(phase.duration_ms as f64),
                if phase.pending { " (pending)" } else { "" }
            )
        })
        .collect::<Vec<_>>()
        .join(" · ");
    let mut lines = vec![format!(
        "   native: {}",
        if phases.is_empty() {
            "no phases recorded".into()
        } else {
            phases
        }
    )];
    let failed = if native.stat_failures > 0 {
        format!(" ({} failed)", native.stat_failures)
    } else {
        String::new()
    };
    lines.push(format!(
        "   entries: {} listed · {} statted{} · {} done · stat {} · symlink/git probes {} · {} symlinks · git probe {}",
        native.entries_listed,
        native.entries_statted,
        failed,
        native.entries_done,
        format_seconds(native.stat_ms as f64),
        format_seconds(native.resolve_ms as f64),
        native.symlinks,
        if native.git_repo_probe { "on" } else { "off" },
    ));
    // Counts and timings only: file names stay out of the public report text.
    if !native.stalled_entries.is_empty() {
        let longest = native
            .stalled_entries
            .iter()
            .map(|entry| entry.elapsed_ms)
            .max()
            .unwrap_or(0);
        lines.push(format!(
            "   stalled entries: {} (longest {})",
            native.stalled_entries.len(),
            format_seconds(longest as f64)
        ));
    }
    if let Some(slowest) = &native.slowest_entry {
        lines.push(format!(
            "   slowest single entry: {}",
            format_seconds(slowest.elapsed_ms as f64)
        ));
    }
    lines
}

fn category_label(category: Category) -> Option<&'static str> {
    match category {
        Category::Local | Category::Unknown => None,
        Category::Network => Some("network"),
        Category::NetworkFuse => Some("network-fuse"),
        Category::Fuse => Some("fuse"),
        Category::Removable => Some("removable"),
        Category::Memory => Some("memory"),
    }
}

fn format_filesystem(record: &StoredRecord) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    if let Some(fs) = &record.filesystem {
        if let Some(fs_type) = &fs.fs_type {
            if !fs_type.is_empty() {
                parts.push(fs_type.clone());
            }
        }
        if let Some(cat) = category_label(fs.category) {
            parts.push(cat.to_owned());
        }
        if let Some(mount) = &fs.mount_point {
            if !mount.is_empty() {
                parts.push(format!("mounted at {mount}"));
            }
        }
    }
    if let Some(drive) = &record.record.drive_kind {
        if !drive.is_empty() && drive != "fixed" {
            parts.push(format!("{drive} drive"));
        }
    }
    (!parts.is_empty()).then(|| format!("   filesystem: {}", parts.join(", ")))
}

fn format_slow_load_for_report(record: &StoredRecord, index: usize) -> String {
    let culprit = diagnose_slow_load(record);
    let status = if record.record.outcome == "pending" {
        "still pending when captured"
    } else {
        record.record.outcome.as_str()
    };
    let requested = record
        .record
        .requested_path
        .as_deref()
        .map(|req| format!(" (auto-entered from {req})"))
        .unwrap_or_default();
    let native_source = if record.source == Source::NativeWatchdog {
        " · captured natively"
    } else {
        ""
    };
    let mut lines = vec![
        format!("{}. {}{}", index + 1, record.record.path, requested),
        format!(
            "   {} · {} · {} · {}{}",
            format_iso_utc(record.record.started_at),
            format_seconds(record.record.elapsed_ms),
            status,
            record.record.reason,
            native_source,
        ),
    ];
    if let Some(culprit) = culprit {
        lines.push(format!(
            "   {}: {} — {} ({})",
            if culprit.pending {
                "stuck in"
            } else {
                "slowest"
            },
            culprit.phase,
            culprit.label,
            format_seconds(culprit.duration_ms),
        ));
    }
    if !record.record.phases.is_empty() {
        lines.push(format!("   frontend: {}", format_frontend_phases(record)));
    }
    if let Some(native) = &record.native {
        lines.extend(format_native(native));
    }
    if let Some(queued) = &record.record.queued_behind {
        lines.push(format!(
            "   queued behind: {} of {} ({})",
            queued.reason,
            queued.path,
            format_seconds(queued.elapsed_ms),
        ));
        if let Some(blocker_phase) = record.blocker.as_ref().and_then(|b| b.pending_phase) {
            lines.push(format!(
                "   blocker native phase: {}",
                phase_name(blocker_phase)
            ));
        }
    }
    if let Some(fs) = format_filesystem(record) {
        lines.push(fs);
    }
    if !record.record.others_in_flight.is_empty() {
        let others = record
            .record
            .others_in_flight
            .iter()
            .map(|other| {
                format!(
                    "{} ({}, {})",
                    other.path,
                    other.pending_phase.as_deref().unwrap_or("?"),
                    format_seconds(other.elapsed_ms),
                )
            })
            .collect::<Vec<_>>()
            .join("; ");
        lines.push(format!("   other loads in flight: {others}"));
    }
    lines.join("\n")
}

/// UTF-16 code units, matching the report relay's `MAX_DIAGNOSTICS_UNITS`.
fn utf16_units(text: &str) -> usize {
    text.encode_utf16().count()
}

/// Formats as many whole records as fit `max_units` UTF-16 code units, newest
/// first, and reports how many were included.
pub fn fit_slow_loads_for_report(
    records: &[StoredRecord],
    max_units: usize,
) -> FittedSlowLoadReport {
    let mut blocks: Vec<String> = Vec::new();
    let mut used = 0usize;
    for (index, record) in records.iter().enumerate() {
        let block = format_slow_load_for_report(record, index);
        let separator = if blocks.is_empty() { 0 } else { 2 };
        let block_units = utf16_units(&block);
        if used + separator + block_units <= max_units {
            blocks.push(block);
            used += separator + block_units;
            continue;
        }
        if blocks.is_empty() {
            let mut kept: Vec<&str> = Vec::new();
            for line in block.split('\n') {
                let candidate = if kept.is_empty() {
                    line.to_owned()
                } else {
                    format!("{}\n{line}", kept.join("\n"))
                };
                if utf16_units(&candidate) > max_units {
                    break;
                }
                kept.push(line);
            }
            if kept.is_empty() && max_units > 1 {
                let mut prefix = String::new();
                let mut units = 0usize;
                for ch in block.chars() {
                    let ch_units = ch.len_utf16();
                    if units + ch_units > max_units - 1 {
                        break;
                    }
                    prefix.push(ch);
                    units += ch_units;
                }
                prefix.push('…');
                blocks.push(prefix);
            } else if !kept.is_empty() {
                blocks.push(kept.join("\n"));
            }
        }
        break;
    }
    let included = blocks.len();
    FittedSlowLoadReport {
        text: blocks.join("\n\n"),
        included,
    }
}

pub fn format_slow_loads_for_report(records: &[StoredRecord], max_units: usize) -> String {
    fit_slow_loads_for_report(records, max_units).text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::load_diagnostics::filesystem::FilesystemInfo;
    use crate::load_diagnostics::trace::{EntryTiming, Phase, PhaseSnapshot};
    use crate::load_diagnostics::FrontendPhase;

    fn sample_record(id: &str, path: &str, outcome: &str, captured_at: f64) -> StoredRecord {
        StoredRecord {
            schema: 1,
            source: Source::Frontend,
            record: super::super::FrontendRecord {
                id: id.into(),
                path: path.into(),
                requested_path: None,
                pane: Some(1),
                reason: "navigate".into(),
                spinner_visible: true,
                started_at: captured_at - 5_200.0,
                captured_at,
                elapsed_ms: 5_200.0,
                threshold_ms: 5_000.0,
                outcome: outcome.into(),
                pending_phase: (outcome == "pending").then(|| "native".into()),
                phases: vec![FrontendPhase {
                    phase: "native".into(),
                    start_ms: 0.0,
                    duration_ms: 5_200.0,
                    pending: outcome == "pending",
                }],
                queued_behind: None,
                entries: None,
                drive_kind: None,
                since_boot_ms: None,
                others_in_flight: Vec::new(),
            },
            native: None,
            blocker: None,
            filesystem: None,
            app_version: "0.40.0".into(),
            os: "linux".into(),
        }
    }

    #[test]
    fn diagnoses_pending_native_phase_and_formats_without_entry_names() {
        let mut record = sample_record(
            "1700000000000-abc",
            "/mnt/nas/docs",
            "pending",
            1_700_000_005_200.0,
        );
        record.native = Some(NativeSnapshot {
            path: "/mnt/nas/docs".into(),
            elapsed_ms: 5_100,
            outcome: Outcome::Pending,
            pending_phase: Some(Phase::EntryMetadata),
            phases: vec![PhaseSnapshot {
                phase: Phase::EntryMetadata,
                start_ms: 100,
                duration_ms: 5_000,
                pending: true,
            }],
            entries_listed: 120,
            entries_statted: 40,
            stat_failures: 2,
            entries_done: 38,
            stat_ms: 4_800,
            resolve_ms: 200,
            symlinks: 3,
            git_repo_probe: true,
            stalled_entries: vec![EntryTiming {
                name: "secret-payroll.xlsx".into(),
                elapsed_ms: 4_500,
            }],
            slowest_entry: Some(EntryTiming {
                name: "secret-payroll.xlsx".into(),
                elapsed_ms: 4_500,
            }),
        });
        record.filesystem = Some(FilesystemInfo {
            fs_type: Some("nfs4".into()),
            mount_point: Some("/mnt/nas".into()),
            category: Category::Network,
        });

        let culprit = diagnose_slow_load(&record).expect("culprit");
        assert_eq!(culprit.phase, "native entry-metadata");
        assert!(culprit.pending);

        let fitted = fit_slow_loads_for_report(&[record], MAX_SLOW_LOAD_REPORT_UNITS);
        assert_eq!(fitted.included, 1);
        assert!(fitted.text.contains("1. /mnt/nas/docs"));
        assert!(fitted.text.contains("still pending when captured"));
        assert!(fitted.text.contains("stuck in: native entry-metadata"));
        assert!(fitted
            .text
            .contains("filesystem: nfs4, network, mounted at /mnt/nas"));
        assert!(fitted.text.contains("stalled entries: 1 (longest 4.5 s)"));
        assert!(!fitted.text.contains("secret-payroll.xlsx"));
    }

    #[test]
    fn diagnoses_ipc_reply_gap_when_native_finished_early() {
        let mut record = sample_record(
            "1700000000000-gap",
            "/home/user/big",
            "ok",
            1_700_000_005_200.0,
        );
        record.native = Some(NativeSnapshot {
            path: "/home/user/big".into(),
            elapsed_ms: 400,
            outcome: Outcome::Ok,
            pending_phase: None,
            phases: vec![PhaseSnapshot {
                phase: Phase::ReadDir,
                start_ms: 0,
                duration_ms: 400,
                pending: false,
            }],
            entries_listed: 10,
            entries_statted: 10,
            stat_failures: 0,
            entries_done: 10,
            stat_ms: 100,
            resolve_ms: 0,
            symlinks: 0,
            git_repo_probe: false,
            stalled_entries: Vec::new(),
            slowest_entry: None,
        });
        let culprit = diagnose_slow_load(&record).expect("culprit");
        assert_eq!(culprit.phase, "ipc-reply");
        assert!((culprit.duration_ms - 4_800.0).abs() < 0.01);
    }

    #[test]
    fn selects_newest_reportable_records_and_bounds_by_utf16_units() {
        let now = 1_700_100_000_000.0;
        let old = sample_record(
            "1700000000000-old",
            "/old",
            "ok",
            now - REPORTABLE_SLOW_LOAD_MAX_AGE_MS - 1.0,
        );
        let a = sample_record("1700000000000-a", "/a", "ok", now - 2_000.0);
        let b = sample_record("1700000000000-b", "/b", "ok", now - 1_000.0);
        let picked = select_reportable_slow_loads(
            &[old, a, b],
            now,
            REPORTABLE_SLOW_LOAD_MAX_AGE_MS,
            MAX_REPORTED_SLOW_LOADS,
        );
        assert_eq!(picked.len(), 2);
        assert_eq!(picked[0].record.path, "/b");
        assert_eq!(picked[1].record.path, "/a");

        let tiny = fit_slow_loads_for_report(&picked, 40);
        assert_eq!(tiny.included, 1);
        assert!(utf16_units(&tiny.text) <= 40);
        assert!(crate::load_diagnostics::trace::valid_trace_id(
            &format_trace_id(1_700_000_000_000, "Pane1_!")
        ));
    }
}
