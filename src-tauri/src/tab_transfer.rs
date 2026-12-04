//! Atomic cross-window tab transfer registry (#2007).
//!
//! Eliminates both the timeout-induced duplicate-tab race AND the post-claim
//! bail/throw tab-loss race in `window-handoff.ts`:
//!
//! Three-stage state machine under one mutex:
//! - `Pending -> Claimed` (`claim` by `target_window`): fences out sender cancel
//!   while the destination synchronously executes `adoptTab`.
//! - `Claimed -> Adopted` (`confirm` by `target_window`): commits adoption once
//!   `adoptTab` has succeeded.
//! - `Claimed -> Cancelled` (`release_claim` by `target_window`): rolls back if
//!   the destination bailed or `adoptTab` threw, so the sender keeps its tab!
//! - `Pending -> Cancelled` (`cancel` by `source_window`): permanently fences
//!   out any late target `claim`.
//! - `cancel` while `Claimed` returns `ClaimInProgress`, letting the sender
//!   re-check cleanly after a short tick instead of prematurely deleting or
//!   duplicating the tab.

use crate::error::AppError;
use serde::Serialize;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const TERMINAL_TTL: Duration = Duration::from_secs(300);
const MAX_ENTRIES: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TabTransferCancelOutcome {
    /// Cancelled before target adopted (or after target rolled back a failed claim);
    /// target is now permanently fenced out.
    Cancelled,
    /// Target already confirmed adoption before cancel arrived (lost-ACK recovery).
    AlreadyAdopted,
    /// Target has claimed the transfer and is mid-`adoptTab`; sender should re-check.
    ClaimInProgress,
    /// Transfer ID unknown or owned by a different source window.
    Unknown,
}

#[derive(Debug, Clone)]
enum TransferStage {
    Pending {
        source_window: String,
        target_window: String,
        created_at: Instant,
    },
    Claimed {
        source_window: String,
        target_window: String,
        claimed_at: Instant,
    },
    Adopted {
        source_window: String,
        settled_at: Instant,
    },
    Cancelled {
        source_window: String,
        settled_at: Instant,
    },
}

impl TransferStage {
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

#[derive(Default)]
struct TransferRegistry {
    entries: HashMap<String, TransferStage>,
}

impl TransferRegistry {
    fn prune(&mut self, now: Instant) {
        self.entries.retain(|_, stage| {
            stage
                .settled_at()
                .is_none_or(|t| now.saturating_duration_since(t) < TERMINAL_TTL)
        });
        while self.entries.len() >= MAX_ENTRIES {
            // Always prefer evicting terminal entries before touching any active Pending/Claimed entry.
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
            let Some(victim) = victim else { break };
            self.entries.remove(&victim);
        }
    }

    fn begin(
        &mut self,
        request_id: String,
        source_window: String,
        target_window: String,
        now: Instant,
    ) -> bool {
        if request_id.is_empty() || source_window.is_empty() || target_window.is_empty() {
            return false;
        }
        self.prune(now);
        if self.entries.contains_key(&request_id) {
            return false;
        }
        self.entries.insert(
            request_id,
            TransferStage::Pending {
                source_window,
                target_window,
                created_at: now,
            },
        );
        true
    }

    /// Atomically claim a `Pending` transfer (`Pending -> Claimed`) for `target_window`.
    fn claim(&mut self, request_id: &str, target_window: &str, now: Instant) -> bool {
        self.prune(now);
        let Some(stage) = self.entries.get_mut(request_id) else {
            return false;
        };
        match stage {
            TransferStage::Pending {
                source_window,
                target_window: expected_target,
                ..
            } if expected_target == target_window => {
                *stage = TransferStage::Claimed {
                    source_window: source_window.clone(),
                    target_window: expected_target.clone(),
                    claimed_at: now,
                };
                true
            }
            _ => false,
        }
    }

    /// Confirm adoption (`Claimed -> Adopted`) once `adoptTab` succeeds.
    fn confirm(&mut self, request_id: &str, target_window: &str, now: Instant) -> bool {
        self.prune(now);
        let Some(stage) = self.entries.get_mut(request_id) else {
            return false;
        };
        match stage {
            TransferStage::Claimed {
                source_window,
                target_window: expected_target,
                ..
            } if expected_target == target_window => {
                *stage = TransferStage::Adopted {
                    source_window: source_window.clone(),
                    settled_at: now,
                };
                true
            }
            _ => false,
        }
    }

