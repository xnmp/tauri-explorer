//! The out-of-process helper's queue (#208, scar A:185): every untrusted
//! document the shell draws (an SVG, a PDF's pages, a Markdown file's
//! math) is parsed by a child process (`model::svg_raster`) under hard
//! memory and CPU limits, newest first, one at a time in each of two
//! lanes ([`Lane`]): pictures (SVG previews and thumbnails) and documents
//! (PDF pages, math), so a slow PDF page never holds up an SVG in any
//! window. A slow document never holds up the executor that decodes every
//! other picture, and can always be stopped: its child is killed.
//! Each kind of document is an [`Exchange`]: what it writes to the child
//! and how it reads the answer, under the kind's own protocol tag; the
//! queue, the deadline, the kills and the size ladder are shared.
//!
//! A job for a picture its preview moved away from, and that no other
//! preview shows, is dropped before it starts, or its child killed if it
//! runs. A child past [`DEADLINE`] is killed. Neither is the picture's
//! answer: the waiter gets [`NoPicture`], nothing about it is remembered
//! as a failure, and the next preview to show that picture
//! ([`SvgWorker::want`]) is told to forget the cached failure and draw it
//! again. A child that refuses the picture, panics, aborts, runs out of
//! memory or answers off the protocol fails it for good ("Cannot preview
//! image").

use std::any::Any;
use std::collections::HashMap;
use std::future::Future;
use std::io::{self, BufReader, Read, Write};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures::channel::oneshot;

use crate::domain::image_budget::SVG_MAX_SIDE;
use crate::model::picture::NoPicture;
use crate::model::svg_raster::{self, Helper, Malformed};
use crate::model::LockExt;

type Answer = Box<dyn Any + Send>;
type Reply = oneshot::Sender<Result<Answer, Outcome>>;

/// The helper's queues: at most one child runs in each.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lane {
    /// SVG previews and thumbnails.
    Picture,
    /// PDF pages and info, Markdown math.
    Document,
}

#[cfg(any(test, feature = "test-support"))]
const LANES: [Lane; 2] = [Lane::Picture, Lane::Document];

impl Lane {
    fn index(self) -> usize {
        self as usize
    }
}

/// One kind of document the helper draws: the request it writes for a try
/// at `side` pixels a side, and how it reads the answer. `Ok(None)` is the
/// child's refusal; a malformed answer fails the job.
pub trait Exchange: Send + Sync + 'static {
    type Answer: Send + 'static;

    /// The queue it waits in.
    fn lane(&self) -> Lane {
        Lane::Picture
    }

    /// The sides tried, largest first: a child that dies at a resource
    /// limit is tried again at the next. One entry: no second try.
    fn sides(&self) -> &[u32];

    fn write(&self, out: &mut dyn Write, side: u32) -> io::Result<()>;

    fn read(&self, input: &mut dyn Read, side: u32) -> Result<Option<Self::Answer>, Malformed>;
}

/// An [`Exchange`] with its answer's type erased, for the shared queue.
trait Erased: Send + Sync {
    #[cfg(any(test, feature = "test-support"))]
    fn lane(&self) -> Lane;
    fn sides(&self) -> &[u32];
    fn write(&self, out: &mut dyn Write, side: u32) -> io::Result<()>;
    fn read(&self, input: &mut dyn Read, side: u32) -> Result<Option<Answer>, Malformed>;
}

impl<E: Exchange> Erased for E {
    #[cfg(any(test, feature = "test-support"))]
    fn lane(&self) -> Lane {
        Exchange::lane(self)
    }

    fn sides(&self) -> &[u32] {
        Exchange::sides(self)
    }

    fn write(&self, out: &mut dyn Write, side: u32) -> io::Result<()> {
        Exchange::write(self, out, side)
    }

    fn read(&self, input: &mut dyn Read, side: u32) -> Result<Option<Answer>, Malformed> {
        Ok(Exchange::read(self, input, side)?.map(|a| Box::new(a) as Answer))
    }
}

/// An SVG's source, drawn down the [`SIDES`] ladder.
struct Svg(Vec<u8>);

impl Exchange for Svg {
    type Answer = image::Frame;

    fn sides(&self) -> &[u32] {
        &SIDES
    }

