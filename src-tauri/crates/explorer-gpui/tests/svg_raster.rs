//! The SVG rasteriser out of process (#208, scar A:185): the shell's own
//! binary, started in its helper mode, draws each SVG under hard limits,
//! and the queue kills it at its deadline or when nobody wants it. These
//! drive the real binary; its debug-only faults (`svg_raster::FAULTS_ENV`)
//! make it hang, panic, run out of memory or answer garbage.

use std::future::Future;
use std::path::Path;
use std::time::{Duration, Instant};

use explorer_gpui::model::picture::NoPicture;
#[cfg(unix)]
use explorer_gpui::model::svg_raster::{self, PARENT_ENV};
use explorer_gpui::model::svg_raster::{Helper, FAULTS_ENV, MARKER};
#[cfg(any(target_os = "linux", windows))]
use explorer_gpui::model::svg_worker::SIDES;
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
#[cfg(unix)]
fn gone(pid: u32) -> bool {
    // Signal 0 only checks: a reaped pid is ESRCH (as `/proc/<pid>` gone).
    let alive = unsafe { libc::kill(pid as libc::pid_t, 0) } == 0;
    !alive && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
}

#[cfg(windows)]
fn gone(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    const STILL_ACTIVE: u32 = 259;
    // SAFETY: a query-only handle, closed before returning.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return true;
        }
        let mut code = 0u32;
        let read = GetExitCodeProcess(handle, &mut code);
        CloseHandle(handle);
        read != 0 && code != STILL_ACTIVE
    }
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
    // Real time: the child is killed by a wall-clock deadline, so the test
    // keeps one, but sized so a loaded machine cannot starve the redraw below
    // (its own child must start and draw inside a fresh deadline: 3 s was
    // too short on a full Windows runner).
    let worker = worker(scratch.path(), Duration::from_secs(8));
    let source = svg("<!--te-fault:hang-once:a-->");
    worker.want(1, Some("a"));
    let started = Instant::now();
    let job = worker.render(Some("a".into()), source.clone());
    until("the child to start", || worker.child().is_some());
    let pid = worker.child().unwrap();
    assert!(answer(job, LONG).expect("answered").is_err());
    assert!(
        started.elapsed() < Duration::from_secs(30),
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

/// A started child never outlives its handle, whatever way its owner ends:
/// dropped, it is killed and reaped.
#[test]
fn a_dropped_child_is_killed_and_reaped() {
    let scratch = tempfile::tempdir().unwrap();
    // It waits for a request that never comes.
    let mut child = helper(scratch.path()).spawn().unwrap();
    let pid = child.child.id();
    assert!(child.child.try_wait().unwrap().is_none(), "running");
    drop(child);
    assert!(gone(pid));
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
    // What this proves: the helper mode (`child_mode`, before anything in
    // `main` installs the crash hook) writes nothing under a HOME and data
    // folder of its own. It does not prove the shell's hook would stay
    // silent for a panic in the child: that hook is never installed there.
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

/// Garbage, a short frame, a panic or a refusal fails the picture with
/// one child: only a death at a resource limit is worth another try.
#[test]
fn garbage_short_answers_panics_and_refusals_fail_the_picture_at_once() {
    let scratch = tempfile::tempdir().unwrap();
    let worker = worker(scratch.path(), LONG);
    let refused = r#"<svg xmlns="http://www.w3.org/2000/svg" width="0" height="10"><!--te-fault:count:refused--></svg>"#;
    let mut sources: Vec<(&str, Vec<u8>)> = ["garbage", "short", "panic"]
        .into_iter()
        .map(|f| {
            (
                f,
                svg(&format!("<!--te-fault:count:{f}--><!--te-fault:{f}-->")),
            )
        })
        .collect();
    sources.push(("refused", refused.as_bytes().to_vec()));
    for (fault, source) in sources {
        let job = worker.render(None, source);
        assert!(answer(job, LONG).expect("answered").is_err(), "{fault}");
        let started = std::fs::read(scratch.path().join(format!("count-{fault}"))).unwrap();
        assert_eq!(started.len(), 1, "{fault}: one child");
    }
    assert_eq!(worker.outcomes(), [Outcome::Failed; 4]);
}

/// A canvas whose layers outgrow the child's memory limit at its full
/// side (nested opacity groups, a mask over opacity, as design tools
/// export) is drawn again at a smaller side rather than failed: the first
/// child aborts at the limit, the second draws at the next side down, the
/// largest that fits.
#[cfg(any(target_os = "linux", windows))]
#[test]
fn a_large_svg_past_the_memory_limit_is_drawn_at_a_smaller_side() {
    let scratch = tempfile::tempdir().unwrap();
    let worker = worker(scratch.path(), LONG);
    let rect = |fill: &str| format!(r#"<rect width="4096" height="4096" fill="{fill}"/>"#);
    let canvas = |body: String| {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="4096" height="4096">{body}</svg>"#
        )
    };
    let nested = canvas(format!(
        r#"<!--te-fault:count:nested--><g opacity="0.5"><g opacity="0.5"><g opacity="0.5">{}</g></g></g>"#,
        rect("red")
    ));
    let masked = canvas(format!(
        r#"<!--te-fault:count:masked--><defs><mask id="m"><g opacity="0.5">{}</g></mask></defs><g opacity="0.5" mask="url(#m)">{}<g opacity="0.5">{}</g></g>"#,
        rect("white"),
        rect("red"),
        rect("red")
    ));
    assert_eq!(&SIDES[..2], [8192, 4096]);
    for (name, source) in [("nested", nested), ("masked", masked)] {
        let frame = answer(worker.render(None, source.into_bytes()), LONG)
            .expect("answered")
            .expect("drawn");
        assert_eq!(
            frame.buffer().dimensions(),
            (4096, 4096),
            "{name}: the next side down"
        );
        let started = std::fs::read(scratch.path().join(format!("count-{name}"))).unwrap();
        assert_eq!(started.len(), 2, "{name}: one death at 8192, then drawn");
    }
    assert_eq!(worker.outcomes(), [Outcome::Drawn, Outcome::Drawn]);
}

/// The child lowers its limits under what it inherited: a hard limit
/// already lower than its own (`ulimit -H`) is kept, not refused.
#[cfg(unix)]
#[test]
fn the_helper_draws_under_lower_inherited_hard_limits() {
    use std::os::unix::process::CommandExt as _;
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_explorer-gpui"));
    command
        .arg(MARKER)
        .env_clear()
        .env(PARENT_ENV, std::process::id().to_string())
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    // SAFETY: setrlimit is async-signal-safe; nothing else runs here.
    unsafe {
        command.pre_exec(|| {
            let lower = |resource, hard: u64| {
                let limit = libc::rlimit {
                    rlim_cur: hard as libc::rlim_t,
                    rlim_max: hard as libc::rlim_t,
                };
                match libc::setrlimit(resource, &limit) {
                    0 => Ok(()),
                    _ => Err(std::io::Error::last_os_error()),
                }
            };
            #[cfg(target_os = "linux")]
            lower(libc::RLIMIT_DATA, 900_000 * 1024)?;
            lower(libc::RLIMIT_CPU, 15)
        });
    }
    let mut child = command.spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    svg_raster::write_request(&mut stdin, 64, &svg("")).unwrap();
    drop(stdin);
    let mut stdout = child.stdout.take().unwrap();
    let drawn = svg_raster::read_response(&mut stdout, 64);
    let status = child.wait().unwrap();
    let frame = drawn.expect("answered").expect("drawn");
    assert_eq!(frame.buffer().dimensions(), (60, 20));
    assert!(status.success(), "{status:?}");
}

/// The helper is served before the shell's single-instance routing: given
/// a runtime dir and a profile of its own, it draws and leaves no
/// instance lock or socket, so it never takes the lock from, nor forwards
/// a launch to, a running shell.
#[cfg(target_os = "linux")]
#[test]
fn the_helper_draws_before_any_single_instance_claim() {
    let home = tempfile::tempdir().unwrap();
    let runtime = tempfile::tempdir().unwrap();
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_explorer-gpui"))
        .arg(MARKER)
        // No display or session bus: a GUI reached by mistake cannot open.
        .env_clear()
        .envs(
            [
                "HOME",
                "XDG_CONFIG_HOME",
                "XDG_DATA_HOME",
                "XDG_CACHE_HOME",
                "XDG_STATE_HOME",
            ]
            .map(|key| (key, home.path())),
        )
        .env("XDG_RUNTIME_DIR", runtime.path())
        .env(PARENT_ENV, std::process::id().to_string())
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    svg_raster::write_request(&mut stdin, 64, &svg("")).unwrap();
    drop(stdin);
    let mut stdout = child.stdout.take().unwrap();
    let reader = std::thread::spawn(move || svg_raster::read_response(&mut stdout, 64));
    let deadline = Instant::now() + Duration::from_secs(20);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break Some(status);
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let left: Vec<_> = std::fs::read_dir(runtime.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert!(left.is_empty(), "instance files left: {left:?}");
    let status = status.expect("the helper exited");
    assert!(status.success(), "{status:?}");
    let frame = reader.join().unwrap().expect("answered").expect("drawn");
    assert_eq!(frame.buffer().dimensions(), (60, 20));
}

/// A child whose parent is not the one named to it (its parent died, and
/// it was handed to another) draws nothing.
#[cfg(unix)]
#[test]
fn a_child_whose_parent_is_gone_draws_nothing() {
    let scratch = tempfile::tempdir().unwrap();
    let worker = SvgWorker::new(Some(helper(scratch.path()).with_env(PARENT_ENV, "1")));
    let job = answer(worker.render(None, svg("")), LONG);
    assert!(job.expect("answered").is_err());
    assert_eq!(worker.outcomes(), [Outcome::Failed]);
}

/// Any rasteriser marker this binary does not speak (an older or newer
/// shell's) exits at once: it never starts the GUI from a preview.
#[test]
fn an_unknown_rasteriser_marker_never_starts_the_gui() {
    let home = tempfile::tempdir().unwrap();
    for marker in [
        "--te-svg-raster-v1",
        "--te-svg-raster-v99",
        "--te-svg-raster",
    ] {
        let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_explorer-gpui"))
            .arg(marker)
            // No display, session bus or runtime folder: a GUI started by
            // mistake cannot reach the user's session, and its home and
            // data folders are private.
            .env_clear()
            .envs(
                [
                    "HOME",
                    "XDG_CONFIG_HOME",
                    "XDG_DATA_HOME",
                    "XDG_CACHE_HOME",
                    "XDG_STATE_HOME",
                ]
                .map(|key| (key, home.path())),
            )
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let end = Instant::now() + Duration::from_secs(10);
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break Some(status);
            }
            if Instant::now() > end {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        assert_eq!(status.and_then(|s| s.code()), Some(64), "{marker}");
    }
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

// ── Other document kinds through the same helper (batch PV-a) ─────────────

const LANDMARKS: &[u8] = include_bytes!("../../../../src/lib/api/fixtures/preview-landmarks.pdf");

/// `LANDMARKS` with a PDF comment carrying a test fault after its header.
fn faulty_pdf(fault: &str) -> Vec<u8> {
    let mut bytes = b"%PDF-1.7\n%".to_vec();
    bytes.extend(fault.as_bytes());
    bytes.extend(&LANDMARKS[8..]);
    bytes
}

fn run<T: Send + 'static>(
    job: impl Future<Output = Result<T, NoPicture>> + Send + 'static,
) -> Option<Result<T, NoPicture>> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(futures::executor::block_on(job));
    });
    rx.recv_timeout(LONG).ok()
}

