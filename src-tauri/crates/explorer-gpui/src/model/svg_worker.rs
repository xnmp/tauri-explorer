//! The SVG rasteriser (#208, scar A:185): one dedicated thread renders at a
//! time, so a slow SVG (a large filter, which no render can cancel) never
//! starves the shared executor that decodes every other picture, and never
//! runs beside another SVG.
//!
//! Jobs wait in a stack, newest first. A job for a picture its preview has
//! moved away from, and that no other preview shows, is dropped before it
//! starts: its waiter gets [`NoPicture`], and the next [`SvgWorker::want`]
//! of that picture reports it so the caller can forget that result rather
//! than serve it.
//!
//! A render that panics fails its own job; the worker goes on. A render
//! that runs past [`DEADLINE`] while newer jobs wait is abandoned: its
//! waiter gets [`NoPicture`] at once, its thread finishes on its own with
//! the result discarded, and a fresh thread takes the queue. At most
//! [`MAX_ABANDONED`] such threads run at once; past that, newer jobs wait.

use std::collections::HashMap;
use std::future::Future;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use futures::channel::oneshot;

use crate::model::picture::{self, NoPicture};

/// Draws SVG source to a BGRA frame (`picture::render_svg`; tests inject
/// slow and panicking ones).
pub type Render = Arc<dyn Fn(&[u8]) -> Result<image::Frame, NoPicture> + Send + Sync>;

type Reply = oneshot::Sender<Result<image::Frame, NoPicture>>;

/// How long a render may run while newer jobs wait before it is abandoned.
pub const DEADLINE: Duration = Duration::from_secs(5);

/// The most abandoned renders still running at once.
pub const MAX_ABANDONED: usize = 2;

/// The most pictures remembered as released or dropped: past it the
/// oldest are forgotten (a released one then renders rather than being
/// dropped; a dropped one shows its failure until it is drawn afresh).
const MAX_REMEMBERED: usize = 256;

struct Job {
    /// The picture's wire path, when a preview shows it (a `data:` image
    /// has none and is never dropped).
    path: Option<String>,
    source: Vec<u8>,
    reply: Reply,
}

/// The render the current thread is running.
struct Running {
    started: Instant,
    reply: Option<Reply>,
}

#[derive(Default)]
struct State {
    jobs: Vec<Job>,
    /// The thread that takes the queue, if one runs.
    worker: Option<u64>,
    next_worker: u64,
    running: Option<Running>,
    /// Abandoned renders still running.
    abandoned: usize,
    /// A watchdog thread waits on the running render.
    watching: bool,
    /// What each preview (by owner id) shows now.
    wanted: HashMap<u64, String>,
    /// Pictures a preview moved away from, oldest first.
    released: Vec<String>,
    /// Pictures whose job was dropped, until wanted again; oldest first.
    dropped: Vec<String>,
}

impl State {
    fn superseded(&self, path: &str) -> bool {
        self.released.iter().any(|r| r == path) && !self.wanted.values().any(|w| w == path)
    }

    /// Whether a job waits that would run (not superseded, still awaited).
    fn waiting(&self) -> bool {
        self.jobs.iter().any(|job| {
            !job.reply.is_canceled() && !job.path.as_deref().is_some_and(|p| self.superseded(p))
        })
    }

    fn release(&mut self, path: String) {
        remember(&mut self.released, path);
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
    /// Wakes the watchdog when the running render or the queue changes.
    changed: Condvar,
    render: Render,
    deadline: Duration,
}

pub struct SvgWorker {
    shared: Arc<Shared>,
}

impl Default for SvgWorker {
    fn default() -> Self {
        Self::new(Arc::new(picture::render_svg))
    }
}

impl SvgWorker {
    pub fn new(render: Render) -> Self {
        Self::with_deadline(render, DEADLINE)
    }

    /// A worker abandoning renders past `deadline` (tests use a short one).
    pub fn with_deadline(render: Render, deadline: Duration) -> Self {
        Self {
            shared: Arc::new(Shared {
                state: Mutex::default(),
                changed: Condvar::new(),
                render,
                deadline,
            }),
        }
    }

