//! What the threads of one copy share: its progress, its buffers and its first
//! failure, which ends the others' work too.

use crate::{error::AppError, progress::ProgressTracker};
use std::{
    path::Path,
    sync::{Mutex, MutexGuard, PoisonError},
};

pub const COPY_BUFFER_BYTES: usize = 1024 * 1024;

/// Told by whichever thread copies, one at a time.
pub trait CopyProgress: Send {
    fn check_cancelled(&mut self) -> Result<(), AppError>;
    fn advance(&mut self, bytes: u64, current_file: &Path) -> Result<(), AppError>;
}

impl CopyProgress for ProgressTracker<'_> {
    fn check_cancelled(&mut self) -> Result<(), AppError> {
        ProgressTracker::check_cancelled(self)
    }

    fn advance(&mut self, bytes: u64, current_file: &Path) -> Result<(), AppError> {
        ProgressTracker::advance(self, bytes, current_file)
    }
}

pub struct CopyState<'a, P> {
    running: Mutex<Running<'a, P>>,
    /// Copy buffers no file is using.
    buffers: Mutex<Vec<Vec<u8>>>,
}

struct Running<'a, P> {
    progress: &'a mut P,
    failure: Option<AppError>,
}

impl<'a, P: CopyProgress> CopyState<'a, P> {
    pub fn new(progress: &'a mut P) -> Self {
        Self {
            running: Mutex::new(Running {
                progress,
                failure: None,
            }),
            buffers: Mutex::default(),
        }
    }

    /// An error once the copy is cancelled or has failed on any thread.
    pub fn check_cancelled(&self) -> Result<(), AppError> {
        self.running()?.progress.check_cancelled()
    }

    pub fn advance(&self, bytes: u64, current_file: &Path) -> Result<(), AppError> {
        self.running()?.progress.advance(bytes, current_file)
    }

    fn running(&self) -> Result<MutexGuard<'_, Running<'a, P>>, AppError> {
        let running = lock(&self.running);
        match running.failure {
            None => Ok(running),
            Some(_) => Err(stopped()),
        }
    }

    /// Ends the work of every thread when `result`, one entry's, is an error.
    pub fn or_stop(&self, result: Result<(), AppError>) -> Result<(), AppError> {
        result.map_err(|error| {
            lock(&self.running).failure.get_or_insert(error);
            stopped()
        })
    }

    /// `result` of the whole copy, with the failure that ended it.
    pub fn outcome<T>(&self, result: Result<T, AppError>) -> Result<T, AppError> {
        result.map_err(|error| lock(&self.running).failure.take().unwrap_or(error))
    }

    pub fn with_buffer<T>(&self, work: impl FnOnce(&mut [u8]) -> T) -> T {
        let free = lock(&self.buffers).pop();
        let mut buffer = free.unwrap_or_else(|| vec![0; COPY_BUFFER_BYTES]);
        let result = work(&mut buffer);
        lock(&self.buffers).push(buffer);
        result
    }
}

/// Replaced by the first failure in [`CopyState::outcome`].
fn stopped() -> AppError {
    AppError::Other("Another part of the copy failed".into())
}

/// A panic elsewhere already ends the copy; what it held is still sound.
fn lock<T>(shared: &Mutex<T>) -> MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_failure_stops_the_others_and_is_the_one_reported() {
        let mut tracker = ProgressTracker::new(None, "", "", 0, 0, None);
        let state = CopyState::new(&mut tracker);
        state.check_cancelled().unwrap();
        state.or_stop(Ok(())).unwrap();
        let first = state.or_stop(Err(AppError::Other("first".into())));
        state.check_cancelled().unwrap_err();
        state.advance(1, Path::new("a")).unwrap_err();
        state
            .or_stop(Err(AppError::Other("second".into())))
            .unwrap_err();
        let error = state.outcome(first).unwrap_err();
        assert!(error.to_string().contains("first"), "got: {error}");
    }
}
