//! Atomic cross-window tab transfer registry (#2007) and tab tear-off target
//! resolution (`src-tauri/src/tab_transfer.rs`, `src/lib/domain/tab-drag.ts`,
//! `src/lib/state/tab-transfer.ts`).
//!
//! Three-stage state machine:
//! - `Pending -> Claimed` (`claim` by `target`): fences out sender cancel while
//!   the destination executes `adopt_tab`.
//! - `Claimed -> Adopted` (`confirm` by `target`): commits adoption once the
//!   destination tab is created.
//! - `Claimed -> Cancelled` (`release_claim` by `target`): rolls back if the
//!   destination closed or rejected adoption, so the sender retains its tab.
//! - `Pending -> Cancelled` (`cancel` by `source`): fences out late claims.
//! - `cancel` while `Claimed` returns `ClaimInProgress`.

use std::collections::HashMap;
use std::time::{Duration, Instant};

/// How far vertically outside the strip a tab drag must move to tear off
/// (`DETACH_THRESHOLD_PX` in `src/lib/domain/tab-drag.ts`).
pub const DETACH_THRESHOLD_PX: f32 = 36.0;

/// Cursor offset when positioning a torn-off window (`window-launch.ts`).
pub const TEAR_OFF_OFFSET_X: f32 = 120.0;
pub const TEAR_OFF_OFFSET_Y: f32 = 16.0;

pub const TERMINAL_TTL: Duration = Duration::from_secs(300);
pub const MAX_ENTRIES: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CancelOutcome {
    /// Cancelled before target adopted (or after target rolled back a failed claim).
    Cancelled,
    /// Target already confirmed adoption before cancel arrived.
    AlreadyAdopted,
    /// Target has claimed the transfer and is mid-adopt.
    ClaimInProgress,
    /// Transfer ID unknown or owned by a different source window.
    Unknown,
}

#[derive(Debug, Clone)]
enum Stage {
    Pending {
        source: u64,
        target: u64,
        created_at: Instant,
    },
    Claimed {
        source: u64,
        target: u64,
        claimed_at: Instant,
    },
    Adopted {
        source: u64,
        settled_at: Instant,
    },
    Cancelled {
        source: u64,
        settled_at: Instant,
    },
}

impl Stage {
    fn settled_at(&self) -> Option<Instant> {
        match self {
            Self::Pending { .. } | Self::Claimed { .. } => None,
            Self::Adopted { settled_at, .. } | Self::Cancelled { settled_at, .. } => {
                Some(*settled_at)
            }
        }
    }

    fn timestamp(&self) -> Instant {
        match self {
            Self::Pending { created_at, .. } => *created_at,
            Self::Claimed { claimed_at, .. } => *claimed_at,
            Self::Adopted { settled_at, .. } | Self::Cancelled { settled_at, .. } => *settled_at,
        }
    }
}

/// Process-wide atomic transfer registry (#2007).
#[derive(Debug, Default)]
pub struct TransferRegistry {
    entries: HashMap<String, Stage>,
    next_id: u64,
}

impl TransferRegistry {
    pub fn alloc_id(&mut self) -> String {
        self.next_id += 1;
        format!("xfer-{}", self.next_id)
    }

    fn prune(&mut self, now: Instant) {
        self.entries.retain(|_, stage| {
            stage
                .settled_at()
                .is_none_or(|t| now.saturating_duration_since(t) < TERMINAL_TTL)
        });
        while self.entries.len() >= MAX_ENTRIES {
            let victim = self
                .entries
                .iter()
                .filter(|(_, stage)| stage.settled_at().is_some())
                .min_by_key(|(_, stage)| stage.timestamp())
                .or_else(|| {
                    self.entries
                        .iter()
                        .min_by_key(|(_, stage)| stage.timestamp())
                })
                .map(|(k, _)| k.clone());
            let Some(victim) = victim else {
                break;
            };
            self.entries.remove(&victim);
        }
    }