    fn write(&self, mut out: &mut dyn Write, side: u32) -> io::Result<()> {
        svg_raster::write_request(&mut out, side, &self.0)
    }

    fn read(&self, mut input: &mut dyn Read, side: u32) -> Result<Option<image::Frame>, Malformed> {
        svg_raster::read_response(&mut input, side)
    }
}

/// How long a child may draw before it is killed.
pub const DEADLINE: Duration = Duration::from_secs(10);

/// How often the running child is checked against its deadline and the
/// previews that want it.
const TICK: Duration = Duration::from_millis(25);

/// How long a child that answered may take to exit before it is killed.
const EXIT_GRACE: Duration = Duration::from_secs(2);

/// The most pictures remembered as released or to retry: past it the
/// oldest are forgotten (a released one then draws rather than being
/// dropped; one to retry shows its failure until it is drawn afresh).
const MAX_REMEMBERED: usize = 256;

/// The most recent outcomes kept (`SvgWorker::outcomes`).
#[cfg(any(test, feature = "test-support"))]
const MAX_OUTCOMES: usize = 64;

/// How a job ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Its child drew it.
    Drawn,
    /// Its child refused it, died (a panic, an abort, out of memory) or
    /// answered off the protocol: the picture cannot be previewed.
    Failed,
    /// Its child was killed at the deadline.
    TimedOut,
    /// Dropped, or its child killed, as no preview shows it any more.
    Superseded,
    /// No child could be started (no binary, no process slot).
    NotStarted,
}

impl Outcome {
    /// Whether the picture is drawn again when next shown: the outcome
    /// says nothing about the picture itself.
    fn retried(self) -> bool {
        matches!(
            self,
            Outcome::TimedOut | Outcome::Superseded | Outcome::NotStarted
        )
    }
}

struct Job {
    /// The document's wire path, when a preview shows it (a `data:` image
    /// has none and is never superseded).
    path: Option<String>,
    exchange: Arc<dyn Erased>,
    reply: Reply,
}

/// One lane's queue.
#[derive(Default)]
struct Queue {
    jobs: Vec<Job>,
    /// A thread drives the queue.
    driving: bool,
    /// The running child's process id.
    #[cfg(any(test, feature = "test-support"))]
    child: Option<u32>,
}

#[derive(Default)]
struct State {
    lanes: [Queue; 2],
    /// What each preview (by owner id) shows now.
    wanted: HashMap<u64, String>,
    /// Pictures a preview moved away from, oldest first.
    released: Vec<String>,
    /// Pictures whose last job ended without an answer about them, to draw
    /// again when next shown; oldest first.
    retry: Vec<String>,
    #[cfg(any(test, feature = "test-support"))]
    outcomes: Vec<Outcome>,
}

impl State {
    fn superseded(&self, path: &str) -> bool {
        self.released.iter().any(|r| r == path) && !self.wanted.values().any(|w| w == path)
    }

    fn settle(&mut self, path: Option<String>, outcome: Outcome) {
        #[cfg(any(test, feature = "test-support"))]
        {
            if self.outcomes.len() == MAX_OUTCOMES {
                self.outcomes.remove(0);
            }
            self.outcomes.push(outcome);
        }
        if let Some(path) = path.filter(|_| outcome.retried()) {
            remember(&mut self.retry, path);
        }
    }
}

/// Adds `path` to `list` (most recent last), bounded.
fn remember(list: &mut Vec<String>, path: String) {
    list.retain(|p| *p != path);
    list.push(path);
    if list.len() > MAX_REMEMBERED {
        list.remove(0);
    }
}

/// Removes `path` from `list`; whether it was there.
fn take(list: &mut Vec<String>, path: &str) -> bool {
    let before = list.len();
    list.retain(|p| p != path);
    list.len() != before
}

struct Shared {
    state: Mutex<State>,
    /// The rasteriser; `None` when this binary's path is unknown (every
    /// SVG then fails to start).
    helper: Option<Helper>,
    deadline: Duration,
}

pub struct SvgWorker {
    shared: Arc<Shared>,
}

impl Default for SvgWorker {
    /// This binary as the rasteriser.
    fn default() -> Self {
        Self::new(Helper::this_binary())
    }
}

impl SvgWorker {
    pub fn new(helper: Option<Helper>) -> Self {
        Self::with_deadline(helper, DEADLINE)
    }