    /// Roll back a `Claimed` transfer (`Claimed -> Cancelled`) if the destination
    /// disposed/rejected/threw before completing `adoptTab`, preventing tab loss.
    fn release_claim(&mut self, request_id: &str, target_window: &str, now: Instant) -> bool {
        self.prune(now);
        let Some(stage) = self.entries.get_mut(request_id) else {
            return false;
        };
        match stage {
            TransferStage::Claimed {
                source_window,
                target_window: expected_target,
                ..
            } if expected_target == target_window => {
                *stage = TransferStage::Cancelled {
                    source_window: source_window.clone(),
                    settled_at: now,
                };
                true
            }
            _ => false,
        }
    }

    /// Atomically cancel a `Pending` transfer from `source_window`, or report
    /// `AlreadyAdopted` / `ClaimInProgress` if the target already claimed/adopted.
    fn cancel(
        &mut self,
        request_id: &str,
        source_window: &str,
        now: Instant,
    ) -> TabTransferCancelOutcome {
        self.prune(now);
        let Some(stage) = self.entries.get_mut(request_id) else {
            return TabTransferCancelOutcome::Unknown;
        };
        match stage {
            TransferStage::Pending {
                source_window: expected_source,
                ..
            } if expected_source == source_window => {
                *stage = TransferStage::Cancelled {
                    source_window: expected_source.clone(),
                    settled_at: now,
                };
                TabTransferCancelOutcome::Cancelled
            }
            TransferStage::Claimed {
                source_window: expected_source,
                ..
            } if expected_source == source_window => TabTransferCancelOutcome::ClaimInProgress,
            TransferStage::Adopted {
                source_window: expected_source,
                ..
            } if expected_source == source_window => TabTransferCancelOutcome::AlreadyAdopted,
            TransferStage::Cancelled {
                source_window: expected_source,
                ..
            } if expected_source == source_window => TabTransferCancelOutcome::Cancelled,
            _ => TabTransferCancelOutcome::Unknown,
        }
    }
}

static REGISTRY: OnceLock<Mutex<TransferRegistry>> = OnceLock::new();

fn registry() -> &'static Mutex<TransferRegistry> {
    REGISTRY.get_or_init(|| Mutex::new(TransferRegistry::default()))
}

#[tauri::command]
pub async fn tab_transfer_begin(
    source_window: String,
    target_window: String,
    request_id: String,
) -> Result<bool, AppError> {
    let mut guard = registry()
        .lock()
        .map_err(|e| AppError::Other(format!("tab transfer registry poisoned: {e}")))?;
    Ok(guard.begin(request_id, source_window, target_window, Instant::now()))
}

#[tauri::command]
pub async fn tab_transfer_claim(
    request_id: String,
    target_window: String,
) -> Result<bool, AppError> {
    let mut guard = registry()
        .lock()
        .map_err(|e| AppError::Other(format!("tab transfer registry poisoned: {e}")))?;
    Ok(guard.claim(&request_id, &target_window, Instant::now()))
}

#[tauri::command]
pub async fn tab_transfer_confirm(
    request_id: String,
    target_window: String,
) -> Result<bool, AppError> {
    let mut guard = registry()
        .lock()
        .map_err(|e| AppError::Other(format!("tab transfer registry poisoned: {e}")))?;
    Ok(guard.confirm(&request_id, &target_window, Instant::now()))
}

#[tauri::command]
pub async fn tab_transfer_release_claim(
    request_id: String,
    target_window: String,
) -> Result<bool, AppError> {
    let mut guard = registry()
        .lock()
        .map_err(|e| AppError::Other(format!("tab transfer registry poisoned: {e}")))?;
    Ok(guard.release_claim(&request_id, &target_window, Instant::now()))
}

