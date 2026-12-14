//! Where the GitHub services reach the outside world (#2097): the GitHub API
//! base URL, the `gh` executable, the avatar hosts and the avatar cache root.
//!
//! Release builds always use the real values. Tests redirect them with an
//! [`EndpointOverride`] (`cfg(test)` and the `test-support` feature, following
//! [`ConfigRootOverride`](crate::config_paths::ConfigRootOverride)), and
//! `e2e-hooks` builds read them from the environment so the native E2E and
//! parity harnesses can point the app at a loopback stub:
//!
//! | Variable | Replaces |
//! | --- | --- |
//! | `TAURI_EXPLORER_E2E_GITHUB_API` | `https://api.github.com` (REST and GraphQL) |
//! | `TAURI_EXPLORER_E2E_GH` | the `gh` found on `PATH` |
//! | `TAURI_EXPLORER_E2E_AVATAR_BASE` | `https://avatars.githubusercontent.com` and `https://www.gravatar.com` |
//! | `TAURI_EXPLORER_E2E_CACHE_ROOT` | the OS cache directory holding the avatar cache |

use std::path::PathBuf;

const GITHUB_API: &str = "https://api.github.com";
const AVATAR_HOSTS: [&str; 2] = [
    "https://avatars.githubusercontent.com",
    "https://www.gravatar.com",
];

/// Replacement endpoints; `None` keeps the real one.
#[derive(Clone, Debug, Default)]
pub struct Endpoints {
    pub github_api: Option<String>,
    pub gh: Option<PathBuf>,
    pub avatar_base: Option<String>,
    pub cache_root: Option<PathBuf>,
}

fn current() -> Endpoints {
    #[cfg(any(test, feature = "test-support"))]
    if let Some(endpoints) = test_override::current() {
        return endpoints;
    }
    #[cfg(feature = "e2e-hooks")]
    {
        let var = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
        return Endpoints {
            github_api: var("TAURI_EXPLORER_E2E_GITHUB_API"),
            gh: var("TAURI_EXPLORER_E2E_GH").map(PathBuf::from),
            avatar_base: var("TAURI_EXPLORER_E2E_AVATAR_BASE"),
            cache_root: var("TAURI_EXPLORER_E2E_CACHE_ROOT").map(PathBuf::from),
        };
    }
    #[allow(unreachable_code)]
    Endpoints::default()
}

/// The GitHub API base URL, without a trailing slash.
pub(crate) fn github_api() -> String {
    current().github_api.map_or_else(
        || GITHUB_API.to_string(),
        |base| base.trim_end_matches('/').to_string(),
    )
}

/// The GitHub CLI to run.
pub(crate) fn gh() -> PathBuf {
    current().gh.unwrap_or_else(|| PathBuf::from("gh"))
}

/// The URL actually fetched for a resolved avatar URL. The avatar cache stays
/// keyed by the resolved URL, so only the download is redirected.
pub(crate) fn avatar_fetch_url(url: &str) -> String {
    let Some(base) = current().avatar_base else {
        return url.to_string();
    };
    AVATAR_HOSTS
        .iter()
        .find_map(|host| url.strip_prefix(host))
        .map_or_else(
            || url.to_string(),
            |rest| format!("{}{rest}", base.trim_end_matches('/')),
        )
}

/// The cache root the avatar cache lives under.
pub(crate) fn cache_root() -> Option<PathBuf> {
    current().cache_root.or_else(dirs::cache_dir)
}

#[cfg(any(test, feature = "test-support"))]
pub use test_override::EndpointOverride;

#[cfg(any(test, feature = "test-support"))]
mod test_override {
    use super::Endpoints;
    use std::sync::{Mutex, MutexGuard};

    static OWNER: Mutex<()> = Mutex::new(());
    static CURRENT: Mutex<Option<Endpoints>> = Mutex::new(None);

