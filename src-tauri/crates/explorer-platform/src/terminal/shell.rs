//! A terminal's shell process, and waiting for it and its output without
//! looking again and again (#2605).

use portable_pty::{Child, ChildKiller, ExitStatus, MasterPty};
use std::sync::{Arc, Condvar, Mutex, PoisonError};

pub(super) type SharedMaster = Arc<Mutex<Box<dyn MasterPty + Send>>>;

/// A running shell. One thread waits for it ([`Shell::wait`]), asleep until it
/// ends, while any other may end it ([`Shell::kill`]).
pub(super) struct Shell {
    killer: Mutex<Box<dyn ChildKiller + Send + Sync>>,
    /// Used for foreground-process-group busy detection too. `None` if
    /// portable-pty couldn't report it.
    pub(super) pid: Option<u32>,
    ended: Mutex<bool>,
    ending: Condvar,
}

impl Shell {
    pub(super) fn of(child: &dyn Child) -> Self {
        Self {
            killer: Mutex::new(child.clone_killer()),
            pid: child.process_id(),
            ended: Mutex::new(false),
            ending: Condvar::new(),
        }
    }

    /// Waits for `child`, this shell, to end, and reaps it.
    pub(super) fn wait(&self, mut child: Box<dyn Child + Send + Sync>) -> Option<ExitStatus> {
        let status = child.wait().ok();
        *self.ended.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.ending.notify_all();
        status
    }

    pub(super) fn kill(&self) -> std::io::Result<()> {
        let kill = || {
            let mut killer = self.killer.lock().unwrap_or_else(PoisonError::into_inner);
            killer.kill()
        };
        #[cfg(unix)]
        {
            let Some(pid) = self.pid else {
                return kill();
            };
            let signal_group = |signal| {
                let result = unsafe { libc::kill(-(pid as i32), signal) };
                if result == 0 {
                    Ok(())
                } else {
                    let error = std::io::Error::last_os_error();
                    if error.raw_os_error() == Some(libc::ESRCH) {
                        Ok(())
                    } else {
                        Err(error)
                    }
                }
            };
            signal_group(libc::SIGHUP)?;
            let ended = self.ended.lock().unwrap_or_else(PoisonError::into_inner);
            let patience = std::time::Duration::from_millis(250);
            drop(
                self.ending
                    .wait_timeout_while(ended, patience, |ended| !*ended),
            );
            signal_group(libc::SIGKILL)
        }
        // portable-pty 0.9 calls it an error when Windows ended the process,
        // and a success when it did not, so its word is worth nothing.
        #[cfg(not(unix))]
        {
            let _ = kill();
            Ok(())
        }
    }

    /// Ends a shell that is not to be used after all.
    pub(super) fn abandon(&self, child: Box<dyn Child + Send + Sync>) {
        std::thread::scope(|scope| {
            scope.spawn(|| self.wait(child));
            let _ = self.kill();
        });
    }
}

/// What woke the reader of a PTY.
#[cfg(unix)]
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Woken {
    /// There is output, or there will be none any more.
    Output,
    /// The terminal's registry entry is gone.
    Closed,
}

/// Sleeps until there is output or, given `open`, its other end is closed.
#[cfg(unix)]
pub(super) fn wait_pty_readable(
    master: &SharedMaster,
    open: Option<&std::io::PipeReader>,
) -> std::io::Result<Woken> {
    use std::os::fd::AsRawFd as _;
    // The reader's Arc keeps this stable master (and its fd) alive. Only the
    // descriptor lookup needs the mutex: holding it during poll would starve
    // status/resize for as long as the shell is quiet.
    let fd = {
        let master = master.lock().unwrap_or_else(|error| error.into_inner());
        master
            .as_raw_fd()
            .ok_or_else(|| std::io::Error::other("PTY master has no file descriptor"))?
    };
    let watch = |fd| libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    // A negative descriptor is passed over.
    let mut fds = [watch(fd), watch(open.map_or(-1, |open| open.as_raw_fd()))];
    loop {
        if unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) } >= 0 {
            return Ok(match fds[0].revents {
                0 => Woken::Closed,
                _ => Woken::Output,
            });
        }
        let error = std::io::Error::last_os_error();
        if error.kind() != std::io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}