/// A PDF's page sizes and a page with its links come from the helper
/// child, under the same queue as SVGs, each under its own request tag.
#[test]
fn a_pdf_is_read_and_drawn_in_the_helper() {
    use explorer_gpui::model::pdf_raster::{InfoJob, LinkTarget, PageJob};
    let scratch = tempfile::tempdir().unwrap();
    let worker = worker(scratch.path(), LONG);
    let bytes = std::sync::Arc::new(LANDMARKS.to_vec());
    let info = run(worker.run(None, InfoJob(bytes.clone())))
        .expect("answered")
        .expect("read")
        .expect("a PDF");
    assert_eq!(info.pages.len(), 3);
    assert_eq!((info.pages[1].width, info.pages[1].height), (800., 600.));
    let page = run(worker.run(
        None,
        PageJob {
            bytes,
            index: 1,
            scale: 0.5,
            inks: None,
        },
    ))
    .expect("answered")
    .expect("drawn")
    .expect("a page");
    let (w, h) = page.frame.buffer().dimensions();
    assert_eq!((w, h), (400, 300));
    let c = page.frame.buffer().get_pixel(w / 2, h / 2).0;
    assert_eq!([c[2], c[1], c[0]], [153, 0, 204], "page 2's centre");
    assert!(page
        .links
        .iter()
        .all(|l| l.target != LinkTarget::Unresolved));
    let broken = run(worker.run(None, InfoJob(std::sync::Arc::new(b"broken".to_vec()))))
        .expect("answered")
        .expect("answered by the child");
    assert_eq!(broken, Err("Invalid PDF structure.".into()));
    assert_eq!(worker.outcomes(), [Outcome::Drawn; 3]);
}

