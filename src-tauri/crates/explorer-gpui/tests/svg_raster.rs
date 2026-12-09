//! The SVG rasteriser out of process (#208, scar A:185): the shell's own
//! binary, started in its helper mode, draws each SVG under hard limits,
//! and the queue kills it at its deadline or when nobody wants it. These
//! drive the real binary; its debug-only faults (`svg_raster::FAULTS_ENV`)
//! make it hang, panic, run out of memory or answer garbage.

use std::future::Future;
use std::path::Path;
use std::time::{Duration, Instant};

use explorer_gpui::model::picture::NoPicture;
use explorer_gpui::model::svg_raster::{Helper, FAULTS_ENV, MARKER};
use explorer_gpui::model::svg_worker::{Outcome, SvgWorker};

/// The shell's binary as the rasteriser, its faults armed with `scratch`
/// as their folder.
fn helper(scratch: &Path) -> Helper {
    Helper::at(env!("CARGO_BIN_EXE_explorer-gpui")).with_env(FAULTS_ENV, scratch)
}

fn worker(scratch: &Path, deadline: Duration) -> SvgWorker {
    SvgWorker::with_deadline(Some(helper(scratch)), deadline)
}

fn svg(body: &str) -> Vec<u8> {
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="30" height="10">{body}<rect width="30" height="10" fill="#ff0000"/></svg>"##
    )
    .into_bytes()
}

/// The answer to `job` within `wait`, or `None`: a hang fails the test
/// rather than the suite.
fn answer(
    job: impl Future<Output = Result<image::Frame, NoPicture>> + Send + 'static,
    wait: Duration,
) -> Option<Result<image::Frame, NoPicture>> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(futures::executor::block_on(job));
    });
    rx.recv_timeout(wait).ok()
}

fn until(what: &str, f: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Whether process `pid` is gone (reaped).
#[cfg(target_os = "linux")]
fn gone(pid: u32) -> bool {
    !Path::new(&format!("/proc/{pid}")).exists()
}

#[cfg(not(target_os = "linux"))]
fn gone(_: u32) -> bool {
    true
}

const LONG: Duration = Duration::from_secs(30);

#[test]
fn a_real_svg_draws_through_the_helper() {
    let scratch = tempfile::tempdir().unwrap();
    let worker = worker(scratch.path(), LONG);
    let frame = answer(worker.render(None, svg("")), LONG)
        .expect("answered")
        .expect("drawn");
    assert_eq!(frame.buffer().dimensions(), (60, 20), "at twice its size");
    assert_eq!(
        &frame.buffer().as_raw()[..4],
        &[0, 0, 255, 255],
        "red, BGRA"
    );
    assert_eq!(worker.outcomes(), [Outcome::Drawn]);
    until("the worker to settle", || worker.is_idle());
}

/// The child inherits none of the shell's environment but what its loader
/// and fonts need.
#[test]
fn the_child_inherits_no_environment() {
    let scratch = tempfile::tempdir().unwrap();
    let worker = worker(scratch.path(), LONG);
    let drawn = answer(worker.render(None, svg("<!--te-fault:env-->")), LONG);
    assert!(drawn.expect("answered").is_ok(), "{:?}", worker.outcomes());
}

/// A child that never answers is killed at the deadline; the picture is
/// not failed for good: the next preview to show it draws it again.
#[test]
fn a_hung_child_is_killed_at_its_deadline_and_retried_when_shown_again() {
    let scratch = tempfile::tempdir().unwrap();
    let worker = worker(scratch.path(), Duration::from_millis(400));
    let source = svg("<!--te-fault:hang-once:a-->");
    worker.want(1, Some("a"));
    let started = Instant::now();
    let job = worker.render(Some("a".into()), source.clone());
    until("the child to start", || worker.child().is_some());
    let pid = worker.child().unwrap();
    assert!(answer(job, LONG).expect("answered").is_err());
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "at the deadline"
    );
    assert_eq!(worker.outcomes(), [Outcome::TimedOut]);
    assert!(gone(pid), "the child was killed and reaped");

    assert!(
        !worker.want(1, Some("a")),
        "still shown: not redrawn at once"
    );
    worker.want(1, Some("b"));
    assert!(worker.want(1, Some("a")), "shown again: drawn again");
    let again = answer(worker.render(Some("a".into()), source), LONG);
    assert!(again.expect("answered").is_ok(), "drawn the second time");
}