    pub(super) fn current() -> Option<Endpoints> {
        CURRENT.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Redirects the service endpoints until dropped. Process-wide, so
    /// overrides are serialized: never hold two on one thread.
    #[must_use = "the override ends when this guard is dropped"]
    pub struct EndpointOverride {
        _owner: MutexGuard<'static, ()>,
    }

    impl EndpointOverride {
        pub fn new(endpoints: Endpoints) -> Self {
            let owner = OWNER.lock().unwrap_or_else(|e| e.into_inner());
            *CURRENT.lock().unwrap_or_else(|e| e.into_inner()) = Some(endpoints);
            Self { _owner: owner }
        }
    }

    impl Drop for EndpointOverride {
        fn drop(&mut self) {
            *CURRENT.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
    }
}

/// A loopback HTTP stub serving canned responses by request path (query
/// string ignored); unknown paths answer 404. For tests of the GitHub API and
/// avatar clients.
#[cfg(any(test, feature = "test-support"))]
pub mod stub_server {
    use std::collections::HashMap;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{SocketAddr, TcpListener};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    pub struct Response {
        pub content_type: &'static str,
        pub body: Vec<u8>,
    }

    /// Stops serving when dropped.
    pub struct StubServer {
        pub addr: SocketAddr,
        stop: Arc<AtomicBool>,
    }

    impl StubServer {
        pub fn base_url(&self) -> String {
            format!("http://{}", self.addr)
        }
    }

    impl Drop for StubServer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            // Wake the blocking accept.
            let _ = std::net::TcpStream::connect(self.addr);
        }
    }

    pub fn serve(routes: HashMap<String, Response>) -> StubServer {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                if stopped.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(mut stream) = stream else { continue };
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut request_line = String::new();
                if reader.read_line(&mut request_line).is_err() {
                    continue;
                }
                let mut content_length = 0usize;
                loop {
                    let mut header = String::new();
                    if reader.read_line(&mut header).unwrap_or(0) == 0 || header == "\r\n" {
                        break;
                    }
                    if let Some((name, value)) = header.split_once(':') {
                        if name.eq_ignore_ascii_case("content-length") {
                            content_length = value.trim().parse().unwrap_or(0);
                        }
                    }
                }
                let mut body = vec![0; content_length];
                let _ = reader.read_exact(&mut body);
                let target = request_line.split_whitespace().nth(1).unwrap_or("");
                let path = target.split('?').next().unwrap_or("");
                let (status, content_type, body): (&str, &str, &[u8]) = match routes.get(path) {
                    Some(response) => ("200 OK", response.content_type, &response.body),
                    None => ("404 Not Found", "text/plain", b"not found"),
                };
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(body);
            }
        });
        StubServer { addr, stop }
    }
}

#[cfg(test)]
#[path = "../test_support/service_endpoints_stub.rs"]
mod stub_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_the_real_services() {
        let _override = EndpointOverride::new(Endpoints::default());
        assert_eq!(github_api(), "https://api.github.com");
        assert_eq!(gh(), PathBuf::from("gh"));
        let url = "https://www.gravatar.com/avatar/abc?s=64&d=404";
        assert_eq!(avatar_fetch_url(url), url);
    }

    #[test]
    fn overrides_redirect_both_avatar_hosts_and_keep_the_path() {
        let _override = EndpointOverride::new(Endpoints {
            github_api: Some("http://127.0.0.1:9/".into()),
            avatar_base: Some("http://127.0.0.1:9".into()),
            ..Endpoints::default()
        });
        assert_eq!(github_api(), "http://127.0.0.1:9");
        assert_eq!(
            avatar_fetch_url("https://avatars.githubusercontent.com/u/1?s=64"),
            "http://127.0.0.1:9/u/1?s=64"
        );
        assert_eq!(
            avatar_fetch_url("https://www.gravatar.com/avatar/abc?s=64&d=404"),
            "http://127.0.0.1:9/avatar/abc?s=64&d=404"
        );
    }
}
