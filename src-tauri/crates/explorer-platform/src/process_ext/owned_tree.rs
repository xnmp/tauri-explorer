//! A long-lived child process owned together with everything it starts.
use std::io;
#[cfg(unix)]
use std::os::unix::process::CommandExt;
use std::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command};

/// The child leads its own process group (Unix) or job object (Windows), so a
/// descendant holding its pipes open cannot outlive [`OwnedTree::kill`].
///
/// The child is reaped only by `reap` and `is_reaped`, both of which kill the
/// tree first: an unreaped leader pins the group ID it is signalled by.
pub struct OwnedTree {
    child: Child,
    killed: bool,
    #[cfg(windows)]
    job: super::windows_job::Job,
}

impl OwnedTree {
    /// Spawns `command` without a console window.
    pub fn spawn(command: &mut Command) -> io::Result<Self> {
        #[cfg(unix)]
        {
            let child = command.process_group(0).spawn()?;
            Ok(Self {
                child,
                killed: false,
            })
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            let job = super::windows_job::Job::new()?;
            // NO_WINDOW | SUSPENDED: resumed once inside its job.
            let mut child = command.creation_flags(0x0800_0000 | 0x0000_0004).spawn()?;
            if let Err(error) = job.attach_and_resume(&mut child) {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error);
            }
            Ok(Self {
                child,
                killed: false,
                job,
            })
        }
    }

    /// The pipes `command` asked for; each can be taken once.
    #[allow(clippy::type_complexity)]
    pub fn take_pipes(&mut self) -> (Option<ChildStdin>, Option<ChildStdout>, Option<ChildStderr>) {
        let child = &mut self.child;
        (child.stdin.take(), child.stdout.take(), child.stderr.take())
    }

    /// Kills the child and its descendants. Repeating it does nothing.
    pub fn kill(&mut self) {
        if std::mem::replace(&mut self.killed, true) {
            return;
        }
        #[cfg(unix)]
        // SAFETY: the leader has not been reaped, so its PID is still the
        // group's ID and names no other process.
        unsafe {
            libc::kill(-(self.child.id() as i32), libc::SIGKILL);
        }
        let _ = self.child.kill();
        #[cfg(windows)]
        self.job.terminate();
    }

    /// Kills the tree and waits for the child itself to end.
    pub fn reap(&mut self) {
        self.kill();
        let _ = self.child.wait();
    }

    /// Whether the tree was killed and the child is known to have ended.
    pub fn is_reaped(&mut self) -> bool {
        self.killed && matches!(self.child.try_wait(), Ok(Some(_)))
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::io::Read;
    use std::process::Stdio;
    use std::sync::{mpsc, Arc, Barrier, Mutex};
    use std::time::{Duration, Instant};

    #[test]
    fn a_killed_tree_takes_down_a_descendant_that_outlived_the_child() {
        let root = tempfile::tempdir().unwrap();
        let marker = root.path().join("spawned");
        let mut tree = OwnedTree::spawn(
            Command::new("python3")
                .args(["-c", "import os,subprocess,sys; subprocess.Popen(['sleep','30']); open(sys.argv[1],'w').write('ready'); os._exit(0)"])
                .arg(&marker)
                .stdout(Stdio::piped()),
        )
        .unwrap();
        let mut stdout = tree.take_pipes().1.unwrap();
        let (done, eof) = mpsc::channel();
        std::thread::spawn(move || done.send(stdout.read_to_end(&mut vec![])));
        let deadline = Instant::now() + Duration::from_secs(3);
        while !marker.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(marker.exists());
        assert!(!tree.is_reaped());
        let (tree, barrier) = (Arc::new(Mutex::new(tree)), Arc::new(Barrier::new(2)));
        let workers = [(); 2].map(|()| {
            let (tree, barrier) = (tree.clone(), barrier.clone());
            std::thread::spawn(move || {
                barrier.wait();
                tree.lock().unwrap().reap();
            })
        });
        for worker in workers {
            worker.join().unwrap();
        }
        assert!(tree.lock().unwrap().is_reaped());
        // The child exited by itself, but its descendant held stdout open.
        eof.recv_timeout(Duration::from_secs(3)).unwrap().unwrap();
    }
}