    /// A worker killing children past `deadline` (tests use a short one).
    pub fn with_deadline(helper: Option<Helper>, deadline: Duration) -> Self {
        Self {
            shared: Arc::new(Shared {
                state: Mutex::default(),
                helper,
                deadline,
            }),
        }
    }

    /// Rasterises SVG `source` in a child; resolves to [`NoPicture`] if it
    /// fails, or is stopped (the deadline, superseded).
    pub fn render(
        &self,
        path: Option<String>,
        source: Vec<u8>,
    ) -> impl Future<Output = Result<image::Frame, NoPicture>> + Send + 'static {
        self.run(path, Svg(source))
    }

    /// Runs `exchange` in a child; resolves to [`NoPicture`] if the child
    /// refuses it, fails, or is stopped (the deadline, superseded: nobody
    /// shows `path` any more, or the returned future was dropped).
    pub fn run<E: Exchange>(
        &self,
        path: Option<String>,
        exchange: E,
    ) -> impl Future<Output = Result<E::Answer, NoPicture>> + Send + 'static {
        let job = self.run_reporting(path, exchange);
        async move { job.await.map_err(|_| NoPicture) }
    }

    /// [`run`](Self::run), telling how a job without an answer ended: a
    /// caller that retries a batch treats a child killed at the deadline
    /// differently from one that crashed (`ui::preview::math`).
    pub fn run_reporting<E: Exchange>(
        &self,
        path: Option<String>,
        exchange: E,
    ) -> impl Future<Output = Result<E::Answer, Outcome>> + Send + 'static {
        let (reply, answer) = oneshot::channel();
        let lane = exchange.lane();
        let start = {
            let mut state = self.shared.state.lock_or_recover();
            let queue = &mut state.lanes[lane.index()];
            queue.jobs.push(Job {
                path,
                exchange: Arc::new(exchange),
                reply,
            });
            !std::mem::replace(&mut queue.driving, true)
        };
        if start {
            let shared = self.shared.clone();
            let spawned = std::thread::Builder::new()
                .name("svg-raster".into())
                .spawn(move || drive(&shared, lane));
            if spawned.is_err() {
                // No thread: the waiting jobs end unanswered, to retry.
                let mut state = self.shared.state.lock_or_recover();
                let queue = &mut state.lanes[lane.index()];
                queue.driving = false;
                for job in std::mem::take(&mut queue.jobs) {
                    state.settle(job.path, Outcome::NotStarted);
                    let _ = job.reply.send(Err(Outcome::NotStarted));
                }
            }
        }
        async move {
            let answer = answer.await.unwrap_or(Err(Outcome::Superseded))?;
            answer
                .downcast::<E::Answer>()
                .map(|a| *a)
                .map_err(|_| Outcome::Failed)
        }
    }

    /// Records that preview `owner` now shows `path` (or nothing). Returns
    /// whether `path` is newly shown by it and its last job ended without
    /// an answer about it (killed, dropped): its cached failure must be
    /// forgotten so it is drawn again.
    pub fn want(&self, owner: u64, path: Option<&str>) -> bool {
        let mut state = self.shared.state.lock_or_recover();
        let before = match path {
            Some(path) => state.wanted.insert(owner, path.to_string()),
            None => state.wanted.remove(&owner),
        };
        let newly = before.as_deref() != path;
        if let Some(before) = before.filter(|_| newly) {
            remember(&mut state.released, before);
        }
        let Some(path) = path else {
            return false;
        };
        take(&mut state.released, path);
        newly && take(&mut state.retry, path)
    }

    /// Preview `owner` is gone: it shows nothing any more.
    pub fn release(&self, owner: u64) {
        self.want(owner, None);
    }

    /// `path`'s picture left the shell's cache: nothing about it matters
    /// any more.
    pub fn forget(&self, path: &str) {
        let mut state = self.shared.state.lock_or_recover();
        take(&mut state.released, path);
        take(&mut state.retry, path);
    }

    /// Whether no job waits or runs.
    #[cfg(any(test, feature = "test-support"))]
    pub fn is_idle(&self) -> bool {
        let state = self.shared.state.lock_or_recover();
        state.lanes.iter().all(|q| !q.driving && q.jobs.is_empty())
    }

    /// A running child's process id (the pictures' lane first).
    #[cfg(any(test, feature = "test-support"))]
    pub fn child(&self) -> Option<u32> {
        LANES.iter().find_map(|lane| self.child_in(*lane))
    }

    /// The child running in `lane`.
    #[cfg(any(test, feature = "test-support"))]
    pub fn child_in(&self, lane: Lane) -> Option<u32> {
        self.shared.state.lock_or_recover().lanes[lane.index()].child
    }

    /// How the most recent jobs ended, oldest first.
    #[cfg(any(test, feature = "test-support"))]
    pub fn outcomes(&self) -> Vec<Outcome> {
        self.shared.state.lock_or_recover().outcomes.clone()
    }

    /// How many previews it remembers as showing something, and pictures
    /// as released or to retry.
    #[cfg(any(test, feature = "test-support"))]
    pub fn remembered(&self) -> (usize, usize, usize) {
        let state = self.shared.state.lock_or_recover();
        (state.wanted.len(), state.released.len(), state.retry.len())
    }
}

