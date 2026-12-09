//! One running shell per profile (W-R1), as the Tauri shell's
//! single-instance plugin gives it on Linux (`window_launch::routing_plugin`):
//! a second launch hands its folder to the running process, which opens
//! it, and exits. Two processes sharing `gpui-state.json` overwrote each
//! other's bookmarks, recents and session.
//!
//! The Tauri shell names its instance on the session D-Bus after a hash of
//! the profile (the config folder) and hands a launch over as a method call,
//! which gets a reply. This shell has no D-Bus connection, so it uses a
//! lock file and a Unix socket under `$XDG_RUNTIME_DIR` with the same kind
//! of name, and keeps the reply: whoever holds the `flock` owns the
//! profile, and the lock dies with its process, so a crashed owner never
//! blocks the next launch.
//!
//! A hand-off counts only when the owner answers `ok`, which it does once
//! its main thread has taken the request ([`Delivery::accept`]). The kernel
//! queues a connection whether or not anyone reads it, so a connection
//! alone proves nothing: an owner that is quitting (it stops serving and
//! unlinks its socket, [`Serving::stop`], but holds the lock until it
//! exits) or whose main thread is stuck never answers. A launch that gets
//! no answer, or no connection, tries the lock again until its patience
//! runs out, so it takes over from an owner that exits meanwhile instead
//! of running beside it on the same profile ([`Claim::Unanswered`] when
//! the owner never answers nor exits). Linux only, like the Tauri shell's
//! routing.

use std::fs::File;
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
use std::os::unix::io::AsRawFd as _;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use crate::domain::launch_routing::LaunchRequest;

/// How long a second launch keeps trying to hand over or take the profile.
pub const PATIENCE: Duration = Duration::from_secs(10);
/// How long the owner's listener waits for its main thread to take a
/// request before dropping the connection unanswered.
const ACCEPT_WAIT: Duration = Duration::from_secs(4);
/// How long a forwarder waits for the answer (longer than [`ACCEPT_WAIT`],
/// so an owner that accepted late is still heard).
const ANSWER_WAIT: Duration = Duration::from_secs(5);
/// How long the listener waits for a request line on a connection.
const READ_WAIT: Duration = Duration::from_secs(2);
/// The longest request line read from a connection.
const MAX_REQUEST_BYTES: u64 = 16 * 1024;
const ANSWER: &[u8] = b"ok\n";

/// The outcome of [`claim`].
pub enum Claim {
    /// This process owns the profile; serve handed-over launches.
    Owner(Owner),
    /// The running owner took this launch; exit.
    Forwarded,
    /// The owner holds the profile but neither took the launch nor exited
    /// within the patience (its main thread is stuck): do not start a
    /// second process on the same profile.
    Unanswered,
}

/// The profile's lock and listening socket, before it serves.
pub struct Owner {
    listener: UnixListener,
    socket: PathBuf,
    lock: File,
}

