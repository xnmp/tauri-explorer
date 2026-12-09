//! One running shell per profile (W-R1), as the Tauri shell's
//! single-instance plugin gives it on Linux (`window_launch::routing_plugin`):
//! a second launch hands its folder to the running process, which opens
//! it, and exits. Two processes sharing `gpui-state.json` overwrote each
//! other's bookmarks, recents and session.
//!
//! The Tauri shell names its instance on the session D-Bus after a hash of
//! the profile (the config folder). This shell has no D-Bus connection, so
//! it uses a lock file and a Unix socket under `$XDG_RUNTIME_DIR` with the
//! same kind of name: whoever holds the `flock` owns the socket, and the
//! lock dies with its process, so a crashed owner never blocks the next
//! launch. Linux only, like the Tauri shell's routing; without a runtime
//! dir, or when the owner does not answer, the process simply runs on its
//! own (`Claim::Alone`), as the Tauri shell does when routing fails.

use std::fs::File;
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
use std::os::unix::io::AsRawFd as _;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::domain::launch_routing::LaunchRequest;

/// How long a second launch keeps trying to reach the owner, which may
/// hold the lock but not yet listen.
const CONNECT_PATIENCE: Duration = Duration::from_secs(2);
/// The longest request line read from a connection.
const MAX_REQUEST_BYTES: u64 = 16 * 1024;

/// The outcome of [`claim`].
pub enum Claim {
    /// This process owns the profile; serve handed-over launches.
    Owner(Owner),
    /// The running owner took this launch; exit.
    Forwarded,
}

/// The profile's lock and listening socket, for this process's lifetime.
pub struct Owner {
    listener: UnixListener,
    socket: PathBuf,
    _lock: File,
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

/// Takes the profile, or hands `request` to the process that has it.
/// An error means neither worked: run alone.
pub fn claim(
    runtime_dir: &Path,
    profile: &Path,
    request: &LaunchRequest,
) -> std::io::Result<Claim> {
    let (lock_path, socket) = paths(runtime_dir, profile);
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(&lock_path)?;
    // SAFETY: `flock` on a descriptor this function owns; no memory is shared.
    let locked = unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0;
    if locked {
        // A socket left by a dead owner (the lock died with it).
        let _ = std::fs::remove_file(&socket);
        let listener = UnixListener::bind(&socket)?;
        std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600))?;
        return Ok(Claim::Owner(Owner {
            listener,
            socket,
            _lock: lock,
        }));
    }
    let err = std::io::Error::last_os_error();
    if err.raw_os_error() != Some(libc::EWOULDBLOCK) {
        return Err(err);
    }
    forward(&socket, request)?;
    Ok(Claim::Forwarded)
}

/// Sends `request` to the owner listening on `socket`.
fn forward(socket: &Path, request: &LaunchRequest) -> std::io::Result<()> {
    let start = Instant::now();
    let mut stream = loop {
        match UnixStream::connect(socket) {
            Ok(stream) => break stream,
            Err(e) if start.elapsed() >= CONNECT_PATIENCE => return Err(e),
            Err(_) => std::thread::sleep(Duration::from_millis(25)),
        }
    };
    stream.set_write_timeout(Some(CONNECT_PATIENCE))?;
    let mut line = serde_json::to_vec(request).map_err(std::io::Error::other)?;
    line.push(b'\n');
    stream.write_all(&line)?;
    stream.flush()
}

impl Owner {
    /// The socket second launches connect to.
    pub fn socket(&self) -> &Path {
        &self.socket
    }

    /// Serves handed-over launches on a thread of its own for the life of
    /// the process, passing each valid request to `deliver`. A request that
    /// does not parse, is too long or carries a NUL is dropped.
    pub fn serve(self, deliver: impl Fn(LaunchRequest) + Send + 'static) {
        std::thread::Builder::new()
            .name("single-instance".into())
            .spawn(move || {
                let owner = self;
                for stream in owner.listener.incoming() {
                    let Ok(stream) = stream else { continue };
                    if let Some(request) = read_request(stream) {
                        deliver(request);
                    }
                }
            })
            .map(drop)
            .unwrap_or_else(|e| log::warn!("single-instance listener did not start: {e}"));
    }
}