/// Runs `lane`'s queue, newest first, until it is empty.
fn drive(shared: &Shared, lane: Lane) {
    while let Some(job) = next(shared, lane) {
        let Job {
            path,
            exchange,
            reply,
        } = job;
        let (outcome, frame) = draw(shared, path.as_deref(), exchange, &reply);
        let mut state = shared.state.lock_or_recover();
        #[cfg(any(test, feature = "test-support"))]
        {
            state.lanes[lane.index()].child = None;
        }
        state.settle(path, outcome);
        drop(state);
        let _ = reply.send(frame.map_err(|_| outcome));
    }
}

/// The newest job still wanted; superseded ones are dropped on the way.
/// `None` (and the driver stops) when none waits.
fn next(shared: &Shared, lane: Lane) -> Option<Job> {
    let mut state = shared.state.lock_or_recover();
    loop {
        let queue = &mut state.lanes[lane.index()];
        let Some(job) = queue.jobs.pop() else {
            queue.driving = false;
            return None;
        };
        if job.reply.is_canceled() {
            continue;
        }
        if job.path.as_deref().is_some_and(|p| state.superseded(p)) {
            state.settle(job.path, Outcome::Superseded);
            let _ = job.reply.send(Err(Outcome::Superseded));
            continue;
        }
        return Some(job);
    }
}

/// The sides an SVG is drawn at, largest first: a child that dies at a
/// resource limit (a large canvas's layers past the memory limit) is tried
/// again at the next, halving each time.
pub const SIDES: [u32; 4] = [SVG_MAX_SIDE as u32, 4096, 2048, 1024];

/// Runs `exchange` in a child, at a smaller side when one dies at a
/// resource limit; killed at the deadline (counted from the first try) or
/// once nobody wants `path` (or the waiter is gone).
fn draw(
    shared: &Shared,
    path: Option<&str>,
    exchange: Arc<dyn Erased>,
    reply: &Reply,
) -> (Outcome, Result<Answer, NoPicture>) {
    let started = Instant::now();
    let sides = exchange.sides().to_vec();
    for side in sides {
        match attempt(shared, path, &exchange, side, reply, started) {
            Attempt::Ended(outcome, frame) => return (outcome, frame),
            Attempt::HitALimit => {}
        }
    }
    (Outcome::Failed, Err(NoPicture))
}

enum Attempt {
    Ended(Outcome, Result<Answer, NoPicture>),
    /// The child died at a resource limit.
    HitALimit,
}

