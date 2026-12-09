//! The SVG rasteriser (#208, scar A:185): one dedicated thread at most, so
//! a slow SVG (a large filter, which no render can cancel) never starves
//! the shared executor that decodes every other picture, and never runs
//! beside another SVG.
//!
//! Jobs wait in a stack, newest first. A job for a picture its preview has
//! moved away from, and that no other preview shows, is dropped before it
//! starts: its waiter gets [`NoPicture`], and the next [`SvgWorker::want`]
//! of that picture reports it so the caller can forget that result rather
//! than serve it.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::{Arc, Mutex};

use futures::channel::oneshot;

use crate::model::picture::{self, NoPicture};

/// Draws SVG source to a BGRA frame (`picture::render_svg`; tests inject a
/// slow one).
pub type Render = Arc<dyn Fn(&[u8]) -> Result<image::Frame, NoPicture> + Send + Sync>;

struct Job {
    /// The picture's wire path, when a preview shows it (a `data:` image
    /// has none and is never dropped).
    path: Option<String>,
    source: Vec<u8>,
    reply: oneshot::Sender<Result<image::Frame, NoPicture>>,
}

#[derive(Default)]
struct State {
    jobs: Vec<Job>,
    running: bool,
    /// What each preview (by owner id) shows now.
    wanted: HashMap<u64, String>,
    /// Pictures a preview moved away from.
    released: HashSet<String>,
    /// Pictures whose job was dropped, until wanted again.
    dropped: HashSet<String>,
}

impl State {
    fn superseded(&self, path: &str) -> bool {
        self.released.contains(path) && !self.wanted.values().any(|w| w == path)
    }
}

pub struct SvgWorker {
    state: Arc<Mutex<State>>,
    render: Render,
}

impl Default for SvgWorker {
    fn default() -> Self {
        Self::new(Arc::new(picture::render_svg))
    }
}

impl SvgWorker {
    pub fn new(render: Render) -> Self {
        Self {
            state: Arc::default(),
            render,
        }
    }

    /// Rasterises `source` on the worker; resolves to [`NoPicture`] if it
    /// fails or is dropped as superseded.
    pub fn render(
        &self,
        path: Option<String>,
        source: Vec<u8>,
    ) -> impl Future<Output = Result<image::Frame, NoPicture>> + Send + 'static {
        let (reply, answer) = oneshot::channel();
        let start = {
            let mut state = self.state.lock().unwrap();
            state.jobs.push(Job {
                path,
                source,
                reply,
            });
            !std::mem::replace(&mut state.running, true)
        };
        if start {
            let (state, render) = (self.state.clone(), self.render.clone());
            std::thread::Builder::new()
                .name("svg-raster".into())
                .spawn(move || run(&state, &render))
                .expect("spawn the SVG worker");
        }
        async move { answer.await.unwrap_or(Err(NoPicture)) }
    }

    /// Records that preview `owner` now shows `path` (or nothing). Returns
    /// whether `path`'s last job was dropped as superseded: its cached
    /// failure must be forgotten so it is drawn again.
    pub fn want(&self, owner: u64, path: Option<&str>) -> bool {
        let mut state = self.state.lock().unwrap();
        let before = match path {
            Some(path) => state.wanted.insert(owner, path.to_string()),
            None => state.wanted.remove(&owner),
        };
        if let Some(before) = before.filter(|b| Some(b.as_str()) != path) {
            state.released.insert(before);
        }
        let Some(path) = path else {
            return false;
        };
        state.released.remove(path);
        state.dropped.remove(path)
    }

    /// Whether no job waits or runs.
    pub fn is_idle(&self) -> bool {
        let state = self.state.lock().unwrap();
        !state.running && state.jobs.is_empty()
    }
}

fn run(state: &Mutex<State>, render: &Render) {
    loop {
        let job = {
            let mut s = state.lock().unwrap();
            loop {
                let Some(job) = s.jobs.pop() else {
                    s.running = false;
                    return;
                };
                let superseded = job.path.as_deref().is_some_and(|p| s.superseded(p));
                if superseded {
                    s.dropped.extend(job.path);
                } else if !job.reply.is_canceled() {
                    break job;
                }
            }
        };
        let frame = render(&job.source);
        let _ = job.reply.send(frame);
    }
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
}