    /// Rasterises `source` on the worker; resolves to [`NoPicture`] if it
    /// fails, panics, is abandoned past the deadline or is dropped as
    /// superseded.
    pub fn render(
        &self,
        path: Option<String>,
        source: Vec<u8>,
    ) -> impl Future<Output = Result<image::Frame, NoPicture>> + Send + 'static {
        let (reply, answer) = oneshot::channel();
        {
            let mut state = self.shared.state.lock().unwrap();
            state.jobs.push(Job {
                path,
                source,
                reply,
            });
            if state.worker.is_none() {
                spawn_worker(&self.shared, &mut state);
            } else {
                watch(&self.shared, &mut state);
            }
        }
        self.shared.changed.notify_all();
        async move { answer.await.unwrap_or(Err(NoPicture)) }
    }

    /// Records that preview `owner` now shows `path` (or nothing). Returns
    /// whether `path`'s last job was dropped as superseded: its cached
    /// failure must be forgotten so it is drawn again.
    pub fn want(&self, owner: u64, path: Option<&str>) -> bool {
        let mut state = self.shared.state.lock().unwrap();
        let before = match path {
            Some(path) => state.wanted.insert(owner, path.to_string()),
            None => state.wanted.remove(&owner),
        };
        if let Some(before) = before.filter(|b| Some(b.as_str()) != path) {
            state.release(before);
        }
        let Some(path) = path else {
            return false;
        };
        take(&mut state.released, path);
        take(&mut state.dropped, path)
    }

    /// Preview `owner` is gone: it shows nothing any more.
    pub fn release(&self, owner: u64) {
        self.want(owner, None);
    }

    /// `path`'s picture left the shell's cache: nothing about it matters
    /// any more.
    pub fn forget(&self, path: &str) {
        let mut state = self.shared.state.lock().unwrap();
        take(&mut state.released, path);
        take(&mut state.dropped, path);
    }

    /// Whether no job waits or runs, abandoned renders included.
    pub fn is_idle(&self) -> bool {
        let state = self.shared.state.lock().unwrap();
        state.worker.is_none() && state.jobs.is_empty() && state.abandoned == 0
    }

    /// How many previews it remembers as showing something, and pictures
    /// as released or dropped.
    pub fn remembered(&self) -> (usize, usize, usize) {
        let state = self.shared.state.lock().unwrap();
        (
            state.wanted.len(),
            state.released.len(),
            state.dropped.len(),
        )
    }
}

fn spawn_worker(shared: &Arc<Shared>, state: &mut State) {
    state.next_worker += 1;
    let id = state.next_worker;
    state.worker = Some(id);
    let shared = shared.clone();
    std::thread::Builder::new()
        .name("svg-raster".into())
        .spawn(move || run(&shared, id))
        .expect("spawn the SVG worker");
}

/// Starts the watchdog if a render runs while jobs wait.
fn watch(shared: &Arc<Shared>, state: &mut State) {
    if state.watching || state.running.is_none() {
        return;
    }
    state.watching = true;
    let shared = shared.clone();
    std::thread::Builder::new()
        .name("svg-watchdog".into())
        .spawn(move || watchdog(&shared))
        .expect("spawn the SVG watchdog");
}

fn run(shared: &Arc<Shared>, id: u64) {
    loop {
        let job = {
            let mut s = shared.state.lock().unwrap();
            let job = loop {
                let Some(job) = s.jobs.pop() else {
                    s.worker = None;
                    drop(s);
                    shared.changed.notify_all();
                    return;
                };
                let superseded = job.path.as_deref().is_some_and(|p| s.superseded(p));
                if superseded {
                    if let Some(path) = job.path {
                        remember(&mut s.dropped, path);
                    }
                } else if !job.reply.is_canceled() {
                    break job;
                }
            };
            s.running = Some(Running {
                started: Instant::now(),
                reply: Some(job.reply),
            });
            if s.waiting() {
                watch(shared, &mut s);
            }
            job.source
        };
        shared.changed.notify_all();
        // A panicking render fails its own job; the worker goes on.
        let frame =
            catch_unwind(AssertUnwindSafe(|| (shared.render)(&job))).unwrap_or(Err(NoPicture));
        let mut s = shared.state.lock().unwrap();
        if s.worker != Some(id) {
            // Abandoned: its waiter was answered; this result is dropped.
            s.abandoned -= 1;
            drop(s);
            shared.changed.notify_all();
            return;
        }
        if let Some(reply) = s.running.take().and_then(|r| r.reply) {
            let _ = reply.send(frame);
        }
    }
}

