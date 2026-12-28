//! A session's work and what became of each part of it, owned outside the
//! orchestration so that its panic or cancellation loses nothing recorded.
//! Merging a folder replaces that one item with its contents, so the work can
//! grow; it stays in execution order, which is what Undo reverses.
use super::model::{ItemOutcome, MergedItem};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, MutexGuard},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// An item of the request.
    Requested,
    /// An entry of a folder being merged.
    Merged,
    /// A folder whose every entry has been merged.
    Emptied,
}

#[derive(Clone)]
pub struct Step {
    pub source: String,
    pub destination: String,
    pub kind: Kind,
}

enum State {
    Unstarted,
    Active,
    /// Its entries follow as steps of their own.
    Merging,
    Done(ItemOutcome, Option<String>),
}

struct Record {
    step: Step,
    state: State,
}

#[derive(Default)]
struct Steps {
    taken: Vec<Record>,
    pending: VecDeque<Step>,
}

#[derive(Clone)]
pub struct Ledger(Arc<Mutex<Steps>>);

impl Ledger {
    pub fn new(sources: &[String], destination: &str) -> Self {
        let pending = sources
            .iter()
            .map(|source| Step {
                source: source.clone(),
                destination: destination.to_owned(),
                kind: Kind::Requested,
            })
            .collect();
        Self(Arc::new(Mutex::new(Steps {
            taken: Vec::new(),
            pending,
        })))
    }

    fn steps(&self) -> MutexGuard<'_, Steps> {
        self.0.lock().unwrap_or_else(|error| error.into_inner())
    }

    /// Takes the next step; the calls below are about it until the next one.
    pub fn next(&self) -> Option<Step> {
        let mut steps = self.steps();
        let step = steps.pending.pop_front()?;
        steps.taken.push(Record {
            step: step.clone(),
            state: State::Unstarted,
        });
        Some(step)
    }

    /// The current step's number, and how many there are so far.
    pub fn position(&self) -> (usize, usize) {
        let steps = self.steps();
        let items = steps.taken.iter().filter(|record| {
            record.step.kind != Kind::Emptied && !matches!(record.state, State::Merging)
        });
        let item = items.count().saturating_sub(1);
        (item, item + 1 + waiting(&steps))
    }

    /// Items after the current one.
    pub fn remaining(&self) -> usize {
        waiting(&self.steps())
    }

    fn set(&self, state: State) {
        let mut steps = self.steps();
        let current = steps.taken.last_mut().expect("a step has been taken");
        assert!(
            !matches!(current.state, State::Done(..) | State::Merging),
            "an item can only finish once"
        );
        current.state = state;
    }

    pub fn begin(&self) {
        self.set(State::Active);
    }

    /// The effect refused before it changed anything; the item is asked about
    /// again.
    pub fn reconsider(&self) {
        self.set(State::Unstarted);
    }

    pub fn complete(&self, outcome: ItemOutcome, warning: Option<String>) {
        self.set(State::Done(outcome, warning));
    }

    /// The current step is `folder` merged into `destination`: its entries
    /// come next, then the folder itself.
    pub fn merge(&self, folder: String, entries: Vec<String>, destination: String) {
        self.set(State::Merging);
        let mut steps = self.steps();
        steps.pending.push_front(Step {
            source: folder,
            destination: destination.clone(),
            kind: Kind::Emptied,
        });
        for source in entries.into_iter().rev() {
            steps.pending.push_front(Step {
                source,
                destination: destination.clone(),
                kind: Kind::Merged,
            });
        }
    }

    /// One outcome per requested item, in order, and the warnings. The
    /// supervisor calls this once execution has ended, so an active step was
    /// interrupted.
    pub fn finish(self) -> (Vec<ItemOutcome>, Vec<String>) {
        let steps = std::mem::take(&mut *self.steps());
        let pending = steps.pending.into_iter().map(|step| Record {
            step,
            state: State::Unstarted,
        });
        let (mut items, mut warnings) = (Vec::new(), Vec::new());
        for Record { step, state } in steps.taken.into_iter().chain(pending) {
            let outcome = match state {
                State::Unstarted => ItemOutcome::Unstarted,
                State::Active => ItemOutcome::Uncertain {
                    error: "The session was interrupted during execution; inspect the destination before retrying".into(),
                },
                State::Merging => ItemOutcome::Merged {
                    items: Vec::new(),
                    gone: false,
                },
                State::Done(outcome, warning) => {
                    warnings.extend(warning);
                    if let ItemOutcome::Failed { error } | ItemOutcome::Uncertain { error } =
                        &outcome
                    {
                        // Cut to nothing by the session's diagnostic budget.
                        warnings.extend(error.is_empty().then(String::new));
                    }
                    outcome
                }
            };
            if step.kind == Kind::Requested {
                items.push(outcome);
                continue;
            }
            let Some(ItemOutcome::Merged { items, gone }) = items.last_mut() else {
                continue;
            };
            // A merged folder is told as the item its entries belong to, and
            // again only once it is gone. The item's own comes last.
            let emptied = matches!(outcome, ItemOutcome::Emptied { .. });
            if step.kind == Kind::Emptied {
                *gone = emptied;
            }
            if emptied
                || step.kind == Kind::Merged && !matches!(outcome, ItemOutcome::Merged { .. })
            {
                items.push(MergedItem {
                    source: step.source,
                    destination: step.destination,
                    outcome,
                });
            }
        }
        (items, warnings)
    }
}

fn waiting(steps: &Steps) -> usize {
    let items = steps.pending.iter().filter(|s| s.kind != Kind::Emptied);
    items.count()
}
