//! The decision flow of one paste or drop: which item runs next, which ones
//! need a conflict answer, and what the outcome reports. GPUI-free so it can
//! be tested directly; `ui::dialogs::run_transfer` drives it, running each
//! `Execute` off the UI thread and turning each `Ask` into the conflict dialog.

use std::path::PathBuf;

use crate::model::fs_ops::{Executed, PasteItem, Resolution, TransferMode};

/// The user's answer to a conflict prompt. Dismissing the dialog in any way
/// (Esc, the close button, the backdrop) is `Cancel`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Once(Resolution),
    All(Resolution),
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Run this item with this resolution, then `record` the result.
    Execute(PasteItem, Resolution),
    /// Ask about this conflicting item, then `answer`. `remaining` counts the
    /// conflicts left, this one included.
    Ask(PasteItem, usize),
    Done,
}

/// What a finished run reports back to the pane.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outcome {
    /// Paths created in the destination.
    pub created: Vec<PathBuf>,
    /// Sources that are no longer at their old path (moves only).
    pub moved_sources: Vec<PathBuf>,
    pub errors: Vec<String>,
    pub cancelled: bool,
}

#[derive(Debug)]
pub struct TransferRun {
    items: Vec<PasteItem>,
    mode: TransferMode,
    next: usize,
    sticky: Option<Resolution>,
    /// The resolution chosen for the item at `next`, awaiting execution.
    chosen: Option<Resolution>,
    outcome: Outcome,
}

impl TransferRun {
    pub fn new(items: Vec<PasteItem>, mode: TransferMode) -> Self {
        Self {
            items,
            mode,
            next: 0,
            sticky: None,
            chosen: None,
            outcome: Outcome::default(),
        }
    }

    pub fn mode(&self) -> TransferMode {
        self.mode
    }

    pub fn step(&self) -> Step {
        if self.outcome.cancelled {
            return Step::Done;
        }
        let Some(item) = self.items.get(self.next) else {
            return Step::Done;
        };
        if !item.conflict {
            return Step::Execute(item.clone(), Resolution::Replace);
        }
        match self.chosen.or(self.sticky) {
            Some(res) => Step::Execute(item.clone(), res),
            None => {
                let remaining = self.items[self.next..]
                    .iter()
                    .filter(|i| i.conflict)
                    .count();
                Step::Ask(item.clone(), remaining)
            }
        }
    }

    /// Answers the pending `Ask`.
    pub fn answer(&mut self, answer: Answer) {
        match answer {
            Answer::Once(res) => self.chosen = Some(res),
            Answer::All(res) => {
                self.chosen = Some(res);
                self.sticky = Some(res);
            }
            Answer::Cancel => self.outcome.cancelled = true,
        }
    }

    /// Records the result of the pending `Execute` and advances.
    pub fn record(&mut self, result: Result<Option<Executed>, String>) {
        let Some(item) = self.items.get(self.next) else {
            return;
        };
        match result {
            Ok(Some(done)) => {
                if self.mode == TransferMode::Move {
                    self.outcome.moved_sources.push(item.source.clone());
                }
                self.outcome.created.push(done.target);
                self.outcome.errors.extend(done.warning);
            }
            Ok(None) => {}
            Err(e) => self.outcome.errors.push(e),
        }
        self.chosen = None;
        self.next += 1;
    }

    pub fn finish(self) -> Outcome {
        self.outcome
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(name: &str, conflict: bool) -> PasteItem {
        PasteItem {
            source: PathBuf::from(format!("/src/{name}")),
            target: PathBuf::from(format!("/dst/{name}")),
            conflict,
        }
    }

    /// Drives a run with scripted answers and results; returns the steps seen.
    fn drive(
        run: &mut TransferRun,
        mut answers: Vec<Answer>,
        ok: impl Fn(&PasteItem) -> bool,
    ) -> Vec<Step> {
        answers.reverse();
        let mut seen = Vec::new();
        loop {
            let step = run.step();
            seen.push(step.clone());
            match step {
                Step::Done => return seen,
                Step::Ask(..) => run.answer(answers.pop().expect("scripted answer")),
                Step::Execute(item, res) => run.record(if !ok(&item) {
                    Err(format!("failed {}", item.source.display()))
                } else if res == Resolution::Skip {
                    Ok(None)
                } else {
                    Ok(Some(Executed {
                        target: item.target.clone(),
                        warning: None,
                    }))
                }),
            }
        }
    }

    #[test]
    fn items_without_conflicts_run_without_asking() {
        let mut run =
            TransferRun::new(vec![item("a", false), item("b", false)], TransferMode::Copy);
        let steps = drive(&mut run, vec![], |_| true);
        assert!(steps.iter().all(|s| !matches!(s, Step::Ask(..))));
        let out = run.finish();
        assert_eq!(out.created.len(), 2);
        assert!(out.moved_sources.is_empty() && !out.cancelled);
    }

    #[test]
    fn each_conflict_is_asked_once_and_all_answers_stick() {
        let items = vec![
            item("a", true),
            item("b", false),
            item("c", true),
            item("d", true),
        ];
        let mut run = TransferRun::new(items, TransferMode::Copy);
        let steps = drive(
            &mut run,
            vec![
                Answer::Once(Resolution::Skip),
                Answer::All(Resolution::Replace),
            ],
            |_| true,
        );
        let asks: Vec<usize> = steps
            .iter()
            .filter_map(|s| match s {
                Step::Ask(_, remaining) => Some(*remaining),
                _ => None,
            })
            .collect();
        assert_eq!(asks, [3, 2], "d inherits the Replace All answer");
        let out = run.finish();
        assert_eq!(
            out.created,
            [
                PathBuf::from("/dst/b"),
                PathBuf::from("/dst/c"),
                PathBuf::from("/dst/d")
            ]
        );
    }

    #[test]
    fn cancel_stops_before_the_remaining_items() {
        let items = vec![item("a", false), item("b", true), item("c", false)];
        let mut run = TransferRun::new(items, TransferMode::Move);
        drive(&mut run, vec![Answer::Cancel], |_| true);
        let out = run.finish();
        assert!(out.cancelled);
        assert_eq!(out.moved_sources, [PathBuf::from("/src/a")]);
        assert_eq!(out.created, [PathBuf::from("/dst/a")]);
    }

    #[test]
    fn only_moved_items_count_as_moved_when_some_fail() {
        let items = vec![item("a", false), item("b", false), item("c", true)];
        let mut run = TransferRun::new(items, TransferMode::Move);
        drive(&mut run, vec![Answer::Once(Resolution::Skip)], |i| {
            !i.source.ends_with("b")
        });
        let out = run.finish();
        assert_eq!(out.moved_sources, [PathBuf::from("/src/a")]);
        assert_eq!(out.errors, ["failed /src/b"]);
        assert!(!out.cancelled);
    }

    #[test]
    fn an_empty_plan_is_immediately_done() {
        let run = TransferRun::new(vec![], TransferMode::Copy);
        assert_eq!(run.step(), Step::Done);
        assert_eq!(run.finish(), Outcome::default());
    }
}