/// A PDF that crashes or hangs its child fails that document alone: the
/// child is killed at the deadline or dies by itself, and the next
/// document still draws.
#[test]
fn a_crashing_or_hanging_pdf_fails_alone() {
    use explorer_gpui::model::pdf_raster::{InfoJob, PageJob};
    let scratch = tempfile::tempdir().unwrap();
    // Real time: the hang is killed by a wall-clock deadline, but the panic
    // and the fine document must each start a child and answer inside one,
    // which a loaded machine missed at 600 ms (FLAKE-6). Sized as FLAKE-3's:
    // the outcomes below still tell a crash from a timeout.
    let worker = worker(scratch.path(), Duration::from_secs(3));
    let panics = run(worker.run(None, InfoJob(faulty_pdf("te-fault:panic").into())));
    assert!(panics.expect("answered").is_err());
    let hangs = run(worker.run(
        None,
        PageJob {
            bytes: faulty_pdf("te-fault:hang").into(),
            index: 0,
            scale: 1.0,
            inks: None,
        },
    ));
    assert!(hangs.expect("answered").is_err());
    assert_eq!(worker.outcomes(), [Outcome::Failed, Outcome::TimedOut]);
    let fine = run(worker.run(None, InfoJob(LANDMARKS.to_vec().into())));
    assert!(fine.expect("answered").expect("read").is_ok());
}