/// A request handed over by another launch, waiting for the main thread.
pub struct Delivery {
    pub request: LaunchRequest,
    answer: Arc<Mutex<Answer>>,
    accepted: mpsc::Sender<()>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Answer {
    Pending,
    Accepted,
    /// The listener stopped waiting; the forwarder will try again, so the
    /// request must not be opened as well.
    Abandoned,
}

impl Delivery {
    /// Takes the request: the forwarder is answered and exits. `false`
    /// when the listener already gave up on it (the forwarder will retry),
    /// in which case the request must not be opened.
    pub fn accept(self) -> bool {
        let mut answer = self.answer.lock().unwrap_or_else(|e| e.into_inner());
        if *answer != Answer::Pending {
            return false;
        }
        *answer = Answer::Accepted;
        let _ = self.accepted.send(());
        true
    }
}

/// A serving owner. It keeps the profile's lock until it is dropped (in
/// the app, until the process exits); [`Serving::stop`] stops answering
/// without letting go of the profile.
pub struct Serving {
    lock: Option<File>,
    stopped: Arc<AtomicBool>,
    /// Shared with the listener thread, so the descriptor [`Serving::stop`]
    /// shuts down is never closed (and its number reused) under it.
    listener: Arc<UnixListener>,
    socket: PathBuf,
}

/// The lock and socket paths for `profile` (the config folder) under
/// `runtime_dir`: one name per canonical profile, as the Tauri shell's
/// `profile_dbus_id`.
pub fn paths(runtime_dir: &Path, profile: &Path) -> (PathBuf, PathBuf) {
    let profile = profile
        .canonicalize()
        .unwrap_or_else(|_| profile.to_path_buf());
    let name = format!(
        "tauri-explorer-gpui-{:016x}",
        fnv1a(profile.as_os_str().as_encoded_bytes())
    );
    (
        runtime_dir.join(format!("{name}.lock")),
        runtime_dir.join(format!("{name}.sock")),
    )
}

/// FNV-1a: a stable hash, so every build of the shell agrees on the name.
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// Takes the profile, or hands `request` to the process that has it,
/// trying for [`PATIENCE`]. An error means the lock itself is unusable
/// (no runtime dir to write in): run alone.
pub fn claim(
    runtime_dir: &Path,
    profile: &Path,
    request: &LaunchRequest,
) -> std::io::Result<Claim> {
    claim_within(runtime_dir, profile, request, PATIENCE)
}

/// [`claim`] with its patience.
pub fn claim_within(
    runtime_dir: &Path,
    profile: &Path,
    request: &LaunchRequest,
    patience: Duration,
) -> std::io::Result<Claim> {
    let (lock_path, socket) = paths(runtime_dir, profile);
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(&lock_path)?;
    let deadline = Instant::now() + patience;
    let answer_wait = ANSWER_WAIT.min(patience);
    loop {
        if try_lock(&lock)? {
            // A socket left by a dead or quitting owner (the lock died
            // with it).
            let _ = std::fs::remove_file(&socket);
            let listener = UnixListener::bind(&socket)?;
            std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600))?;
            return Ok(Claim::Owner(Owner {
                listener,
                socket,
                lock,
            }));
        }
        // Every attempt waits the whole answer time, even past the
        // deadline: a forwarder that gave up while the owner could still
        // take its request might retry and be opened twice.
        if forward(&socket, request, answer_wait) {
            return Ok(Claim::Forwarded);
        }
        if Instant::now() >= deadline {
            return Ok(Claim::Unanswered);
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// `flock(LOCK_EX | LOCK_NB)`: `false` while another process holds it.
fn try_lock(lock: &File) -> std::io::Result<bool> {
    // SAFETY: `flock` on a descriptor the caller owns; no memory is shared.
    if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
        return Ok(true);
    }
    let err = std::io::Error::last_os_error();
    if err.raw_os_error() == Some(libc::EWOULDBLOCK) {
        Ok(false)
    } else {
        Err(err)
    }
}

/// Sends `request` to the owner listening on `socket`; `true` only when
/// the owner answers that it took it.
fn forward(socket: &Path, request: &LaunchRequest, wait: Duration) -> bool {
    let Ok(mut stream) = UnixStream::connect(socket) else {
        return false;
    };
    let wait = wait.max(Duration::from_millis(1));
    let sent = (|| {
        stream.set_write_timeout(Some(wait))?;
        stream.set_read_timeout(Some(wait))?;
        let mut line = serde_json::to_vec(request).map_err(std::io::Error::other)?;
        line.push(b'\n');
        stream.write_all(&line)?;
        stream.flush()
    })();
    if sent.is_err() {
        return false;
    }
    let mut answer = Vec::new();
    let _ = BufReader::new(stream.take(ANSWER.len() as u64)).read_until(b'\n', &mut answer);
    answer == ANSWER
}

impl Owner {
    /// The socket second launches connect to.
    pub fn socket(&self) -> &Path {
        &self.socket
    }