    pub fn begin(&mut self, request_id: String, source: u64, target: u64, now: Instant) -> bool {
        if request_id.is_empty() || source == 0 || target == 0 || source == target {
            return false;
        }
        self.prune(now);
        if self.entries.contains_key(&request_id) {
            return false;
        }
        self.entries.insert(
            request_id,
            Stage::Pending {
                source,
                target,
                created_at: now,
            },
        );
        true
    }

    pub fn claim(&mut self, request_id: &str, target: u64, now: Instant) -> bool {
        self.prune(now);
        let Some(stage) = self.entries.get_mut(request_id) else {
            return false;
        };
        match *stage {
            Stage::Pending {
                source,
                target: expected_target,
                ..
            } if expected_target == target => {
                *stage = Stage::Claimed {
                    source,
                    target: expected_target,
                    claimed_at: now,
                };
                true
            }
            _ => false,
        }
    }

    pub fn confirm(&mut self, request_id: &str, target: u64, now: Instant) -> bool {
        self.prune(now);
        let Some(stage) = self.entries.get_mut(request_id) else {
            return false;
        };
        match *stage {
            Stage::Claimed {
                source,
                target: expected_target,
                ..
            } if expected_target == target => {
                *stage = Stage::Adopted {
                    source,
                    settled_at: now,
                };
                true
            }
            _ => false,
        }
    }

    pub fn release_claim(&mut self, request_id: &str, target: u64, now: Instant) -> bool {
        self.prune(now);
        let Some(stage) = self.entries.get_mut(request_id) else {
            return false;
        };
        match *stage {
            Stage::Claimed {
                source,
                target: expected_target,
                ..
            } if expected_target == target => {
                *stage = Stage::Cancelled {
                    source,
                    settled_at: now,
                };
                true
            }
            _ => false,
        }
    }

    pub fn cancel(&mut self, request_id: &str, source: u64, now: Instant) -> CancelOutcome {
        self.prune(now);
        let Some(stage) = self.entries.get_mut(request_id) else {
            return CancelOutcome::Unknown;
        };
        match *stage {
            Stage::Pending {
                source: expected_source,
                ..
            } if expected_source == source => {
                *stage = Stage::Cancelled {
                    source: expected_source,
                    settled_at: now,
                };
                CancelOutcome::Cancelled
            }
            Stage::Claimed {
                source: expected_source,
                ..
            } if expected_source == source => CancelOutcome::ClaimInProgress,
            Stage::Adopted {
                source: expected_source,
                ..
            } if expected_source == source => CancelOutcome::AlreadyAdopted,
            Stage::Cancelled {
                source: expected_source,
                ..
            } if expected_source == source => CancelOutcome::Cancelled,
            _ => CancelOutcome::Unknown,
        }
    }
}

/// Visible window rectangle in screen coordinates for drop hit-testing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WindowRect {
    pub id: u64,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub visible: bool,
}

impl WindowRect {
    pub fn contains(&self, sx: f32, sy: f32) -> bool {
        self.visible && sx >= self.x && sx < self.x + self.w && sy >= self.y && sy < self.y + self.h
    }
}

/// Returns the first visible window containing `(sx, sy)` (`windowAtScreenPos`).
/// Hidden windows (such as parked windows) are skipped. Non-explorer windows
/// (such as pickers) are still returned when visible so dropping over them
/// rejects cleanly instead of tearing off a new window over the picker.
pub fn window_at_screen_pos(windows: &[WindowRect], sx: f32, sy: f32) -> Option<u64> {
    windows.iter().find(|w| w.contains(sx, sy)).map(|w| w.id)
}

