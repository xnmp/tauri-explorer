//! Orderly exit on SIGTERM, SIGINT and SIGHUP (RD-NP1): the app's
//! `src-tauri/src/termination_signals.rs` (#1686) on this shell's runtime.
//! Their default action ends the process with no cleanup, which the session
//! marker would report as an unclean exit, although each is a request to
//! stop. On the first one the marker is removed at once and the app is asked
//! to quit; if that has not finished after `GRACE`, or a second signal
//! arrives, the signal's default action ends the process.
//! Retire-when: the app's module moves to explorer-platform (its only Tauri
//! tie is the runtime handle) and this shell calls that one.

use std::time::Duration;
use tokio::signal::unix::{signal, SignalKind};

const GRACE: Duration = Duration::from_secs(5);

fn restore_default_and_raise(signo: i32) -> ! {
    unsafe {
        libc::signal(signo, libc::SIG_DFL);
        libc::raise(signo);
    }
    std::process::exit(128 + signo)
}

/// Listens for the three signals. Registration completes before this
/// returns, so a signal sent afterwards is never handled by the default
/// action. `request_exit` starts the orderly quit.
pub fn install(request_exit: impl Fn() + Send + 'static) -> std::io::Result<()> {
    let mut streams = futures::executor::block_on(super::platform::spawn(async {
        Ok::<_, std::io::Error>([
            (signal(SignalKind::terminate())?, libc::SIGTERM),
            (signal(SignalKind::interrupt())?, libc::SIGINT),
            (signal(SignalKind::hangup())?, libc::SIGHUP),
        ])
    }))?;
    drop(super::platform::spawn(async move {
        let mut requested = false;
        loop {
            let [(term, term_no), (int, int_no), (hup, hup_no)] = &mut streams;
            let signo = tokio::select! {
                _ = term.recv() => *term_no,
                _ = int.recv() => *int_no,
                _ = hup.recv() => *hup_no,
            };
            if requested {
                restore_default_and_raise(signo);
            }
            requested = true;
            log::info!("Exit(signal): {signo}; exiting in an orderly way");
            explorer_platform::session_marker::disarm();
            request_exit();
            let _ = std::thread::Builder::new()
                .name("exit-deadline".into())
                .spawn(move || {
                    std::thread::sleep(GRACE);
                    restore_default_and_raise(signo);
                });
        }
    }));
    Ok(())
}