#[tauri::command]
pub async fn tab_transfer_cancel(
    request_id: String,
    source_window: String,
) -> Result<TabTransferCancelOutcome, AppError> {
    let mut guard = registry()
        .lock()
        .map_err(|e| AppError::Other(format!("tab transfer registry poisoned: {e}")))?;
    Ok(guard.cancel(&request_id, &source_window, Instant::now()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancel_before_claim_fences_out_late_target_adoption() {
        let mut reg = TransferRegistry::default();
        let t0 = Instant::now();
        assert!(reg.begin("req-1".into(), "main".into(), "win-2".into(), t0));
        assert_eq!(
            reg.cancel("req-1", "main", t0 + Duration::from_millis(50)),
            TabTransferCancelOutcome::Cancelled
        );
        assert!(!reg.claim("req-1", "win-2", t0 + Duration::from_millis(60)));
    }

    #[test]
    fn claim_and_confirm_reports_already_adopted_for_lost_ack_recovery() {
        let mut reg = TransferRegistry::default();
        let t0 = Instant::now();
        assert!(reg.begin("req-2".into(), "main".into(), "win-2".into(), t0));
        assert!(reg.claim("req-2", "win-2", t0 + Duration::from_millis(10)));
        // Mid-adopt cancel reports ClaimInProgress (neither drops nor duplicates).
        assert_eq!(
            reg.cancel("req-2", "main", t0 + Duration::from_millis(12)),
            TabTransferCancelOutcome::ClaimInProgress
        );
        // Once adoptTab succeeds and confirms, cancel reports AlreadyAdopted.
        assert!(reg.confirm("req-2", "win-2", t0 + Duration::from_millis(15)));
        assert_eq!(
            reg.cancel("req-2", "main", t0 + Duration::from_millis(20)),
            TabTransferCancelOutcome::AlreadyAdopted
        );
    }

    #[test]
    fn release_claim_on_target_failure_rolls_back_to_cancelled_so_sender_keeps_tab() {
        let mut reg = TransferRegistry::default();
        let t0 = Instant::now();
        assert!(reg.begin("req-loss".into(), "main".into(), "win-2".into(), t0));
        assert!(reg.claim("req-loss", "win-2", t0 + Duration::from_millis(5)));
        assert!(reg.release_claim("req-loss", "win-2", t0 + Duration::from_millis(8)));
        assert_eq!(
            reg.cancel("req-loss", "main", t0 + Duration::from_millis(20)),
            TabTransferCancelOutcome::Cancelled
        );
        // Cannot be confirmed after rollback.
        assert!(!reg.confirm("req-loss", "win-2", t0 + Duration::from_millis(25)));
    }

    #[test]
    fn wrong_window_cannot_claim_confirm_or_cancel() {
        let mut reg = TransferRegistry::default();
        let t0 = Instant::now();
        assert!(reg.begin("req-3".into(), "main".into(), "win-2".into(), t0));
        assert!(!reg.claim("req-3", "win-3", t0));
        assert_eq!(
            reg.cancel("req-3", "win-2", t0),
            TabTransferCancelOutcome::Unknown
        );
        assert!(reg.claim("req-3", "win-2", t0));
        assert!(!reg.confirm("req-3", "win-3", t0));
        assert!(!reg.release_claim("req-3", "win-3", t0));
        assert!(reg.confirm("req-3", "win-2", t0));
    }

    #[test]
    fn prune_evicts_terminal_entries_before_active_pending_entries() {
        let mut reg = TransferRegistry::default();
        let t0 = Instant::now();
        assert!(reg.begin("pending-old".into(), "main".into(), "win-2".into(), t0));
        for i in 0..MAX_ENTRIES {
            let id = format!("term-{i}");
            assert!(reg.begin(
                id.clone(),
                "main".into(),
                "win-2".into(),
                t0 + Duration::from_millis(i as u64 + 1)
            ));
            assert_eq!(
                reg.cancel(&id, "main", t0 + Duration::from_millis(i as u64 + 2)),
                TabTransferCancelOutcome::Cancelled
            );
        }
        // `pending-old` must still be alive despite being older than every terminal entry!
        assert!(reg.claim("pending-old", "win-2", t0 + Duration::from_secs(10)));
    }

    #[test]
    fn terminal_entries_expire_after_ttl() {
        let mut reg = TransferRegistry::default();
        let t0 = Instant::now();
        assert!(reg.begin("req-4".into(), "main".into(), "win-2".into(), t0));
        assert_eq!(
            reg.cancel("req-4", "main", t0 + Duration::from_secs(1)),
            TabTransferCancelOutcome::Cancelled
        );
        assert_eq!(
            reg.cancel("req-4", "main", t0 + TERMINAL_TTL + Duration::from_secs(2)),
            TabTransferCancelOutcome::Unknown
        );
    }
}
