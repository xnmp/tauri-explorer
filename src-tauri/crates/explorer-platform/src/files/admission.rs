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

// The recovery runtime's admission (#2043): Linux admits through the
// recovery coordinator; other hosts have none yet (#772) and execute
// unadmitted. This is the only place that fork is made.
#[cfg(target_os = "linux")]
pub use super::recovery::Runtime;
#[cfg(target_os = "linux")]
pub type Owner = super::recovery::MutationContext;

#[cfg(not(target_os = "linux"))]
#[derive(Clone)]
pub struct Runtime;
#[cfg(not(target_os = "linux"))]
pub type Owner = ();

#[cfg(not(target_os = "linux"))]
impl Runtime {
    #[cfg(any(test, feature = "test-support"))]
    pub fn new(_storage: std::path::PathBuf) -> Self {
        Self
    }

    /// Only Linux recovery creates replacement records.
    pub async fn execute_history(
        &self,
        _: super::recovery::ReplacementHistory,
        _: super::recovery::ReplacementDirection,
    ) -> Result<super::recovery::ReplacementOutcome, AppError> {
        Err(AppError::Other(
            "Replacement recovery is unsupported on this host".into(),
        ))
    }
}

/// The platform's trash, restore and Recycle Bin orchestration admits through
/// this runtime (#2028): Linux through the recovery coordinator, other hosts
/// unadmitted, exactly as before the orchestration moved.
impl Admit for Runtime {
    type Owner = Owner;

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
        #[cfg(target_os = "linux")]
        {
            admitted_prepared(self, prepare, execute).await
        }
        #[cfg(not(target_os = "linux"))]
        {
            Admit::admit_prepared(&Unadmitted, prepare, execute).await
        }
    }
}

pub fn unretired_warning(operation: &str, error: &AppError) -> String {
    format!("{operation} finished, but its ownership record could not be retired: {error}")
}

/// Whether a result may have changed the filesystem: callers reconcile worker
/// loss and uncertain effects, and never retry them.
pub fn changed<T>(result: &Result<T, AppError>) -> bool {
    matches!(
        result,
        Ok(_) | Err(AppError::MutationUncertain(_) | AppError::WorkerFailed(_))
    )
}

/// Admit `plan`, bind it, run `execute` with the admission's owner, then
/// retire the admission once `execute` has returned. A binding failure is
/// refused without dispatching work but still retires its reservation.
pub async fn admitted_execute<P: Plan, O: Settle, F: Future<Output = O>>(
    plan: P,
    runtime: &Runtime,
    execute: impl FnOnce(P, Owner) -> F,
) -> O {
    #[cfg(target_os = "linux")]
    {
        let admission = match runtime.admit(plan.resources()).await {
            Ok(admission) => admission,
            Err(error) => return O::refused(error),
        };
        match plan.resolve(admission.paths().map(std::path::Path::to_path_buf)) {
            Ok(plan) => {
                let owner = admission.context();
                retire(execute(plan, owner).await, admission).await
            }
            Err(error) => retire(O::refused(error), admission).await,
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = runtime;
        execute(plan, ()).await
    }
}

/// [`admitted_execute`] for a selection whose claims are observed under the
/// coordinator's revision fence (`PreparedSelection::into_admission`).
#[cfg(target_os = "linux")]
pub async fn admitted_prepared<T: Send + 'static, O: Settle, F: Future<Output = O>>(
    runtime: &Runtime,
    prepare: impl FnMut() -> Result<(T, Vec<super::recovery::resources::Resource>), AppError>
        + Send
        + 'static,
    execute: impl FnOnce(T, Owner) -> F,
) -> O {
    match runtime.admit_prepared(prepare).await {
        Ok((prepared, admission)) => {
            let owner = admission.context();
            retire(execute(prepared, owner).await, admission).await
        }
        Err(error) => O::refused(error),
    }
}

#[cfg(target_os = "linux")]
async fn retire<O: Settle>(mut outcome: O, admission: super::recovery::MutationAdmission) -> O {
    if let Err(error) = super::run_blocking(move || admission.finish()).await {
        outcome.unretired(error);
    }
    outcome
}

#[cfg(test)]
#[path = "../../test_support/admission.rs"]
mod runtime_tests;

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