/// Abandons the running render once it passes the deadline while jobs
/// wait, and hands the queue to a fresh thread; exits when nothing runs or
/// nothing waits.
fn watchdog(shared: &Arc<Shared>) {
    let mut s = shared.state.lock().unwrap();
    while let Some(started) = s.running.as_ref().map(|r| r.started) {
        if !s.waiting() {
            break;
        }
        let due = started + shared.deadline;
        let now = Instant::now();
        if now < due {
            s = shared.changed.wait_timeout(s, due - now).unwrap().0;
            continue;
        }
        if s.abandoned >= MAX_ABANDONED {
            // Newer jobs wait for an abandoned render to end.
            s = shared.changed.wait_timeout(s, shared.deadline).unwrap().0;
            continue;
        }
        let running = s.running.take().expect("a render runs");
        if let Some(reply) = running.reply {
            let _ = reply.send(Err(NoPicture));
        }
        s.abandoned += 1;
        spawn_worker(shared, &mut s);
        // Every wait is bounded: a wake-up missed between checks costs at
        // most one deadline.
        s = shared.changed.wait_timeout(s, shared.deadline).unwrap().0;
    }
    s.watching = false;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Condvar;
    use std::time::Duration;

    /// A renderer that records each source and waits at a gate.
    type Gate = Arc<(Mutex<bool>, Condvar)>;
    type Seen = Arc<Mutex<Vec<String>>>;

    fn gated() -> (Render, Gate, Seen) {
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (g, log) = (gate.clone(), seen.clone());
        let render: Render = Arc::new(move |source| {
            log.lock()
                .unwrap()
                .push(String::from_utf8_lossy(source).into_owned());
            let (open, wake) = &*g;
            let guard = open.lock().unwrap();
            drop(wake.wait_timeout_while(guard, Duration::from_secs(20), |o| !*o));
            Ok(image::Frame::new(image::RgbaImage::new(1, 1)))
        });
        (render, gate, seen)
    }

    fn open(gate: &(Mutex<bool>, Condvar)) {
        *gate.0.lock().unwrap() = true;
        gate.1.notify_all();
    }

    fn until(f: impl Fn() -> bool) {
        for _ in 0..2000 {
            if f() {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("timed out");
    }

    #[test]
    fn one_render_at_a_time_newest_first_and_superseded_jobs_are_dropped() {
        let (render, gate, seen) = gated();
        let worker = SvgWorker::new(render);
        let owner = 1;
        worker.want(owner, Some("a"));
        let a = worker.render(Some("a".into()), b"a".to_vec());
        until(|| seen.lock().unwrap().len() == 1);
        worker.want(owner, Some("b"));
        let b = worker.render(Some("b".into()), b"b".to_vec());
        let data = worker.render(None, b"data".to_vec());
        worker.want(owner, Some("c"));
        let c = worker.render(Some("c".into()), b"c".to_vec());
        open(&gate);
        let block = futures::executor::block_on;
        assert!(block(a).is_ok(), "a started before it was superseded");
        assert!(block(c).is_ok());
        assert!(block(data).is_ok(), "no preview owns it");
        assert!(block(b).is_err(), "superseded before it started");
        until(|| worker.is_idle());
        assert_eq!(
            *seen.lock().unwrap(),
            ["a", "c", "data"],
            "one at a time, newest first"
        );
        assert!(
            worker.want(owner, Some("b")),
            "its dropped result is reported"
        );
        assert!(!worker.want(owner, Some("b")), "once");
        assert!(!worker.want(owner, Some("c")));
    }

    #[test]
    fn a_picture_another_preview_still_shows_is_not_dropped() {
        let (render, gate, seen) = gated();
        let worker = SvgWorker::new(render);
        worker.want(1, Some("busy"));
        let busy = worker.render(Some("busy".into()), b"busy".to_vec());
        until(|| seen.lock().unwrap().len() == 1);
        worker.want(1, Some("shared"));
        worker.want(2, Some("shared"));
        let shared = worker.render(Some("shared".into()), b"shared".to_vec());
        worker.want(1, None);
        open(&gate);
        let block = futures::executor::block_on;
        assert!(block(busy).is_ok());
        assert!(block(shared).is_ok(), "preview 2 still shows it");
    }

    /// The answer to `job` within `wait`, or `None`: a hang fails the test
    /// rather than the suite.
    fn answer(
        job: impl Future<Output = Result<image::Frame, NoPicture>> + Send + 'static,
        wait: Duration,
    ) -> Option<Result<(), NoPicture>> {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(futures::executor::block_on(job).map(|_| ()));
        });
        rx.recv_timeout(wait).ok()
    }

    fn by_source(f: impl Fn(&str) + Send + Sync + 'static) -> Render {
        Arc::new(move |source| {
            f(std::str::from_utf8(source).unwrap());
            Ok(image::Frame::new(image::RgbaImage::new(1, 1)))
        })
    }

    #[test]
    fn a_panicking_render_fails_its_own_job_and_the_worker_goes_on() {
        let worker = SvgWorker::new(by_source(|s| {
            if s == "boom" {
                panic!("a renderer bug");
            }
        }));
        let second = Duration::from_secs(10);
        assert_eq!(
            answer(worker.render(None, b"boom".to_vec()), second),
            Some(Err(NoPicture))
        );
        assert_eq!(
            answer(worker.render(None, b"fine".to_vec()), second),
            Some(Ok(())),
            "the next SVG still draws"
        );
        until(|| worker.is_idle());
    }

    /// A render that never ends in time (a huge `feMorphology`) is
    /// abandoned once newer jobs wait past the deadline; at most two such
    /// renders run on, and newer jobs then wait.
    #[test]
    fn a_render_past_the_deadline_is_abandoned_for_the_jobs_behind_it() {
        let (gate, live, peak) = (
            Arc::new((Mutex::new(false), Condvar::new())),
            Arc::new(Mutex::new(0usize)),
            Arc::new(Mutex::new(0usize)),
        );
        let (g, l, p) = (gate.clone(), live.clone(), peak.clone());
        let worker = SvgWorker::with_deadline(
            by_source(move |s| {
                if s.starts_with("slow") {
                    let now = {
                        let mut live = l.lock().unwrap();
                        *live += 1;
                        *live
                    };
                    let mut peak = p.lock().unwrap();
                    *peak = (*peak).max(now);
                    drop(peak);
                    let (open, wake) = &*g;
                    let guard = open.lock().unwrap();
                    drop(wake.wait_timeout_while(guard, Duration::from_secs(30), |o| !*o));
                    *l.lock().unwrap() -= 1;
                }
            }),
            Duration::from_millis(100),
        );
        let wait = Duration::from_secs(10);
        let slow1 = worker.render(None, b"slow1".to_vec());
        until(|| *live.lock().unwrap() == 1);
        assert_eq!(
            answer(worker.render(None, b"next".to_vec()), wait),
            Some(Ok(())),
            "drawn while the slow one runs on"
        );
        assert_eq!(answer(slow1, wait), Some(Err(NoPicture)), "abandoned");
        let slow2 = worker.render(None, b"slow2".to_vec());
        until(|| *live.lock().unwrap() == 2);
        let slow3 = worker.render(None, b"slow3".to_vec());
        until(|| *live.lock().unwrap() == 3);
        assert_eq!(answer(slow2, wait), Some(Err(NoPicture)));
        let last = worker.render(None, b"last".to_vec());
        assert_eq!(
            answer(last, Duration::from_millis(600)),
            None,
            "two abandoned renders run: the queue waits"
        );
        open(&gate);
        assert!(answer(slow3, wait).is_some());
        until(|| worker.is_idle());
        assert_eq!(*peak.lock().unwrap(), 3, "one running, two abandoned");
    }

    #[test]
    fn a_closed_preview_and_dropped_pictures_are_forgotten() {
        let worker = SvgWorker::new(by_source(|_| {}));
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
        }
        let (_, released, dropped) = worker.remembered();
        assert!(released <= MAX_REMEMBERED && dropped == 0, "{released}");
    }
}
