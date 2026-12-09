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
//! profile (its PID is written in the lock file), and the lock dies with
//! its process, so a crashed owner never blocks the next launch.
//!
//! A hand-off counts only when the owner answers `ok`, which it does once
//! its main thread has taken the request ([`Delivery::accept`]). The kernel
//! queues a connection whether or not anyone reads it, so a connection
//! alone proves nothing: an owner that is quitting (it stops serving and
//! unlinks its socket, [`Serving::stop`], but holds the lock until it
//! exits) or whose main thread is stuck never answers. A launch that gets
//! no answer, or no connection, tries again until its patience runs out,
//! so it takes over from an owner that exits meanwhile instead of running
//! beside it on the same profile ([`Claim::Unanswered`] when the owner
//! never answers nor exits).
//!
//! The listener reads one connection at a time, so a request can wait in
//! the kernel's queue past its sender's patience, and the sender retries.
//! Two rules keep one launch from opening twice: every attempt of one
//! launch carries the same id, and the owner answers a retry of an id it
//! already took without opening it again; and the main thread takes a
//! request only while its sender is still connected, so a launch that gave
//! up (and exited with an error) never opens late. Linux only, like the
//! Tauri shell's routing.

use std::collections::VecDeque;
use std::fs::File;
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
use std::os::unix::io::AsRawFd as _;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::domain::launch_routing::LaunchRequest;

/// How long a second launch keeps trying to hand over or take the profile.
pub const PATIENCE: Duration = Duration::from_secs(10);
/// The longest request line read from a connection.
const MAX_REQUEST_BYTES: u64 = 16 * 1024;
/// The longest launch id accepted.
const MAX_ID_BYTES: usize = 64;
/// How many taken launch ids the owner remembers to answer their retries.
const REMEMBERED_IDS: usize = 64;
const ANSWER: &[u8] = b"ok\n";

/// The waits of a hand-off.
#[derive(Debug, Clone, Copy)]
pub struct Timing {
    /// How long a launch keeps trying to hand over or take the profile.
    pub patience: Duration,
    /// How long one attempt waits for the answer (longer than
    /// `accept_wait`, so an owner that accepted late is still heard).
    pub answer_wait: Duration,
    /// How long the owner's listener waits for its main thread to take a
    /// request before dropping the connection unanswered.
    pub accept_wait: Duration,
}

impl Timing {
    pub const DEFAULT: Timing = Timing {
        patience: PATIENCE,
        answer_wait: Duration::from_secs(5),
        accept_wait: Duration::from_secs(4),
    };
}

/// The outcome of [`claim`].
pub enum Claim {
    /// This process owns the profile; serve handed-over launches.
    Owner(Owner),
    /// The running owner took this launch; exit.
    Forwarded,
    /// The owner holds the profile but neither took the launch nor exited
    /// within the patience (its main thread is stuck): do not start a
    /// second process on the same profile. `owner` is its PID, when the
    /// lock file names one.
    Unanswered { owner: Option<u32> },
}

/// What the user is told when [`Claim::Unanswered`] ends a launch: which
/// process holds the profile and how to clear it.
pub fn unanswered_message(owner: Option<u32>, waited: Duration) -> String {
    let secs = waited.as_secs();
    match owner {
        Some(pid) => format!(
            "another Explorer process (PID {pid}) holds this profile but did not take this launch within {secs}s; it may be stuck. Close it (kill {pid}, or kill -9 {pid} if it does not exit) and launch again"
        ),
        None => format!(
            "another Explorer process holds this profile but did not take this launch within {secs}s; it may be stuck. Close it and launch again"
        ),
    }
}

/// The profile's lock and listening socket, before it serves.
pub struct Owner {
    listener: UnixListener,
    socket: PathBuf,
    lock: File,
}

/// One attempt to hand a launch over, as sent on the socket: the request
/// and the launch's id, the same for every attempt of one launch.
#[derive(Serialize, Deserialize)]
struct Envelope {
    id: String,
    #[serde(flatten)]
    request: LaunchRequest,
}

