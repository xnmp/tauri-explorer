//! Plugin job control shared by every shell (#278, #2036): the
//! cancel/publish decision point and process-unique job ids. The app's
//! `plugin_job` keeps the Tauri event emission and output staging.

use crate::error::AppError;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

static NEXT_JOB_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Clone)]
pub struct JobControl {
    state: Arc<Mutex<JobState>>,
}

enum JobState {
    Active,
    Cancelled,
    Committed,
}

impl Default for JobControl {
    fn default() -> Self {
        Self::new()
    }
}

impl JobControl {
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(JobState::Active)),
        }
    }

    pub fn cancel(&self) -> bool {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if matches!(*state, JobState::Active) {
            *state = JobState::Cancelled;
            true
        } else {
            false
        }
    }

    pub fn has_published(&self) -> bool {
        matches!(
            *self.state.lock().unwrap_or_else(|e| e.into_inner()),
            JobState::Committed
        )
    }

    pub fn check(&self) -> Result<(), AppError> {
        if matches!(
            *self.state.lock().unwrap_or_else(|e| e.into_inner()),
            JobState::Cancelled
        ) {
            Err(AppError::Other("Plugin job cancelled".into()))
        } else {
            Ok(())
        }
    }

    /// Publication and cancellation share one decision point. Once a file is
    /// published, timeout cancellation cannot describe it as an unpublished job.
    pub fn publish<T>(&self, publish: impl FnOnce() -> Result<T, AppError>) -> Result<T, AppError> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if matches!(*state, JobState::Cancelled) {
            return Err(AppError::Other("Plugin job cancelled".into()));
        }
        let result = publish();
        if result.is_ok() {
            *state = JobState::Committed;
        }
        result
    }
}

/// Allocate a process-unique job id.
pub fn next_job_id() -> u64 {
    NEXT_JOB_ID.fetch_add(1, Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn job_ids_are_unique_and_increasing() {
        let a = next_job_id();
        let b = next_job_id();
        assert!(b > a);
    }
}