    /// Serves handed-over launches on a thread of its own, passing each
    /// valid request to `deliver` (which hands it to the main thread). The
    /// forwarder is answered only if the request is
    /// [accepted](Delivery::accept) within [`ACCEPT_WAIT`]. A request that
    /// does not parse, is too long or carries a NUL is dropped unanswered.
    pub fn serve(self, deliver: impl Fn(Delivery) + Send + 'static) -> Serving {
        let stopped = Arc::new(AtomicBool::new(false));
        let listener = Arc::new(self.listener);
        let serving = Serving {
            lock: Some(self.lock),
            stopped: stopped.clone(),
            listener: listener.clone(),
            socket: self.socket,
        };
        let spawned = std::thread::Builder::new()
            .name("single-instance".into())
            .spawn(move || listen(listener, &stopped, deliver));
        if let Err(e) = spawned {
            log::warn!("single-instance listener did not start: {e}");
        }
        serving
    }
}

fn listen(listener: Arc<UnixListener>, stopped: &AtomicBool, deliver: impl Fn(Delivery)) {
    let mut failures = 0u32;
    loop {
        let accepted = listener.accept();
        if stopped.load(Ordering::SeqCst) {
            return;
        }
        let stream = match accepted {
            Ok((stream, _)) => {
                failures = 0;
                stream
            }
            Err(e) => {
                // EMFILE and the like repeat at once: back off instead of
                // spinning on them.
                failures = failures.saturating_add(1);
                if failures == 1 {
                    log::warn!("single-instance listener: {e}");
                }
                std::thread::sleep(backoff(failures));
                continue;
            }
        };
        let Some((request, mut stream)) = read_request(stream) else {
            continue;
        };
        let answer = Arc::new(Mutex::new(Answer::Pending));
        let (accepted, taken) = mpsc::channel();
        deliver(Delivery {
            request,
            answer: answer.clone(),
            accepted,
        });
        let took = taken.recv_timeout(ACCEPT_WAIT).is_ok() || {
            let mut answer = answer.lock().unwrap_or_else(|e| e.into_inner());
            if *answer == Answer::Pending {
                *answer = Answer::Abandoned;
            }
            *answer == Answer::Accepted
        };
        if took {
            let _ = stream.write_all(ANSWER);
        }
    }
}

/// The pause after the `failures`th failed `accept` in a row: 20ms
/// doubling to 1.28s, so a persistent error costs a few wakeups a second.
fn backoff(failures: u32) -> Duration {
    Duration::from_millis(10u64 << failures.clamp(1, 7))
}

fn read_request(stream: UnixStream) -> Option<(LaunchRequest, UnixStream)> {
    stream.set_read_timeout(Some(READ_WAIT)).ok()?;
    stream.set_write_timeout(Some(READ_WAIT)).ok()?;
    let reply = stream.try_clone().ok()?;
    let mut line = String::new();
    BufReader::new(stream.take(MAX_REQUEST_BYTES))
        .read_line(&mut line)
        .ok()?;
    let request = serde_json::from_str::<LaunchRequest>(line.trim_end())
        .ok()
        .filter(LaunchRequest::is_valid)?;
    Some((request, reply))
}

impl Serving {
    /// Stops answering (the app is quitting): the socket goes, so later
    /// launches cannot connect, and connections already queued are dropped
    /// unanswered. The profile stays locked until this is dropped or the
    /// process exits, so they wait for it and then take over.
    pub fn stop(&self) {
        if self.stopped.swap(true, Ordering::SeqCst) {
            return;
        }
        let _ = std::fs::remove_file(&self.socket);
        // SAFETY: shuts down a listening descriptor this value keeps open
        // (the listener thread's blocked `accept` returns an error).
        unsafe {
            libc::shutdown(self.listener.as_raw_fd(), libc::SHUT_RDWR);
        }
    }
}

impl Drop for Serving {
    fn drop(&mut self) {
        self.stop();
        drop(self.lock.take());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHORT: Duration = Duration::from_millis(1500);

    fn request(path: &str, new_tab: bool) -> LaunchRequest {
        LaunchRequest {
            path: path.into(),
            new_tab,
        }
    }

    fn runtime() -> tempfile::TempDir {
        tempfile::Builder::new()
            .prefix("rt")
            .tempdir_in("/tmp")
            .unwrap()
    }

    fn own(rt: &Path, profile: &Path) -> Owner {
        match claim_within(rt, profile, &request("/a", false), SHORT).unwrap() {
            Claim::Owner(owner) => owner,
            _ => panic!("the first launch owns the profile"),
        }
    }

    /// An owner whose main thread takes every request.
    fn serve_all(owner: Owner) -> (Serving, mpsc::Receiver<LaunchRequest>) {
        let (tx, rx) = mpsc::channel();
        let serving = owner.serve(move |d| {
            let request = d.request.clone();
            if d.accept() {
                tx.send(request).unwrap();
            }
        });
        (serving, rx)
    }

    fn is_forwarded(c: &Claim) -> bool {
        matches!(c, Claim::Forwarded)
    }

    /// W-R1: the first launch owns the profile; a second one of the same
    /// profile hands its folder over and is told to exit; the owner gets
    /// the request, `--new-tab` included.
    #[test]
    fn a_second_launch_hands_its_folder_to_the_first() {
        let rt = runtime();
        let profile = tempfile::tempdir().unwrap();
        let (_serving, rx) = serve_all(own(rt.path(), profile.path()));
        for want in [request("/home/u/src", false), request("/home/u/docs", true)] {
            let c = claim_within(rt.path(), profile.path(), &want, SHORT).unwrap();
            assert!(is_forwarded(&c));
            assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), want);
        }
    }