/// The window a tab dragged out of `source` lands in when released at
/// `(sx, sy)`: the source itself whenever it contains the point, so a release
/// just below its own strip stays put (`WindowTabBar.svelte`: "released over
/// our own window, but not the tab strip: no-op") even where another window
/// overlaps it; otherwise the first other visible window containing the
/// point, as [`window_at_screen_pos`]. The WebView walks Tauri's window
/// list, which has no stacking order, so between two overlapping other
/// windows neither shell knows the topmost: callers pass the newest first.
pub fn release_target(windows: &[WindowRect], source: u64, sx: f32, sy: f32) -> Option<u64> {
    if windows.iter().any(|w| w.id == source && w.contains(sx, sy)) {
        return Some(source);
    }
    window_at_screen_pos(windows, sx, sy)
}

/// Whether a tab drag outside the strip has crossed the vertical tear-off
/// threshold (`DETACH_THRESHOLD_PX`, scaled by UI zoom).
pub fn should_vertical_detach(
    start_y: f32,
    current_y: f32,
    outside_strip: bool,
    scale: f32,
) -> bool {
    outside_strip && (current_y - start_y).abs() > DETACH_THRESHOLD_PX * scale.max(0.5)
}

/// What happens when a dragged tab is released outside its source tab strip.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum OutsideDrop {
    /// Released over the source window (below vertical detach threshold): stay.
    Stay,
    /// Released over another visible window: attempt transfer to `target`.
    TransferTo(u64),
    /// Released on the desktop (no visible window under cursor): tear off.
    TearOff { origin_x: f32, origin_y: f32 },
}