fn read_request(stream: UnixStream) -> Option<LaunchRequest> {
    stream.set_read_timeout(Some(CONNECT_PATIENCE)).ok()?;
    let mut line = String::new();
    BufReader::new(stream.take(MAX_REQUEST_BYTES))
        .read_line(&mut line)
        .ok()?;
    serde_json::from_str::<LaunchRequest>(line.trim_end())
        .ok()
        .filter(LaunchRequest::is_valid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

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

    /// W-R1: the first launch owns the profile; a second one of the same
    /// profile hands its folder over and is told to exit; the owner gets
    /// the request, `--new-tab` included.
    #[test]
    fn a_second_launch_hands_its_folder_to_the_first() {
        let rt = runtime();
        let profile = tempfile::tempdir().unwrap();
        let Claim::Owner(owner) = claim(rt.path(), profile.path(), &request("/a", false)).unwrap()
        else {
            panic!("the first launch owns the profile");
        };
        let (tx, rx) = mpsc::channel();
        owner.serve(move |r| tx.send(r).unwrap());
        for want in [request("/home/u/src", false), request("/home/u/docs", true)] {
            assert!(matches!(
                claim(rt.path(), profile.path(), &want).unwrap(),
                Claim::Forwarded
            ));
            assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), want);
        }
    }

    #[test]
    fn another_profile_runs_its_own_instance() {
        let rt = runtime();
        let (one, two) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let first = claim(rt.path(), one.path(), &request("/a", false)).unwrap();
        assert!(matches!(first, Claim::Owner(_)));
        assert!(matches!(
            claim(rt.path(), two.path(), &request("/b", false)).unwrap(),
            Claim::Owner(_)
        ));
        drop(first);
    }

    /// The lock dies with its owner: the next launch owns the profile even
    /// though the old socket file is still there.
    #[test]
    fn a_dead_owner_never_blocks_the_next_launch() {
        let rt = runtime();
        let profile = tempfile::tempdir().unwrap();
        let first = claim(rt.path(), profile.path(), &request("/a", false)).unwrap();
        let Claim::Owner(owner) = first else { panic!() };
        let socket = owner.socket().to_path_buf();
        drop(owner);
        assert!(socket.exists(), "a stale socket file stays behind");
        let Claim::Owner(next) = claim(rt.path(), profile.path(), &request("/b", false)).unwrap()
        else {
            panic!("the next launch owns the profile");
        };
        let (tx, rx) = mpsc::channel();
        next.serve(move |r| tx.send(r).unwrap());
        let want = request("/c", false);
        assert!(matches!(
            claim(rt.path(), profile.path(), &want).unwrap(),
            Claim::Forwarded
        ));
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), want);
    }

    /// Garbage on the socket is dropped and the owner keeps serving.
    #[test]
    fn malformed_requests_are_dropped() {
        let rt = runtime();
        let profile = tempfile::tempdir().unwrap();
        let Claim::Owner(owner) = claim(rt.path(), profile.path(), &request("/a", false)).unwrap()
        else {
            panic!()
        };
        let socket = owner.socket().to_path_buf();
        let (tx, rx) = mpsc::channel();
        owner.serve(move |r| tx.send(r).unwrap());
        for junk in [
            &b"not json\n"[..],
            br#"{"path":"/a\u0000b","newTab":false}"#,
            b"\n",
        ] {
            let mut s = UnixStream::connect(&socket).unwrap();
            s.write_all(junk).unwrap();
        }
        let good = request("/ok", false);
        assert!(matches!(
            claim(rt.path(), profile.path(), &good).unwrap(),
            Claim::Forwarded
        ));
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), good);
        assert!(rx.try_recv().is_err(), "nothing else arrived");
    }

    /// Lock held, nobody listening (an owner hung before binding): the
    /// launch gives up after its patience and runs alone.
    #[test]
    fn an_owner_that_never_listens_lets_the_launch_run_alone() {
        let rt = runtime();
        let profile = tempfile::tempdir().unwrap();
        let (lock_path, _) = paths(rt.path(), profile.path());
        let held = File::create(&lock_path).unwrap();
        // SAFETY: as in `claim`.
        assert_eq!(
            unsafe { libc::flock(held.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) },
            0
        );
        assert!(claim(rt.path(), profile.path(), &request("/a", false)).is_err());
    }
}
