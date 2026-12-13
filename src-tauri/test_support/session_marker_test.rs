//! The session marker's real-process contract (#1686). The marker itself is
//! `explorer_platform::session_marker` (#2044); this stays with the app
//! because the helper installs the app's own signal wiring.
use super::*;
use std::path::{Path, PathBuf};
use std::time::Duration;

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// A real process holds the marker and is stopped by a signal (#1686): the
/// OS-level lock and the signal path, not a simulation of either.
#[cfg(unix)]
mod real_process {
    use super::*;
    use std::process::{Child, Command};

    const HELPER: &str = "session_marker::tests::real_process::helper_holds_a_marker";

    fn spawn_helper(log_dir: &Path) -> Child {
        Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", HELPER, "--nocapture"])
            .env("TE_SESSION_MARKER_LOG_DIR", log_dir)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap()
    }

    fn wait_for_marker(sessions: &Path, helper: &mut Child) {
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        loop {
            let armed = std::fs::read_dir(sessions).is_ok_and(|entries| {
                entries
                    .flatten()
                    .any(|entry| name_matches(&entry.path(), MARKER_PREFIX, MARKER_SUFFIX))
            });
            if armed {
                return;
            }
            if std::time::Instant::now() > deadline {
                let _ = helper.kill();
                panic!("helper never armed its marker");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn stop(helper: &mut Child, signo: i32) -> std::process::ExitStatus {
        unsafe { libc::kill(helper.id() as libc::pid_t, signo) };
        helper.wait().unwrap()
    }

    fn review(log_dir: &Path) -> Option<PathBuf> {
        let sessions = Sessions::new(log_dir.join("sessions"));
        review_ended_sessions(
            &Review {
                sessions: &sessions,
                crash_dir: &log_dir.join("crashes"),
                own: None,
                current: &SessionRecord::current(VERSION, now_secs()),
            },
            now_secs(),
            || "os: test".to_owned(),
        )
    }

    #[test]
    fn a_killed_process_is_an_unclean_exit_and_a_terminated_one_is_not() {
        use std::os::unix::process::ExitStatusExt;
        let dir = tempfile::tempdir().unwrap();

        let mut killed = spawn_helper(dir.path());
        wait_for_marker(&dir.path().join("sessions"), &mut killed);
        // Alive: a concurrent launch must leave it alone.
        assert_eq!(review(dir.path()), None);
        assert_eq!(
            stop(&mut killed, libc::SIGKILL).signal(),
            Some(libc::SIGKILL)
        );
        assert!(
            review(dir.path()).is_some(),
            "a SIGKILLed session must be reported"
        );

        for signo in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            let mut stopped = spawn_helper(dir.path());
            wait_for_marker(&dir.path().join("sessions"), &mut stopped);
            let status = stop(&mut stopped, signo);
            assert_eq!(
                status.code(),
                Some(0),
                "signal {signo} did not exit in order"
            );
            assert_eq!(
                review(dir.path()),
                None,
                "signal {signo} reported as unclean"
            );
        }
        assert_eq!(
            std::fs::read_dir(dir.path().join("sessions"))
                .unwrap()
                .count(),
            0
        );
    }

    /// The helper: the app's own wiring (signal handling, then `start`), with
    /// `exit(0)` standing in for the event loop's orderly exit.
    #[test]
    #[ignore]
    fn helper_holds_a_marker() {
        let Some(log_dir) = std::env::var_os("TE_SESSION_MARKER_LOG_DIR") else {
            return;
        };
        explorer_platform::termination_signals::install(|| std::process::exit(0)).unwrap();
        start(PathBuf::from(log_dir), VERSION);
        await_review(Duration::from_secs(10));
        std::thread::sleep(Duration::from_secs(30));
    }
}