/// A child drawing a picture nobody shows any more is killed, the newest
/// job runs next, and a job passed over before its turn never starts.
#[test]
fn a_child_nobody_wants_is_killed_and_the_newest_job_runs_next() {
    let scratch = tempfile::tempdir().unwrap();
    let worker = worker(scratch.path(), LONG);
    worker.want(1, Some("h"));
    worker.want(2, Some("h"));
    let hung = worker.render(Some("h".into()), svg("<!--te-fault:hang-->"));
    until("the child to start", || worker.child().is_some());
    let pid = worker.child().unwrap();
    worker.want(1, Some("b"));
    let b = worker.render(Some("b".into()), svg("<!--te-fault:panic-->"));
    worker.want(1, Some("c"));
    let c = worker.render(Some("c".into()), svg(""));
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(worker.child(), Some(pid), "preview 2 still shows it");

    let started = Instant::now();
    worker.release(2);
    assert!(answer(hung, LONG).expect("answered").is_err());
    assert!(started.elapsed() < Duration::from_secs(5), "killed at once");
    assert!(answer(c, LONG).expect("answered").is_ok());
    assert!(answer(b, LONG).expect("answered").is_err());
    until("the worker to settle", || worker.is_idle());
    assert!(gone(pid));
    assert_eq!(
        worker.outcomes(),
        [Outcome::Superseded, Outcome::Drawn, Outcome::Superseded],
        "newest first; b was dropped before it started (it would panic)"
    );
    assert!(
        worker.want(1, Some("b")),
        "a dropped picture is drawn when shown"
    );
}

/// A panicking child fails its own picture for good, writes no crash
/// report, and the next SVG still draws.
#[test]
fn a_panicking_child_fails_its_picture_without_a_crash_report() {
    let scratch = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let worker = SvgWorker::new(Some(
        helper(scratch.path())
            .with_env("HOME", home.path())
            .with_env("XDG_DATA_HOME", home.path())
            .with_env("XDG_CONFIG_HOME", home.path()),
    ));
    worker.want(1, Some("boom"));
    let boom = answer(
        worker.render(Some("boom".into()), svg("<!--te-fault:panic-->")),
        LONG,
    );
    assert!(boom.expect("answered").is_err());
    assert_eq!(worker.outcomes(), [Outcome::Failed]);
    worker.want(1, Some("calm"));
    assert!(!worker.want(1, Some("boom")), "a failure is kept");
    let calm = answer(worker.render(None, svg("")), LONG);
    assert!(calm.expect("answered").is_ok());
    let written: Vec<_> = walk(home.path());
    assert!(written.is_empty(), "nothing written: {written:?}");
}

fn walk(dir: &Path) -> Vec<std::path::PathBuf> {
    std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .flat_map(|e| {
            let path = e.path();
            if path.is_dir() {
                let mut inner = walk(&path);
                inner.push(path);
                inner
            } else {
                vec![path]
            }
        })
        .collect()
}

/// A child past its memory limit dies at once rather than taking the
/// machine's memory (macOS enforces no memory rlimit: there the deadline
/// bounds it).
#[cfg(any(target_os = "linux", windows))]
#[test]
fn a_child_past_its_memory_limit_fails_its_picture() {
    let scratch = tempfile::tempdir().unwrap();
    let worker = worker(scratch.path(), LONG);
    let started = Instant::now();
    let oom = answer(worker.render(None, svg("<!--te-fault:oom-->")), LONG);
    assert!(oom.expect("answered").is_err());
    assert_eq!(worker.outcomes(), [Outcome::Failed]);
    assert!(
        started.elapsed() < Duration::from_secs(20),
        "it died at its limit, not at the deadline"
    );
}

#[test]
fn garbage_and_short_answers_fail_the_picture() {
    let scratch = tempfile::tempdir().unwrap();
    let worker = worker(scratch.path(), LONG);
    for fault in ["garbage", "short"] {
        let job = worker.render(None, svg(&format!("<!--te-fault:{fault}-->")));
        assert!(answer(job, LONG).expect("answered").is_err(), "{fault}");
    }
    assert_eq!(worker.outcomes(), [Outcome::Failed, Outcome::Failed]);
}

/// The helper mode takes its marker alone; anything else after it is
/// refused without drawing.
#[test]
fn the_helper_mode_refuses_extra_arguments() {
    let status = std::process::Command::new(env!("CARGO_BIN_EXE_explorer-gpui"))
        .args([MARKER, "/etc/passwd"])
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(64));
}
