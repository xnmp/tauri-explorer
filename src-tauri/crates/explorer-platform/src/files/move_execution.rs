//! Move admission and worker lifetime, shared by forward commands and inverses.
//! This is ownership reservation, not a durable move journal or exact inverse.
use super::{admission, move_plan::MovePlan, mutation::FileMutationReceipt, WorkerCompletion};
use crate::error::AppError;

pub struct Outcome {
    pub completion: WorkerCompletion<FileMutationReceipt>,
    pub affected: Vec<String>,
}

struct Work<O, C> {
    plan: MovePlan,
    before_effect: C,
    _owner: O,
}
impl<O, C: FnMut() -> Result<(), AppError>> Work<O, C> {
    fn execute(&mut self) -> Result<FileMutationReceipt, AppError> {
        // Admission and worker dispatch can both wait after the caller's check.
        // Fence cancellation at the actual effect while retaining its owner.
        (self.before_effect)()?;
        let destination = self
            .plan
            .target
            .parent()
            .ok_or_else(|| AppError::InvalidPath("Move target requires a parent".into()))?;
        let mut receipt =
            super::file_ops::move_to(&self.plan.source, &self.plan.target, self.plan.displace)?;
        if let Some(presentation) = &self.plan.presentation {
            // Physical paths remain the recovery authority. Preserve the pane's
            // spelling only while its alias still names the admitted directory.
            if presentation
                .parent()
                .and_then(|parent| std::fs::canonicalize(parent).ok())
                .as_deref()
                == Some(destination)
            {
                receipt.path = crate::wire_path::encode_path(presentation).into_owned();
                if let Some(entry) = &mut receipt.entry {
                    entry.path = receipt.path.clone();
                }
            }
        }
        Ok(receipt)
    }
}

pub async fn execute_owned<O: Send + 'static>(plan: MovePlan, owner: O) -> Outcome {
    execute_owned_checked(plan, owner, || Ok(())).await
}

/// Ordered sessions carry their cancellation check into the admitted worker;
/// native history uses `execute_owned` for uninterrupted inverse execution.
pub async fn execute_owned_checked<O, C>(plan: MovePlan, owner: O, before_effect: C) -> Outcome
where
    O: Send + 'static,
    C: FnMut() -> Result<(), AppError> + Send + 'static,
{
    let affected = plan.affected_dirs();
    let completion = super::run_blocking_context(
        Work {
            plan,
            before_effect,
            _owner: owner,
        },
        Work::execute,
    )
    .await;
    Outcome {
        completion,
        affected,
    }
}

/// Admitted relocation.
pub async fn execute(plan: MovePlan, runtime: &admission::Runtime) -> Outcome {
    admission::admitted_execute(plan, runtime, execute_owned).await
}

impl admission::Settle for Outcome {
    fn refused(error: AppError) -> Self {
        Outcome {
            completion: WorkerCompletion {
                result: Err(error),
                warning: None,
            },
            affected: Vec::new(),
        }
    }

    // The real worker has returned and dropped its context before settlement.
    // A cleanup failure cannot erase a confirmed destination or become a retry.
    fn unretired(&mut self, error: AppError) {
        let mut warnings: crate::diagnostics::Warnings =
            self.completion.warning.take().into_iter().collect();
        warnings.push(admission::unretired_warning("Move", &error));
        self.completion.warning = Some(warnings.into_vec().join("\n"));
    }
}