/// One child running `exchange` at most `side` a side.
fn attempt(
    shared: &Shared,
    path: Option<&str>,
    exchange: &Arc<dyn Erased>,
    side: u32,
    reply: &Reply,
    started: Instant,
) -> Attempt {
    let not_started = Attempt::Ended(Outcome::NotStarted, Err(NoPicture));
    // Held to the end: on Windows dropping it kills the child.
    let Some(mut confined) = shared.helper.as_ref().and_then(|h| h.spawn().ok()) else {
        return not_started;
    };
    let child = &mut confined.child;
    #[cfg(any(test, feature = "test-support"))]
    {
        shared.state.lock_or_recover().lanes[exchange.lane().index()].child = Some(child.id());
    }
    let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        stop(child);
        return not_started;
    };
    // The exchange runs on its own thread, so the child can be killed
    // whatever it blocks on; killing it closes its pipes and ends the
    // exchange.
    let (tx, rx) = mpsc::channel();
    let request = exchange.clone();
    let io = std::thread::Builder::new()
        .name("svg-raster-io".into())
        .spawn(move || {
            let _ = request.write(&mut stdin, side);
            drop(stdin);
            let _ = tx.send(request.read(&mut BufReader::new(stdout), side));
        });
    let Ok(io) = io else {
        stop(child);
        return not_started;
    };
    let answer = loop {
        match rx.recv_timeout(TICK) {
            Ok(answer) => break Ok(answer),
            Err(RecvTimeoutError::Disconnected) => break Ok(Err(Malformed)),
            Err(RecvTimeoutError::Timeout) => {}
        }
        if started.elapsed() >= shared.deadline {
            break Err(Outcome::TimedOut);
        }
        let unwanted = reply.is_canceled()
            || path.is_some_and(|p| shared.state.lock_or_recover().superseded(p));
        if unwanted {
            break Err(Outcome::Superseded);
        }
    };
    let result = match answer {
        Ok(answer) => match (answer, exit_within(child, EXIT_GRACE)) {
            (Ok(Some(answer)), Some(status)) if status.success() => {
                Attempt::Ended(Outcome::Drawn, Ok(answer))
            }
            // It died before it answered, at a memory or CPU limit.
            (Err(Malformed), Some(status)) if svg_raster::hit_a_limit(&status) => {
                Attempt::HitALimit
            }
            _ => Attempt::Ended(Outcome::Failed, Err(NoPicture)),
        },
        Err(stopped) => {
            stop(child);
            Attempt::Ended(stopped, Err(NoPicture))
        }
    };
    let _ = io.join();
    result
}

/// Kills `child` and reaps it.
fn stop(child: &mut std::process::Child) {
    let _ = child.kill();
    let _ = child.wait();
}

/// How `child` exited, if it did within `grace`; `None` (and killed) if
/// it had not by then.
fn exit_within(
    child: &mut std::process::Child,
    grace: Duration,
) -> Option<std::process::ExitStatus> {
    let until = Instant::now() + grace;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status),
            Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(5)),
            _ => {
                stop(child);
                return None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A worker with no rasteriser: every job ends unstarted.
    fn worker() -> SvgWorker {
        SvgWorker::new(None)
    }

    #[test]
    fn a_picture_is_retried_only_when_a_preview_newly_shows_it() {
        let worker = worker();
        worker.want(1, Some("a"));
        let a = futures::executor::block_on(worker.render(Some("a".into()), b"a".to_vec()));
        assert!(a.is_err());
        assert_eq!(worker.outcomes(), [Outcome::NotStarted]);
        assert!(!worker.want(1, Some("a")), "still shown: no retry loop");
        worker.want(1, Some("b"));
        assert!(worker.want(1, Some("a")), "shown again: drawn again");
        assert!(!worker.want(2, Some("a")), "once");
    }

    #[test]
    fn a_superseded_job_is_dropped_before_it_starts() {
        let worker = worker();
        worker.want(1, Some("a"));
        worker.want(1, Some("b"));
        let a = futures::executor::block_on(worker.render(Some("a".into()), b"a".to_vec()));
        assert!(a.is_err());
        assert_eq!(worker.outcomes(), [Outcome::Superseded]);
        assert!(worker.want(1, Some("a")));
    }

    #[test]
    fn a_closed_preview_and_retried_pictures_are_forgotten() {
        let worker = worker();
        worker.want(1, Some("a"));
        worker.want(1, Some("b"));
        worker.want(2, Some("c"));
        worker.release(2);
        assert_eq!(worker.remembered(), (1, 2, 0), "a and c released");
        worker.forget("a");
        worker.forget("c");
        assert_eq!(worker.remembered(), (1, 0, 0));
        for i in 0..1000 {
            worker.want(1, Some(&format!("p{i}")));
            drop(worker.render(Some(format!("p{i}")), Vec::new()));
        }
        let (_, released, retry) = worker.remembered();
        assert!(released <= MAX_REMEMBERED && retry <= MAX_REMEMBERED);
        assert!(worker.outcomes().len() <= MAX_OUTCOMES);
    }
}
