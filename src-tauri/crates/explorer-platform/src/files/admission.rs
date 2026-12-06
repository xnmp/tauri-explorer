//! The admission seam for trash, permanent delete and restore (#2028).
//!
//! The orchestration in `files::trash` and `files::trash_inventory` prepares a
//! selection, admits the claims that preparation observed, runs the batch
//! worker with the admission's owner and then retires it. The Tauri app admits
//! through its recovery coordinator (its `Runtime` implements [`Admit`]);
//! hosts without a coordinator use [`Unadmitted`], which prepares on the
//! platform executor and runs with no owner. The identity, trash-placement and
//! restore checks live in the prepared selections either way. Admission adds
//! exclusion against other admitted operations (in this process and in other
//! processes sharing the coordinator's storage) and retries a preparation
//! that raced a concurrent admission. On Linux `Unadmitted` still validates
//! the prepared claim set (its size and path budget), as admission does.
use crate::error::AppError;
#[cfg(unix)]
use std::future::Future;

/// What an admitted operation returns when admission refuses it or when its
/// ownership record cannot be retired afterwards.
pub trait Settle {
    /// Admission or binding failed before any worker started.
    fn refused(error: AppError) -> Self;
    /// The work returned, but its ownership record remains. This is only a
    /// diagnostic: an error would invite replaying a completed effect.
    fn unretired(&mut self, error: AppError);
}

/// Admits a prepared selection for the duration of its execution.
pub trait Admit: Sync {
    /// The ownership token each batch worker holds until it exits.
    type Owner: Send + 'static;

    /// Run `prepare` (under the admission's revision fence, which may call it
    /// again), admit the resources it returns, run `execute` with the owner,
    /// then retire the admission once `execute` has returned.
    #[cfg(unix)]
    fn admit_prepared<T, O, P, E, F>(
        &self,
        prepare: P,
        execute: E,
    ) -> impl Future<Output = O> + Send
    where
        T: Send + 'static,
        O: Settle + Send,
        P: FnMut() -> Result<(T, Vec<super::recovery::resources::Resource>), AppError>
            + Send
            + 'static,
        E: FnOnce(T, Self::Owner) -> F + Send,
        F: Future<Output = O> + Send;
}

/// A plan names its claims before admission, then binds to the exact physical
/// paths admission returned, in request order. Only Linux admits.
pub trait Plan: Sized {
    #[cfg(target_os = "linux")]
    fn resources(&self) -> Vec<super::recovery::resources::Request>;
    #[cfg(target_os = "linux")]
    fn resolve(self, admitted: impl Iterator<Item = std::path::PathBuf>) -> Result<Self, AppError>;
}

/// No admission: prepare once on the platform executor and execute with no
/// owner. Non-Linux app hosts run this way, as does a shell without the
/// recovery coordinator.
#[derive(Clone, Copy, Debug, Default)]
pub struct Unadmitted;

impl Admit for Unadmitted {
    type Owner = ();

    #[cfg(unix)]
    async fn admit_prepared<T, O, P, E, F>(&self, prepare: P, execute: E) -> O
    where
        T: Send + 'static,
        O: Settle + Send,
        P: FnMut() -> Result<(T, Vec<super::recovery::resources::Resource>), AppError>
            + Send
            + 'static,
        E: FnOnce(T, Self::Owner) -> F + Send,
        F: Future<Output = O> + Send,
    {
        let prepared = super::run_blocking(move || {
            let mut prepare = prepare;
            let (prepared, _resources) = prepare()?;
            // The coordinator validates every admitted claim set; only Linux
            // admits, so other hosts keep their unvalidated behaviour.
            #[cfg(target_os = "linux")]
            super::recovery::resources::validate(&_resources)?;
            Ok(prepared)
        })
        .await;
        match prepared {
            Ok(prepared) => execute(prepared, ()).await,
            Err(error) => O::refused(error),
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::files::batch::{BatchPlan, FileBatchOutcome};

    fn wire(path: &std::path::Path) -> String {
        crate::wire_path::encode_path(path).into_owned()
    }

    #[test]
    fn unadmitted_permanent_delete_removes_exactly_the_selection() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("file.txt");
        let folder = dir.path().join("folder");
        let kept = dir.path().join("kept.txt");
        std::fs::write(&file, b"x").unwrap();
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("inner"), b"y").unwrap();
        std::fs::write(&kept, b"z").unwrap();
        let plan = BatchPlan::new(vec![wire(&file), wire(&folder)]).unwrap();

        let outcome =
            crate::executor::block_on(super::super::trash::delete(plan, &Unadmitted, true))
                .unwrap();

        assert_eq!(outcome.succeeded.len(), 2, "{outcome:?}");
        assert!(outcome.failed.is_empty() && outcome.uncertain.is_empty());
        assert!(!file.exists() && !folder.exists());
        assert!(kept.exists());
    }

    #[test]
    fn unadmitted_preparation_failure_refuses_without_executing() {
        let executed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let ran = std::sync::Arc::clone(&executed);
        let outcome: Result<FileBatchOutcome, AppError> =
            crate::executor::block_on(Unadmitted.admit_prepared(
                || Err::<((), Vec<_>), _>(AppError::Other("prepare failed".into())),
                move |(), ()| async move {
                    ran.store(true, std::sync::atomic::Ordering::SeqCst);
                    Ok(FileBatchOutcome::default())
                },
            ));
        assert!(matches!(outcome, Err(AppError::Other(message)) if message == "prepare failed"));
        assert!(!executed.load(std::sync::atomic::Ordering::SeqCst));
    }

    /// Admission refuses an invalid claim set before any effect; so does
    /// `Unadmitted` on Linux, where the app admits.
    #[cfg(target_os = "linux")]
    #[test]
    fn unadmitted_refuses_an_invalid_claim_set_without_executing() {
        let executed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let ran = std::sync::Arc::clone(&executed);
        let outcome: Result<FileBatchOutcome, AppError> =
            crate::executor::block_on(Unadmitted.admit_prepared(
                || Ok(((), Vec::new())),
                move |(), ()| async move {
                    ran.store(true, std::sync::atomic::Ordering::SeqCst);
                    Ok(FileBatchOutcome::default())
                },
            ));
        assert!(outcome.is_err(), "an empty claim set is refused");
        assert!(!executed.load(std::sync::atomic::Ordering::SeqCst));
    }
}