/// A page nobody waits for any more (the viewer moved to another page or
/// file and dropped its job) has its child killed at once.
#[test]
fn a_dropped_page_job_kills_its_child() {
    use explorer_gpui::model::pdf_raster::PageJob;
    let scratch = tempfile::tempdir().unwrap();
    let worker = worker(scratch.path(), LONG);
    let job = worker.run(
        Some("doc".into()),
        PageJob {
            bytes: faulty_pdf("te-fault:hang").into(),
            index: 0,
            scale: 1.0,
            inks: None,
        },
    );
    let job = std::thread::spawn(move || {
        // Polled once, so the job is queued, then dropped.
        let mut job = Box::pin(job);
        let waker = futures::task::noop_waker();
        let _ = job
            .as_mut()
            .poll(&mut std::task::Context::from_waker(&waker));
        job
    })
    .join()
    .unwrap();
    until("the child to start", || worker.child().is_some());
    let pid = worker.child().unwrap();
    let started = Instant::now();
    drop(job);
    until("the worker to settle", || worker.is_idle());
    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(gone(pid));
    assert_eq!(worker.outcomes(), [Outcome::Superseded]);
}

/// A document's formulas are typeset in the helper; a formula KaTeX
/// rejects is its own error, the others still draw.
#[test]
fn markdown_math_is_typeset_in_the_helper() {
    use explorer_gpui::model::math_raster::{Formula, MathJob, Request};
    let scratch = tempfile::tempdir().unwrap();
    let worker = worker(scratch.path(), LONG);
    let request = Request {
        px_per_em: 16.0,
        color: [20, 20, 20, 255],
        formulas: [
            (r"e^{i\pi} + 1 = 0", false),
            (r"\frac{", false),
            (r"\int_0^1 x^2\,dx", true),
        ]
        .map(|(tex, display)| Formula {
            tex: tex.into(),
            display,
        })
        .to_vec(),
    };
    let answers = run(worker.run(None, MathJob(request.into())))
        .expect("answered")
        .expect("typeset");
    assert_eq!(answers.len(), 3);
    assert!(answers[0].is_ok() && answers[1].is_err() && answers[2].is_ok());
    let crash = Request {
        px_per_em: 16.0,
        color: [0, 0, 0, 255],
        formulas: vec![Formula {
            tex: r"x \text{te-fault:panic}".into(),
            display: false,
        }],
    };
    assert!(run(worker.run(None, MathJob(crash.into())))
        .expect("answered")
        .is_err());
}

/// Documents (PDF pages, math) and pictures (SVG) have their own lanes: a
/// PDF page that hangs never holds up an SVG preview, in any window.
#[test]
fn a_hung_pdf_page_never_holds_up_an_svg() {
    use explorer_gpui::model::pdf_raster::PageJob;
    let scratch = tempfile::tempdir().unwrap();
    let worker = worker(scratch.path(), LONG);
    let job = worker.run(
        Some("doc".into()),
        PageJob {
            bytes: faulty_pdf("te-fault:hang").into(),
            index: 0,
            scale: 1.0,
            inks: None,
        },
    );
    // Polled once, so it is queued; held, so it keeps running.
    let mut job = Box::pin(job);
    let waker = futures::task::noop_waker();
    let _ = job
        .as_mut()
        .poll(&mut std::task::Context::from_waker(&waker));
    until("the page's child to start", || worker.child().is_some());
    let pid = worker.child().unwrap();
    // A busy machine can take many seconds to draw it. In the page's lane it
    // would wait for the page to be killed, which the last check rules out.
    let drawn = answer(worker.render(None, svg("")), LONG);
    assert!(
        drawn
            .expect("the SVG is answered while the page hangs")
            .is_ok(),
        "drawn"
    );
    assert!(!gone(pid), "the page still hangs in its own lane");
    drop(job);
    until("the worker to settle", || worker.is_idle());
    assert!(gone(pid), "the dropped page's child is killed");
}