/// A request handed over by another launch, waiting for the main thread.
pub struct Delivery {
    pub request: LaunchRequest,
    id: String,
    /// The connection it came on, to see whether its sender still waits.
    peer: UnixStream,
    answer: Arc<Mutex<Answer>>,
    decided: mpsc::Sender<()>,
    taken: Arc<Mutex<TakenIds>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Answer {
    Pending,
    Accepted,
    /// The listener stopped waiting, or the sender hung up; the request
    /// must not be opened (the sender retries, or has given up).
    Abandoned,
}

/// The ids of launches the owner took, newest last, bounded.
#[derive(Default)]
struct TakenIds(VecDeque<String>);

impl TakenIds {
    fn contains(&self, id: &str) -> bool {
        self.0.iter().any(|taken| taken == id)
    }

    fn remember(&mut self, id: String) {
        if self.0.len() == REMEMBERED_IDS {
            self.0.pop_front();
        }
        self.0.push_back(id);
    }
}

impl Delivery {
    /// Takes the request: the sender is answered and exits. `false` when
    /// the listener already gave up on it or the sender hung up (it
    /// retries, or gave up and exited), in which case the request must
    /// not be opened.
    pub fn accept(self) -> bool {
        let mut answer = self.answer.lock().unwrap_or_else(|e| e.into_inner());
        if *answer != Answer::Pending {
            return false;
        }
        if hung_up(&self.peer) {
            *answer = Answer::Abandoned;
            let _ = self.decided.send(());
            return false;
        }
        *answer = Answer::Accepted;
        self.taken
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remember(self.id);
        let _ = self.decided.send(());
        true
    }
}

/// Whether the other end of `stream` has closed it. The sender writes one
/// line and then only waits for the answer, so anything readable now is
/// its hang-up.
fn hung_up(stream: &UnixStream) -> bool {
    let mut poll = libc::pollfd {
        fd: stream.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: one valid `pollfd` for a descriptor `stream` keeps open;
    // a zero timeout never blocks.
    let ready = unsafe { libc::poll(&mut poll, 1, 0) };
    if ready < 0 {
        return true;
    }
    if poll.revents & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL) != 0 {
        return true;
    }
    if poll.revents & libc::POLLIN == 0 {
        return false;
    }
    let mut byte = [0u8; 1];
    // SAFETY: peeks at most one byte into a local buffer, without blocking.
    let n = unsafe {
        libc::recv(
            stream.as_raw_fd(),
            byte.as_mut_ptr().cast(),
            1,
            libc::MSG_PEEK | libc::MSG_DONTWAIT,
        )
    };
    n == 0 || (n < 0 && std::io::Error::last_os_error().kind() != std::io::ErrorKind::WouldBlock)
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

/// A fresh launch id: 128 random bits from the standard library's
/// randomly keyed hasher, with this process's id and the time mixed in.
fn launch_id() -> String {
    use std::hash::{BuildHasher as _, Hasher as _};
    let half = |salt: u64| {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u64(salt);
        h.write_u32(std::process::id());
        h.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos()),
        );
        h.finish()
    };
    format!("{:016x}{:016x}", half(1), half(2))
}

/// Takes the profile, or hands `request` to the process that has it,
/// trying for [`PATIENCE`]. An error means the lock itself is unusable
/// (no runtime dir to write in): run alone.
pub fn claim(
    runtime_dir: &Path,
    profile: &Path,
    request: &LaunchRequest,
) -> std::io::Result<Claim> {
    claim_with(runtime_dir, profile, request, Timing::DEFAULT)
}