pub fn resolve_outside_drop(
    source_id: u64,
    target_id: Option<u64>,
    screen_x: f32,
    screen_y: f32,
) -> OutsideDrop {
    match target_id {
        Some(id) if id == source_id => OutsideDrop::Stay,
        Some(id) => OutsideDrop::TransferTo(id),
        None => OutsideDrop::TearOff {
            origin_x: screen_x - TEAR_OFF_OFFSET_X,
            origin_y: screen_y - TEAR_OFF_OFFSET_Y,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancel_before_claim_fences_out_late_target_adoption() {
        let mut reg = TransferRegistry::default();
        let t0 = Instant::now();
        assert!(reg.begin("req-1".into(), 1, 2, t0));
        assert_eq!(
            reg.cancel("req-1", 1, t0 + Duration::from_millis(50)),
            CancelOutcome::Cancelled
        );
        assert!(!reg.claim("req-1", 2, t0 + Duration::from_millis(60)));
    }

    #[test]
    fn claim_and_confirm_reports_already_adopted_and_claim_in_progress() {
        let mut reg = TransferRegistry::default();
        let t0 = Instant::now();
        assert!(reg.begin("req-2".into(), 1, 2, t0));
        assert!(reg.claim("req-2", 2, t0 + Duration::from_millis(10)));
        assert_eq!(
            reg.cancel("req-2", 1, t0 + Duration::from_millis(12)),
            CancelOutcome::ClaimInProgress
        );
        assert!(reg.confirm("req-2", 2, t0 + Duration::from_millis(15)));
        assert_eq!(
            reg.cancel("req-2", 1, t0 + Duration::from_millis(20)),
            CancelOutcome::AlreadyAdopted
        );
    }

    #[test]
    fn release_claim_rolls_back_to_cancelled_so_sender_keeps_tab() {
        let mut reg = TransferRegistry::default();
        let t0 = Instant::now();
        assert!(reg.begin("req-loss".into(), 1, 2, t0));
        assert!(reg.claim("req-loss", 2, t0 + Duration::from_millis(5)));
        assert!(reg.release_claim("req-loss", 2, t0 + Duration::from_millis(8)));
        assert_eq!(
            reg.cancel("req-loss", 1, t0 + Duration::from_millis(20)),
            CancelOutcome::Cancelled
        );
        assert!(!reg.confirm("req-loss", 2, t0 + Duration::from_millis(25)));
    }

    #[test]
    fn wrong_window_cannot_claim_confirm_or_cancel_and_self_transfer_rejected() {
        let mut reg = TransferRegistry::default();
        let t0 = Instant::now();
        assert!(!reg.begin("self".into(), 1, 1, t0));
        assert!(reg.begin("req-3".into(), 1, 2, t0));
        assert!(!reg.claim("req-3", 3, t0));
        assert_eq!(reg.cancel("req-3", 2, t0), CancelOutcome::Unknown);
        assert!(reg.claim("req-3", 2, t0));
        assert!(!reg.confirm("req-3", 3, t0));
        assert!(!reg.release_claim("req-3", 3, t0));
        assert!(reg.confirm("req-3", 2, t0));
    }

    #[test]
    fn prune_evicts_terminal_entries_before_active_pending_entries() {
        let mut reg = TransferRegistry::default();
        let t0 = Instant::now();
        assert!(reg.begin("pending-old".into(), 1, 2, t0));
        for i in 0..MAX_ENTRIES {
            let id = format!("term-{i}");
            assert!(reg.begin(id.clone(), 1, 2, t0 + Duration::from_millis(i as u64 + 1)));
            assert_eq!(
                reg.cancel(&id, 1, t0 + Duration::from_millis(i as u64 + 2)),
                CancelOutcome::Cancelled
            );
        }
        assert!(reg.claim("pending-old", 2, t0 + Duration::from_secs(10)));
    }

    #[test]
    fn screen_hit_test_and_detach_threshold_rules() {
        let windows = [
            WindowRect {
                id: 1,
                x: 0.0,
                y: 0.0,
                w: 800.0,
                h: 600.0,
                visible: true,
            },
            WindowRect {
                id: 2,
                x: 900.0,
                y: 0.0,
                w: 800.0,
                h: 600.0,
                visible: false,
            },
            WindowRect {
                id: 3,
                x: 900.0,
                y: 0.0,
                w: 800.0,
                h: 600.0,
                visible: true,
            },
        ];
        assert_eq!(window_at_screen_pos(&windows, 100.0, 100.0), Some(1));
        assert_eq!(
            window_at_screen_pos(&windows, 950.0, 100.0),
            Some(3),
            "hidden window 2 is skipped"
        );
        assert_eq!(window_at_screen_pos(&windows, 2000.0, 100.0), None);

        // Window 3 overlaps window 1 and is listed first: a release inside
        // the source resolves to the source; outside it, to the overlap.
        let overlapping = [
            WindowRect {
                id: 3,
                x: 30.0,
                y: 30.0,
                w: 800.0,
                h: 600.0,
                visible: true,
            },
            windows[0],
        ];
        assert_eq!(release_target(&overlapping, 1, 100.0, 100.0), Some(1));
        assert_eq!(release_target(&overlapping, 1, 820.0, 100.0), Some(3));
        assert_eq!(release_target(&overlapping, 3, 100.0, 100.0), Some(3));
        assert_eq!(release_target(&overlapping, 1, 2000.0, 100.0), None);
        let mut hidden_source = overlapping;
        hidden_source[1].visible = false;
        assert_eq!(release_target(&hidden_source, 1, 100.0, 100.0), Some(3));

        assert!(!should_vertical_detach(20.0, 50.0, true, 1.0));
        assert!(should_vertical_detach(20.0, 57.0, true, 1.0));
        assert!(!should_vertical_detach(20.0, 100.0, false, 1.0));

        assert_eq!(
            resolve_outside_drop(1, Some(1), 200.0, 200.0),
            OutsideDrop::Stay
        );
        assert_eq!(
            resolve_outside_drop(1, Some(3), 950.0, 100.0),
            OutsideDrop::TransferTo(3)
        );
        assert_eq!(
            resolve_outside_drop(1, None, 1500.0, 100.0),
            OutsideDrop::TearOff {
                origin_x: 1380.0,
                origin_y: 84.0
            }
        );
    }
}
