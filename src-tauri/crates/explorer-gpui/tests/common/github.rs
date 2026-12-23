//! A scripted GitHub service for the graph's PR suites: it serves open PRs
//! from memory, records every mutation and answers from a script, so no
//! test reaches GitHub or runs `gh`.
#![allow(dead_code)] // Each suite uses part of it.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use explorer_gpui::model::github::{
    FailedCiCheck, GitHub, PrComment, PrFailure, PrInfo, PrRequest, PrReviewComment,
    PrReviewThread, Reply,
};
use futures::channel::oneshot;

/// One scripted mutation answer.
pub struct Answer {
    pub outcome: Result<String, PrFailure>,
    /// The open PRs from then on.
    pub then_prs: Option<Vec<PrInfo>>,
    /// Holds the answer until the sender fires (or drops).
    pub gate: Option<oneshot::Receiver<()>>,
}

impl Answer {
    pub fn ok(output: &str) -> Answer {
        Answer {
            outcome: Ok(output.into()),
            then_prs: None,
            gate: None,
        }
    }

    pub fn fail(message: &str, uncertain: bool) -> Answer {
        Answer {
            outcome: Err(PrFailure {
                message: message.into(),
                uncertain,
            }),
            then_prs: None,
            gate: None,
        }
    }

    pub fn then(mut self, prs: Vec<PrInfo>) -> Answer {
        self.then_prs = Some(prs);
        self
    }

    /// Held until the returned sender fires.
    pub fn held(mut self) -> (Answer, oneshot::Sender<()>) {
        let (tx, rx) = oneshot::channel();
        self.gate = Some(rx);
        (self, tx)
    }
}

#[derive(Default)]
struct State {
    prs: Vec<PrInfo>,
    slug: Option<String>,
    answers: VecDeque<Answer>,
    acts: Vec<(String, PrRequest)>,
    reads: usize,
    checks: HashMap<u64, Result<Vec<FailedCiCheck>, String>>,
    logs: HashMap<u64, Result<String, String>>,
    /// Holds the next open-PR read until it fires; the read then returns
    /// the PRs current at that moment.
    read_gate: Option<oneshot::Receiver<()>>,
}

#[derive(Clone, Default)]
pub struct FakeGitHub(Arc<Mutex<State>>);

impl FakeGitHub {
    pub fn with_prs(prs: Vec<PrInfo>) -> FakeGitHub {
        let fake = FakeGitHub::default();
        {
            let mut s = fake.0.lock().unwrap();
            s.prs = prs;
            s.slug = Some("mock/project".into());
        }
        fake
    }

    pub fn answer(&self, answer: Answer) {
        self.0.lock().unwrap().answers.push_back(answer);
    }

    pub fn set_prs(&self, prs: Vec<PrInfo>) {
        self.0.lock().unwrap().prs = prs;
    }

    pub fn failed_checks(&self, pr: u64, checks: Result<Vec<FailedCiCheck>, String>) {
        self.0.lock().unwrap().checks.insert(pr, checks);
    }

    pub fn log(&self, job_id: u64, log: Result<String, String>) {
        self.0.lock().unwrap().logs.insert(job_id, log);
    }

    /// Every mutation requested, with its repository root.
    pub fn acts(&self) -> Vec<(String, PrRequest)> {
        self.0.lock().unwrap().acts.clone()
    }

    /// Holds the next open-PR read until the returned sender fires.
    pub fn hold_next_read(&self) -> oneshot::Sender<()> {
        let (tx, rx) = oneshot::channel();
        self.0.lock().unwrap().read_gate = Some(rx);
        tx
    }

    pub fn reads(&self) -> usize {
        self.0.lock().unwrap().reads
    }
}

impl GitHub for FakeGitHub {
    fn open_prs(&self, _: String) -> Reply<Vec<PrInfo>> {
        let state = self.0.clone();
        let gate = {
            let mut s = state.lock().unwrap();
            s.reads += 1;
            s.read_gate.take()
        };
        Box::pin(async move {
            if let Some(gate) = gate {
                let _ = gate.await;
            }
            let prs = state.lock().unwrap().prs.clone();
            prs
        })
    }

    fn repo_slug(&self, _: String) -> Reply<Result<String, String>> {
        let slug = self.0.lock().unwrap().slug.clone();
        Box::pin(async move { slug.ok_or_else(|| "This repository has no GitHub remote".into()) })
    }

    fn act(&self, root: String, request: PrRequest) -> Reply<Result<String, PrFailure>> {
        let state = self.0.clone();
        let answer = {
            let mut s = state.lock().unwrap();
            s.acts.push((root, request));
            s.answers.pop_front().unwrap_or_else(|| Answer::ok(""))
        };
        Box::pin(async move {
            if let Some(gate) = answer.gate {
                let _ = gate.await;
            }
            if let Some(prs) = answer.then_prs {
                state.lock().unwrap().prs = prs;
            }
            answer.outcome
        })
    }

    fn failed_checks(
        &self,
        _: String,
        pr_number: u64,
    ) -> Reply<Result<Vec<FailedCiCheck>, String>> {
        let checks = self
            .0
            .lock()
            .unwrap()
            .checks
            .get(&pr_number)
            .cloned()
            .unwrap_or(Ok(Vec::new()));
        Box::pin(async move { checks })
    }

    fn check_log(&self, _: String, check: FailedCiCheck) -> Reply<Result<String, String>> {
        let log = self
            .0
            .lock()
            .unwrap()
            .logs
            .get(&check.job_id)
            .cloned()
            .unwrap_or_else(|| Err("no log".into()));
        Box::pin(async move { log })
    }
}

/// An open PR of `mock/project` from `head` into `main`.
pub fn pr(number: u64, head: &str, title: &str) -> PrInfo {
    PrInfo {
        number,
        title: title.into(),
        head_ref: head.into(),
        base_ref: "main".into(),
        base_remote: Some("origin".into()),
        html_url: format!("https://github.com/mock/project/pull/{number}"),
        draft: false,
        ci_status: None,
        review_decision: None,
        comment_count: None,
        body: None,
        comments: Vec::new(),
        review_threads: Some(Vec::new()),
    }
}

pub fn comment(author: Option<&str>, created_at: &str, body: &str) -> PrComment {
    PrComment {
        author: author.map(Into::into),
        created_at: created_at.into(),
        body: body.into(),
    }
}

pub fn thread(resolved: bool, path: &str, line: u64, body: &str) -> PrReviewThread {
    PrReviewThread {
        resolved,
        comments: vec![PrReviewComment {
            author: Some("reviewer".into()),
            created_at: "2026-01-01T00:00:00Z".into(),
            body: body.into(),
            path: Some(path.into()),
            line: Some(line),
        }],
    }
}

pub fn check(name: &str, job_id: u64) -> FailedCiCheck {
    FailedCiCheck {
        name: name.into(),
        run_id: 1,
        job_id,
    }
}