/// [`claim`] with its waits. Every attempt of this launch carries one id.
pub fn claim_with(
    runtime_dir: &Path,
    profile: &Path,
    request: &LaunchRequest,
    timing: Timing,
) -> std::io::Result<Claim> {
    let (lock_path, socket) = paths(runtime_dir, profile);
    let mut lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(&lock_path)?;
    let envelope = Envelope {
        id: launch_id(),
        request: request.clone(),
    };
    let deadline = Instant::now() + timing.patience;
    loop {
        if try_lock(&lock)? {
            // Name this process as the owner, for a launch it fails to
            // answer (`unanswered_message`).
            lock.set_len(0)?;
            writeln!(lock, "{}", std::process::id())?;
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
        // deadline, so the owner decides before this launch moves on.
        if forward(&socket, &envelope, timing.answer_wait) {
            return Ok(Claim::Forwarded);
        }
        if Instant::now() >= deadline {
            return Ok(Claim::Unanswered {
                owner: owner_pid(&lock_path),
            });
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// The PID the profile's owner wrote in its lock file.
fn owner_pid(lock_path: &Path) -> Option<u32> {
    std::fs::read_to_string(lock_path).ok()?.trim().parse().ok()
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

/// Sends one attempt to the owner listening on `socket`; `true` only when
/// the owner answers that it took it.
fn forward(socket: &Path, envelope: &Envelope, wait: Duration) -> bool {
    let Ok(stream) = UnixStream::connect(socket) else {
        return false;
    };
    forward_on(stream, envelope, wait)
}

/// [`forward`] on a connected `stream`. Every way out hangs up.
fn forward_on(stream: UnixStream, envelope: &Envelope, wait: Duration) -> bool {
    let attempt = Attempt(stream);
    let mut stream = &attempt.0;
    let wait = wait.max(Duration::from_millis(1));
    let sent = (|| {
        stream.set_write_timeout(Some(wait))?;
        stream.set_read_timeout(Some(wait))?;
        let mut line = serde_json::to_vec(envelope).map_err(std::io::Error::other)?;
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

/// One attempt's connection. Dropped, it hangs up so the owner sees the
/// attempt end: shut down, not only closed, since a child another thread
/// forks holds a copy of the descriptor until it execs, and a closed copy
/// alone is no hang-up while one lives.
struct Attempt(UnixStream);

impl Drop for Attempt {
    fn drop(&mut self) {
        let _ = self.0.shutdown(std::net::Shutdown::Both);
    }
}

impl Owner {
    /// The socket second launches connect to.
    pub fn socket(&self) -> &Path {
        &self.socket
    }

    /// Serves handed-over launches on a thread of its own, passing each
    /// valid request to `deliver` (which hands it to the main thread). The
    /// sender is answered only if the request is
    /// [accepted](Delivery::accept) within the accept wait, or is a retry
    /// of one already taken. A request that does not parse, is too long or
    /// carries a NUL is dropped unanswered.
    pub fn serve(self, deliver: impl Fn(Delivery) + Send + 'static) -> Serving {
        self.serve_with(Timing::DEFAULT.accept_wait, deliver)
    }

    fn serve_with(
        self,
        accept_wait: Duration,
        deliver: impl Fn(Delivery) + Send + 'static,
    ) -> Serving {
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
            .spawn(move || listen(&listener, &stopped, accept_wait, deliver));
        if let Err(e) = spawned {
            log::warn!("single-instance listener did not start: {e}");
        }
        serving
    }
}

fn listen(
    listener: &UnixListener,
    stopped: &AtomicBool,
    accept_wait: Duration,
    deliver: impl Fn(Delivery),
) {
    let taken = Arc::new(Mutex::new(TakenIds::default()));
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
        let Some((envelope, mut stream)) = read_request(stream) else {
            continue;
        };
        let retry_of_taken = taken
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(&envelope.id);
        if retry_of_taken {
            // Opened already; its sender missed the answer and retried.
            let _ = stream.write_all(ANSWER);
            continue;
        }
        let Ok(peer) = stream.try_clone() else {
            continue;
        };
        let answer = Arc::new(Mutex::new(Answer::Pending));
        let (decided, decision) = mpsc::channel();
        deliver(Delivery {
            request: envelope.request,
            id: envelope.id,
            peer,
            answer: answer.clone(),
            decided,
            taken: taken.clone(),
        });
        // Wakes on a decision, a dropped delivery (refused) or the wait.
        let _ = decision.recv_timeout(accept_wait);
        let took = {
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

fn read_request(stream: UnixStream) -> Option<(Envelope, UnixStream)> {
    const READ_WAIT: Duration = Duration::from_secs(2);
    stream.set_read_timeout(Some(READ_WAIT)).ok()?;
    stream.set_write_timeout(Some(READ_WAIT)).ok()?;
    let reply = stream.try_clone().ok()?;
    let mut line = String::new();
    BufReader::new(stream.take(MAX_REQUEST_BYTES))
        .read_line(&mut line)
        .ok()?;
    let envelope = serde_json::from_str::<Envelope>(line.trim_end())
        .ok()
        .filter(|e| e.request.is_valid() && !e.id.is_empty() && e.id.len() <= MAX_ID_BYTES)?;
    Some((envelope, reply))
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
    use std::os::fd::FromRawFd as _;

    /// Short waits: an answer within 500ms, an accept within 400ms.
    const FAST: Timing = Timing {
        patience: Duration::from_millis(1500),
        answer_wait: Duration::from_millis(500),
        accept_wait: Duration::from_millis(400),
    };

    fn patient(patience: Duration) -> Timing {
        Timing { patience, ..FAST }
    }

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

    fn launch(rt: &Path, profile: &Path, path: &str, timing: Timing) -> Claim {
        claim_with(rt, profile, &request(path, false), timing).unwrap()
    }

    fn own(rt: &Path, profile: &Path) -> Owner {
        match launch(rt, profile, "/a", FAST) {
            Claim::Owner(owner) => owner,
            _ => panic!("the first launch owns the profile"),
        }
    }

    /// An owner whose main thread is stuck for `stall` after it starts
    /// serving, then takes every request in the order they came.
    fn serve_stalled(owner: Owner, stall: Duration) -> (Serving, mpsc::Receiver<LaunchRequest>) {
        let (tx, rx) = mpsc::channel();
        let (queue_tx, queue) = mpsc::channel::<Delivery>();
        std::thread::spawn(move || {
            std::thread::sleep(stall);
            for d in queue {
                let request = d.request.clone();
                if d.accept() {
                    let _ = tx.send(request);
                }
            }
        });
        let serving = owner.serve_with(FAST.accept_wait, move |d| {
            let _ = queue_tx.send(d);
        });
        (serving, rx)
    }

    /// An owner whose main thread takes every request at once.
    fn serve_all(owner: Owner) -> (Serving, mpsc::Receiver<LaunchRequest>) {
        let (tx, rx) = mpsc::channel();
        let serving = owner.serve_with(FAST.accept_wait, move |d| {
            let request = d.request.clone();
            if d.accept() {
                tx.send(request).unwrap();
            }
        });
        (serving, rx)
    }

    /// Everything opened until nothing arrives for `quiet`.
    fn opened(rx: &mpsc::Receiver<LaunchRequest>, quiet: Duration) -> Vec<String> {
        std::iter::from_fn(|| rx.recv_timeout(quiet).ok().map(|r| r.path)).collect()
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
            let c = claim_with(rt.path(), profile.path(), &want, FAST).unwrap();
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
            launch(rt.path(), two.path(), "/b", FAST),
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
        assert!(is_forwarded(&launch(rt.path(), profile.path(), "/c", FAST)));
        assert_eq!(opened(&rx, Duration::from_millis(300)), ["/c"]);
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
            br#"{"id":"x","path":"/a\u0000b","newTab":false}"#,
            br#"{"path":"/no-id","newTab":false}"#,
            br#"{"id":"","path":"/empty-id","newTab":false}"#,
            b"\n",
        ] {
            let mut s = UnixStream::connect(&socket).unwrap();
            s.write_all(junk).unwrap();
            s.shutdown(std::net::Shutdown::Write).unwrap();
            let mut answer = Vec::new();
            s.read_to_end(&mut answer).unwrap();
            assert!(answer.is_empty(), "no answer to {junk:?}");
        }
        assert!(is_forwarded(&launch(
            rt.path(),
            profile.path(),
            "/ok",
            FAST
        )));
        assert_eq!(opened(&rx, Duration::from_millis(300)), ["/ok"]);
    }

    /// An owner that holds the profile but never reads its socket (its
    /// main thread is stuck, or it claimed and never served): the kernel
    /// queues the connection, but nobody answers, so the launch is not
    /// counted as handed over, and it names the owner's PID.
    #[test]
    fn a_never_reading_owner_does_not_swallow_the_launch() {
        let rt = runtime();
        let profile = tempfile::tempdir().unwrap();
        let _owner = own(rt.path(), profile.path());
        let start = Instant::now();
        let c = launch(
            rt.path(),
            profile.path(),
            "/b",
            patient(Duration::from_millis(600)),
        );
        let Claim::Unanswered { owner } = c else {
            panic!("never Forwarded nor Owner")
        };
        assert_eq!(owner, Some(std::process::id()), "the lock file names it");
        assert!(start.elapsed() < Duration::from_secs(3));
    }

    /// The message for a stuck owner names it and says how to clear it.
    #[test]
    fn a_stuck_owner_is_named_with_how_to_clear_it() {
        let named = unanswered_message(Some(4242), PATIENCE);
        assert!(named.contains("PID 4242"), "{named}");
        assert!(named.contains("kill 4242"), "{named}");
        assert!(named.contains("10s"), "{named}");
        let unnamed = unanswered_message(None, PATIENCE);
        assert!(unnamed.contains("Close it and launch again"), "{unnamed}");
    }

    /// A main thread that does not take a request in time (it is stuck,
    /// or refuses it while quitting) leaves it unanswered, and a request
    /// the listener gave up on cannot be taken later: the sender's retry
    /// is the one that opens.
    #[test]
    fn only_a_request_the_main_thread_takes_is_answered() {
        let rt = runtime();
        let profile = tempfile::tempdir().unwrap();
        let (held_tx, held_rx) = mpsc::channel();
        let _serving = own(rt.path(), profile.path()).serve_with(FAST.accept_wait, move |d| {
            held_tx.send(d).unwrap();
        });
        let c = launch(
            rt.path(),
            profile.path(),
            "/late",
            patient(Duration::from_millis(300)),
        );
        assert!(matches!(c, Claim::Unanswered { .. }));
        let late = held_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        std::thread::sleep(FAST.accept_wait + Duration::from_millis(200));
        assert!(!late.accept(), "abandoned by the listener");
    }

    /// Review repro (`opened=["/C","/B","/C"]`): the owner's main thread
    /// stalls longer than the waits while two launches arrive. Their
    /// requests queue behind each other, outlive their senders and are
    /// retried; each launch still opens exactly once.
    #[test]
    fn a_stalled_owner_opens_each_launch_once() {
        let rt = runtime();
        let profile = tempfile::tempdir().unwrap();
        let (_serving, rx) =
            serve_stalled(own(rt.path(), profile.path()), Duration::from_millis(1200));
        let launches: Vec<_> = ["/B", "/C"]
            .into_iter()
            .map(|path| {
                let (rt, profile) = (rt.path().to_path_buf(), profile.path().to_path_buf());
                std::thread::spawn(move || {
                    is_forwarded(&launch(
                        &rt,
                        &profile,
                        path,
                        patient(Duration::from_secs(6)),
                    ))
                })
            })
            .collect();
        for l in launches {
            assert!(l.join().unwrap(), "both launches were handed over");
        }
        let mut got = opened(&rx, Duration::from_millis(1500));
        got.sort();
        assert_eq!(got, ["/B", "/C"], "each exactly once");
    }

    /// Review repro (`opened=["/B","/B"]`): the owner has bound its socket
    /// but serves only after a slow start (in the app, `ui::run` serves
    /// after `AppState::new` and plugin start-up). The launch's attempts
    /// queue up meanwhile; it opens once.
    #[test]
    fn a_launch_queued_before_the_owner_serves_opens_once() {
        let rt = runtime();
        let profile = tempfile::tempdir().unwrap();
        let owner = own(rt.path(), profile.path());
        let (rt2, profile2) = (rt.path().to_path_buf(), profile.path().to_path_buf());
        let sender = std::thread::spawn(move || {
            is_forwarded(&launch(
                &rt2,
                &profile2,
                "/B",
                patient(Duration::from_secs(6)),
            ))
        });
        std::thread::sleep(Duration::from_millis(1200));
        let (_serving, rx) = serve_all(owner);
        assert!(sender.join().unwrap(), "handed over once the owner serves");
        assert_eq!(opened(&rx, Duration::from_millis(800)), ["/B"]);
    }

    /// A sender that gives up is seen to hang up even while a forked child
    /// (another thread's ffmpeg, between fork and exec) holds a copy of
    /// its socket.
    #[test]
    fn a_sender_that_gives_up_hangs_up_despite_a_forked_copy() {
        let (sender, owner_side) = UnixStream::pair().unwrap();
        // SAFETY: duplicates a descriptor `sender` keeps open; the copy is
        // owned (and closed) by `forked`.
        let forked = unsafe { std::os::fd::OwnedFd::from_raw_fd(libc::dup(sender.as_raw_fd())) };
        assert!(!hung_up(&owner_side));
        drop(Attempt(sender));
        assert!(hung_up(&owner_side), "seen while the copy lives");
        drop(forked);
    }

    /// An attempt whose write fails (an owner that stopped reading) hangs
    /// up too, even while a forked child holds a copy of its socket.
    #[test]
    fn an_attempt_that_cannot_write_hangs_up_too() {
        let (sender, owner_side) = UnixStream::pair().unwrap();
        // SAFETY: duplicates a descriptor `sender` keeps open; the copy is
        // owned (and closed) by `forked`.
        let forked = unsafe { std::os::fd::OwnedFd::from_raw_fd(libc::dup(sender.as_raw_fd())) };
        let envelope = Envelope {
            id: "big".into(),
            // More than the socket buffers hold: the write times out.
            request: request(&"x".repeat(8 << 20), false),
        };
        assert!(!forward_on(sender, &envelope, Duration::from_millis(50)));
        // What it wrote is not a hang-up; what follows is.
        owner_side.set_nonblocking(true).unwrap();
        let mut sink = [0u8; 64 * 1024];
        while (&owner_side).read(&mut sink).is_ok_and(|n| n > 0) {}
        owner_side.set_nonblocking(false).unwrap();
        assert!(hung_up(&owner_side), "seen while the copy lives");
        drop(forked);
    }

    /// A launch that gave up (exited with an error) while its requests sat
    /// in the queue is never opened when the owner finally reads them.
    #[test]
    fn an_abandoned_request_is_never_opened_late() {
        let rt = runtime();
        let profile = tempfile::tempdir().unwrap();
        let owner = own(rt.path(), profile.path());
        let c = launch(
            rt.path(),
            profile.path(),
            "/gone",
            patient(Duration::from_millis(600)),
        );
        assert!(matches!(c, Claim::Unanswered { .. }));
        let (_serving, rx) = serve_all(owner);
        assert!(
            opened(&rx, Duration::from_millis(800)).is_empty(),
            "its sender is gone"
        );
    }

    /// A retry of a launch the owner already took (its sender missed the
    /// answer) is answered without opening it again.
    #[test]
    fn a_retry_of_a_taken_launch_is_answered_without_reopening() {
        let rt = runtime();
        let profile = tempfile::tempdir().unwrap();
        let owner = own(rt.path(), profile.path());
        let socket = owner.socket().to_path_buf();
        let (_serving, rx) = serve_all(owner);
        let envelope = Envelope {
            id: launch_id(),
            request: request("/once", false),
        };
        for attempt in 0..2 {
            assert!(
                forward(&socket, &envelope, FAST.answer_wait),
                "attempt {attempt} answered"
            );
        }
        assert_eq!(opened(&rx, Duration::from_millis(300)), ["/once"]);
        let other = Envelope {
            id: launch_id(),
            request: request("/once", false),
        };
        assert_ne!(other.id, envelope.id, "every launch has its own id");
        assert!(forward(&socket, &other, FAST.answer_wait));
        assert_eq!(
            opened(&rx, Duration::from_millis(300)),
            ["/once"],
            "a new launch of the same folder opens"
        );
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
        let c = launch(rt.path(), profile.path(), "/b", FAST);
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
        let c = launch(rt.path(), profile.path(), "/b", FAST);
        exit.join().unwrap();
        let Claim::Owner(owner) = c else {
            panic!("the launch owns the profile once the old owner is gone")
        };
        let (_serving, rx) = serve_all(owner);
        assert!(
            is_forwarded(&launch(rt.path(), profile.path(), "/c", FAST)),
            "a third launch hands over to it"
        );
        assert_eq!(opened(&rx, Duration::from_millis(300)), ["/c"]);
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