    #[test]
    fn another_profile_runs_its_own_instance() {
        let rt = runtime();
        let (one, two) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let _first = own(rt.path(), one.path());
        assert!(matches!(
            claim_within(rt.path(), two.path(), &request("/b", false), SHORT).unwrap(),
            Claim::Owner(_)
        ));
    }

    /// The lock dies with its owner: the next launch owns the profile even
    /// though the old socket file is still there.
    #[test]
    fn a_dead_owner_never_blocks_the_next_launch() {
        let rt = runtime();
        let profile = tempfile::tempdir().unwrap();
        let owner = own(rt.path(), profile.path());
        let socket = owner.socket().to_path_buf();
        drop(owner);
        assert!(socket.exists(), "a stale socket file stays behind");
        let (_serving, rx) = serve_all(own(rt.path(), profile.path()));
        let want = request("/c", false);
        let c = claim_within(rt.path(), profile.path(), &want, SHORT).unwrap();
        assert!(is_forwarded(&c));
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), want);
    }

    /// Garbage on the socket is dropped unanswered and the owner keeps
    /// serving.
    #[test]
    fn malformed_requests_are_dropped() {
        let rt = runtime();
        let profile = tempfile::tempdir().unwrap();
        let owner = own(rt.path(), profile.path());
        let socket = owner.socket().to_path_buf();
        let (_serving, rx) = serve_all(owner);
        for junk in [
            &b"not json\n"[..],
            br#"{"path":"/a\u0000b","newTab":false}"#,
            b"\n",
        ] {
            let mut s = UnixStream::connect(&socket).unwrap();
            s.write_all(junk).unwrap();
            s.shutdown(std::net::Shutdown::Write).unwrap();
            let mut answer = Vec::new();
            s.read_to_end(&mut answer).unwrap();
            assert!(answer.is_empty(), "no answer to {junk:?}");
        }
        let good = request("/ok", false);
        let c = claim_within(rt.path(), profile.path(), &good, SHORT).unwrap();
        assert!(is_forwarded(&c));
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), good);
        assert!(rx.try_recv().is_err(), "nothing else arrived");
    }

    /// An owner that holds the profile but never reads its socket (its
    /// main thread is stuck, or it claimed and never served): the kernel
    /// queues the connection, but nobody answers, so the launch is not
    /// counted as handed over.
    #[test]
    fn a_never_reading_owner_does_not_swallow_the_launch() {
        let rt = runtime();
        let profile = tempfile::tempdir().unwrap();
        let _owner = own(rt.path(), profile.path());
        let start = Instant::now();
        let c = claim_within(
            rt.path(),
            profile.path(),
            &request("/b", false),
            Duration::from_millis(600),
        )
        .unwrap();
        assert!(matches!(c, Claim::Unanswered), "never Forwarded nor Owner");
        assert!(start.elapsed() < Duration::from_secs(3));
    }

    /// A main thread that does not take a request in time (it is stuck,
    /// or refuses it while quitting) leaves it unanswered, and a request
    /// the listener gave up on cannot be taken later: the forwarder's
    /// retry is the one that opens.
    #[test]
    fn only_a_request_the_main_thread_takes_is_answered() {
        let rt = runtime();
        let profile = tempfile::tempdir().unwrap();
        let (held_tx, held_rx) = mpsc::channel();
        let _serving = own(rt.path(), profile.path()).serve(move |d| {
            held_tx.send(d).unwrap();
        });
        let c = claim_within(
            rt.path(),
            profile.path(),
            &request("/late", false),
            Duration::from_millis(300),
        )
        .unwrap();
        assert!(matches!(c, Claim::Unanswered));
        let late = held_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        std::thread::sleep(ACCEPT_WAIT + Duration::from_millis(200));
        assert!(!late.accept(), "abandoned by the listener");
    }

    /// A quitting owner stops serving and unlinks its socket but holds the
    /// lock until it exits: a launch meanwhile is not swallowed; it waits
    /// and owns the profile once the old process is gone.
    #[test]
    fn a_launch_during_the_owners_quit_takes_over_when_it_exits() {
        let rt = runtime();
        let profile = tempfile::tempdir().unwrap();
        let (serving, rx) = serve_all(own(rt.path(), profile.path()));
        serving.stop();
        let exit = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            drop(serving);
        });
        let c = claim_within(rt.path(), profile.path(), &request("/b", false), SHORT).unwrap();
        exit.join().unwrap();
        assert!(matches!(c, Claim::Owner(_)), "took over after the exit");
        assert!(rx.try_recv().is_err(), "the quitting owner opened nothing");
    }

    /// The owner exits between this launch's failed lock and its connect
    /// (the lock is held, nothing listens): the launch tries the lock
    /// again and owns the profile, instead of running beside the next one.
    #[test]
    fn an_owner_exiting_mid_claim_hands_the_profile_over() {
        let rt = runtime();
        let profile = tempfile::tempdir().unwrap();
        let (lock_path, socket) = paths(rt.path(), profile.path());
        let held = File::create(&lock_path).unwrap();
        assert!(try_lock(&held).unwrap());
        assert!(!socket.exists());
        let exit = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            drop(held);
        });
        let c = claim_within(rt.path(), profile.path(), &request("/b", false), SHORT).unwrap();
        exit.join().unwrap();
        let Claim::Owner(owner) = c else {
            panic!("the launch owns the profile once the old owner is gone")
        };
        let (_serving, rx) = serve_all(owner);
        let next = request("/c", false);
        let c = claim_within(rt.path(), profile.path(), &next, SHORT).unwrap();
        assert!(is_forwarded(&c), "a third launch hands over to it");
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), next);
    }

    /// `accept` failing over and over (EMFILE) must not spin a core: the
    /// pause grows with each failure in a row and stays bounded.
    #[test]
    fn a_failing_accept_backs_off() {
        let pauses: Vec<Duration> = (1..=20).map(backoff).collect();
        assert!(pauses[0] >= Duration::from_millis(20));
        assert!(pauses.windows(2).all(|w| w[1] >= w[0]));
        assert_eq!(pauses[19], Duration::from_millis(1280));
        let wakeups_in_ten_seconds = {
            let mut t = Duration::ZERO;
            (1..)
                .take_while(|&n| {
                    t += backoff(n);
                    t < Duration::from_secs(10)
                })
                .count()
        };
        assert!(wakeups_in_ten_seconds < 20, "{wakeups_in_ten_seconds}");
    }
}
