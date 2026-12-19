//! The shell's image job port against the real platform job runner
//! (`e2e-tauri/specs/external-job-timeout.spec.ts`): a Nano Banana job whose
//! CLI outlives the job timeout is reaped, publishes no output, and reports
//! "timed out" through the window's channel. The CLI is a stub script first
//! on `PATH` (never a real `gemini`), the key a placeholder, the profile a
//! private config root. One test per binary: it sets process-wide state.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt as _;
use std::time::{Duration, Instant};

use explorer_gpui::model::ai::Secret;
use explorer_gpui::model::image_jobs::{ImageJobs, ImageKind, ImageRequest, JobEvent, Platform};

#[test]
fn a_timed_out_nano_banana_job_reaps_its_cli_and_publishes_nothing() {
    let base = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(base.path()).unwrap();
    let _profile = explorer_platform::config_paths::ConfigRootOverride::new(root.join("config"));
    std::env::set_var("XDG_CONFIG_HOME", root.join("config"));
    std::env::set_var("XDG_DATA_HOME", root.join("data"));
    std::env::set_var("XDG_CACHE_HOME", root.join("cache"));
    std::env::remove_var("DBUS_SESSION_BUS_ADDRESS");
    std::env::remove_var("GEMINI_API_KEY");
    // The stub CLI records its pid and outlives the job.
    let bin = root.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let pid_file = root.join("gemini.pid");
    let stub = bin.join("gemini");
    std::fs::write(
        &stub,
        format!(
            "#!/bin/sh\necho $$ > '{}'\nexec sleep 30\n",
            pid_file.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = std::env::var("PATH").unwrap_or_default();
    std::env::set_var("PATH", format!("{}:{path}", bin.display()));
    std::env::set_var("TAURI_EXPLORER_E2E_PLUGIN_JOB_TIMEOUT_MS", "400");
    explorer_gpui::model::platform::install();

    let source = root.join("source.png");
    std::fs::write(&source, b"fixture image bytes").unwrap();
    let out = root.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let wire = |p: &std::path::Path| explorer_gpui::domain::wire::to_wire(p);
    let (tx, mut rx) = futures::channel::mpsc::unbounded();
    let id = futures::executor::block_on(Platform.start(
        ImageRequest::NanoBanana {
            source: wire(&source),
            prompt: "Make it daytime".into(),
            output_dir: wire(&out),
            output_filename: "should-not-exist.png".into(),
            model: "nanobanana-pro".into(),
        },
        Secret::new("placeholder-not-a-key".into()),
        tx,
    ))
    .expect("the job starts");

    let deadline = Instant::now() + Duration::from_secs(20);
    let event = loop {
        if let Ok(event) = rx.try_recv() {
            break event;
        }
        assert!(Instant::now() < deadline, "no outcome");
        std::thread::sleep(Duration::from_millis(20));
    };
    match event {
        JobEvent::Failed {
            kind,
            job_id,
            error,
        } => {
            assert_eq!(kind, ImageKind::NanoBanana);
            assert_eq!(job_id, id);
            assert!(error.contains("timed out"), "{error}");
        }
        other => panic!("expected a timeout, got {other:?}"),
    }
    let pid: i32 = std::fs::read_to_string(&pid_file)
        .expect("the stub CLI ran")
        .trim()
        .parse()
        .unwrap();
    // SAFETY: signal 0 only checks that the pid exists.
    let alive = unsafe { libc::kill(pid, 0) } == 0;
    assert!(!alive, "the CLI {pid} was reaped");
    let left: Vec<_> = std::fs::read_dir(&out).unwrap().flatten().collect();
    assert!(left.is_empty(), "no output and no staging file: {left:?}");
}
