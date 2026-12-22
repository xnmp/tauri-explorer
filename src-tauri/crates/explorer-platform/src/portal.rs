//! xdg-desktop-portal FileChooser backend (Linux).
//!
//! Lets a tauri-explorer shell serve as the system file picker: when an app
//! (e.g. a browser picking a download location) calls the FileChooser portal,
//! xdg-desktop-portal routes the request to this D-Bus service, which asks the
//! shell's [`PickerHost`] to show a picker and returns the chosen URIs.
//!
//! Activation: `tauri-explorer --file-chooser-portal` (see packaging/ for the
//! .portal and D-Bus .service files and README for portals.conf). The module
//! is gated to Linux at the `mod` declaration in lib.rs.
//!
//! Lifetime: the bus activates the service on demand, and it exits once idle
//! (`idle`), so neither a headless process nor an upgraded-away binary
//! outlives its requests (#1427).

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

mod idle;
pub mod parent_identifier;
use zbus::zvariant::{ObjectPath, OwnedValue, Value};

const PORTAL_BUS_NAME: &str = "org.freedesktop.impl.portal.desktop.tauri_explorer";
const PORTAL_OBJECT_PATH: &str = "/org/freedesktop/portal/desktop";

/// Response codes defined by the portal spec.
const RESPONSE_SUCCESS: u32 = 0;
const RESPONSE_CANCELLED: u32 = 1;
/// The request ended some other way: the service stopped before it started.
const RESPONSE_OTHER: u32 = 2;

/// Did the user pick something, or bail?
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickerOutcome {
    pub cancelled: bool,
    /// Absolute filesystem paths of the selection.
    pub paths: Vec<String>,
}

impl PickerOutcome {
    /// Nothing chosen: the picker was closed, or could not be shown.
    pub fn cancelled() -> Self {
        Self {
            cancelled: true,
            paths: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickerMode {
    Open,
    Save,
}

impl PickerMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Save => "save",
        }
    }
}

/// One FileChooser request, as the picker shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickerRequest {
    /// The requester's exported window identifier, or empty; the shell
    /// attaches its picker to it ([`parent_identifier::parse`]).
    pub parent_window: String,
    pub mode: PickerMode,
    /// The requester's dialog title; may be empty.
    pub title: String,
    pub multiple: bool,
    pub directory: bool,
    pub current_folder: Option<String>,
    /// The suggested file name (save only).
    pub current_name: Option<String>,
}

pub type PickerFuture = Pin<Box<dyn Future<Output = PickerOutcome> + Send>>;

/// What the portal service needs from the shell that runs it.
pub trait PickerHost: Send + Sync + 'static {
    /// Show a picker for `request` and resolve with the user's verdict; a
    /// picker that cannot be shown resolves [`PickerOutcome::cancelled`].
    /// `window` keeps the service alive: drop it once the picker's window is
    /// gone, which may be after the verdict (closing is asynchronous).
    fn open(&self, request: PickerRequest, window: ServiceHold) -> PickerFuture;
    /// End the process. Called once, after the idle service has released its
    /// bus name and flushed its replies.
    fn exit(&self);
}

// ─── Option parsing helpers (pure, unit-tested) ─────────────────────────────

pub fn opt_bool(options: &HashMap<String, OwnedValue>, key: &str) -> bool {
    options
        .get(key)
        .and_then(|v| bool::try_from(v).ok())
        .unwrap_or(false)
}

pub fn opt_string(options: &HashMap<String, OwnedValue>, key: &str) -> Option<String> {
    options
        .get(key)
        .and_then(|v| <&str>::try_from(v).ok())
        .map(|s| s.to_string())
}

/// `current_folder` arrives as a NUL-terminated byte array (ay).
pub fn opt_path_bytes(options: &HashMap<String, OwnedValue>, key: &str) -> Option<String> {
    let value = options.get(key)?;
    let bytes = Vec::<u8>::try_from(value.try_clone().ok()?).ok()?;
    let trimmed: Vec<u8> = bytes.into_iter().take_while(|b| *b != 0).collect();
    let s = String::from_utf8(trimmed).ok()?;
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

/// Convert absolute wire paths to file:// URIs (percent-encoded bytes).
pub fn paths_to_uris(paths: &[String]) -> Vec<String> {
    paths
        .iter()
        .filter_map(|p| url::Url::from_file_path(crate::wire_path::decode(p).ok()?).ok())
        .map(|u| u.to_string())
        .collect()
}

fn outcome_to_reply(outcome: PickerOutcome) -> (u32, HashMap<String, OwnedValue>) {
    if outcome.cancelled || outcome.paths.is_empty() {
        return (RESPONSE_CANCELLED, HashMap::new());
    }
    let uris = paths_to_uris(&outcome.paths);
    if uris.is_empty() {
        return (RESPONSE_CANCELLED, HashMap::new());
    }
    let mut results = HashMap::new();
    if let Ok(value) = OwnedValue::try_from(Value::from(uris)) {
        results.insert("uris".to_string(), value);
    }
    (RESPONSE_SUCCESS, results)
}

// ─── Service lifetime ───────────────────────────────────────────────────────

/// Executes the idle policy's effects: timers, bus-name release and exit.
struct Lifetime {
    host: Arc<dyn PickerHost>,
    state: Mutex<idle::IdleState>,
    connection: Mutex<Option<zbus::Connection>>,
    timeout: Duration,
}

/// Holds the service for the whole of one portal request, or for one picker
/// window's life; the idle timer starts once the last hold is dropped.
pub struct ServiceHold(Arc<Lifetime>);

impl Drop for ServiceHold {
    fn drop(&mut self) {
        let delay = idle::idle_delay(self.0.timeout, executable_replaced());
        let effect = self.0.state().release(delay);
        self.0.apply(effect);
    }
}

impl Lifetime {
    fn state(&self) -> MutexGuard<'_, idle::IdleState> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn hold(self: &Arc<Self>) -> ServiceHold {
        self.state().hold();
        ServiceHold(self.clone())
    }

    fn apply(self: &Arc<Self>, effect: idle::Effect) {
        match effect {
            idle::Effect::Nothing => {}
            idle::Effect::ArmTimer { generation, delay } => {
                let lifetime = self.clone();
                crate::executor::spawn(async move {
                    tokio::time::sleep(delay).await;
                    let effect = lifetime.state().timer_elapsed(generation);
                    lifetime.apply(effect);
                });
            }
            idle::Effect::ReleaseName => {
                let lifetime = self.clone();
                crate::executor::spawn(async move {
                    // Released first, so the bus activates a fresh process for
                    // the next request instead of routing it to this exiting one.
                    if let Some(connection) = lifetime.connection() {
                        if let Err(error) = connection.release_name(PORTAL_BUS_NAME).await {
                            log::warn!("portal: could not release {PORTAL_BUS_NAME}: {error}");
                        }
                    }
                    let effect = lifetime.state().name_released();
                    lifetime.apply(effect);
                });
            }
            idle::Effect::Exit => {
                let lifetime = self.clone();
                crate::executor::spawn(async move {
                    // A request's hold ends when its handler returns, before
                    // zbus writes the reply. In-flight dispatch keeps its own
                    // connection reference, so waiting for the last one lets
                    // every reply reach the bus (bounded against a peer that
                    // keeps calling into a retired service).
                    let connection = lifetime
                        .connection
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .take();
                    if let Some(connection) = connection {
                        if tokio::time::timeout(REPLY_DRAIN, connection.graceful_shutdown())
                            .await
                            .is_err()
                        {
                            log::warn!("portal: exiting with D-Bus calls still in flight");
                        }
                    }
                    log::info!("portal: idle, exiting");
                    lifetime.host.exit();
                });
            }
        }
    }

    fn connection(&self) -> Option<zbus::Connection> {
        self.connection
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }
}

/// Upper bound on flushing in-flight replies before an idle exit.
const REPLY_DRAIN: Duration = Duration::from_secs(5);

/// Package managers replace the binary by unlinking it; the kernel then
/// reports the running image as deleted.
fn executable_replaced() -> bool {
    std::fs::read_link("/proc/self/exe")
        .is_ok_and(|target| idle::is_replaced_executable_link(&target))
}

/// Debug builds accept a shorter delay so the lifecycle can be tested end to
/// end (the app's `tests/portal_lifecycle.rs`); release builds always use the
/// default.
fn idle_timeout() -> Duration {
    #[cfg(debug_assertions)]
    if let Some(ms) = std::env::var("TAURI_EXPLORER_PORTAL_IDLE_MS")
        .ok()
        .and_then(|value| value.parse().ok())
    {
        return Duration::from_millis(ms);
    }
    idle::IDLE_TIMEOUT
}

// ─── D-Bus interface ────────────────────────────────────────────────────────

/// Requests can reach the interface before the shell has started; they wait
/// for the lifetime `start_portal_service` publishes. `None` until then.
type Started = tokio::sync::watch::Receiver<Option<Arc<Lifetime>>>;
type Publisher = tokio::sync::watch::Sender<Option<Arc<Lifetime>>>;

struct FileChooserBackend {
    started: Started,
}

impl FileChooserBackend {
    /// `None` only if the process is ending without the shell ever starting.
    async fn lifetime(&self) -> Option<Arc<Lifetime>> {
        let mut started = self.started.clone();
        let published = started.wait_for(Option::is_some).await.ok()?;
        published.clone()
    }

    /// Serve one request with the shell's picker, holding the service for the
    /// request and, separately, for the picker's window.
    async fn pick(&self, request: PickerRequest) -> (u32, HashMap<String, OwnedValue>) {
        let Some(lifetime) = self.lifetime().await else {
            return (RESPONSE_OTHER, HashMap::new());
        };
        let _hold = lifetime.hold();
        let window = lifetime.hold();
        outcome_to_reply(lifetime.host.open(request, window).await)
    }
}

#[zbus::interface(name = "org.freedesktop.impl.portal.FileChooser")]
impl FileChooserBackend {
    async fn open_file(
        &self,
        _handle: ObjectPath<'_>,
        _app_id: String,
        parent_window: String,
        title: String,
        options: HashMap<String, OwnedValue>,
    ) -> (u32, HashMap<String, OwnedValue>) {
        self.pick(PickerRequest {
            parent_window,
            mode: PickerMode::Open,
            title,
            multiple: opt_bool(&options, "multiple"),
            directory: opt_bool(&options, "directory"),
            current_folder: opt_path_bytes(&options, "current_folder"),
            current_name: None,
        })
        .await
    }

    async fn save_file(
        &self,
        _handle: ObjectPath<'_>,
        _app_id: String,
        parent_window: String,
        title: String,
        options: HashMap<String, OwnedValue>,
    ) -> (u32, HashMap<String, OwnedValue>) {
        self.pick(PickerRequest {
            parent_window,
            mode: PickerMode::Save,
            title,
            multiple: false,
            directory: false,
            current_folder: opt_path_bytes(&options, "current_folder"),
            current_name: opt_string(&options, "current_name"),
        })
        .await
    }

    /// Batch save (used by very few apps) — not supported; apps fall back.
    async fn save_files(
        &self,
        _handle: ObjectPath<'_>,
        _app_id: String,
        _parent_window: String,
        _title: String,
        _options: HashMap<String, OwnedValue>,
    ) -> (u32, HashMap<String, OwnedValue>) {
        let Some(lifetime) = self.lifetime().await else {
            return (RESPONSE_OTHER, HashMap::new());
        };
        let _hold = lifetime.hold();
        (RESPONSE_CANCELLED, HashMap::new())
    }
}

/// Serve the interface, then own the name without queueing: a queued backend
/// would sit unused until the current owner leaves. zbus 5.19's builder
/// requests names without `DoNotQueue` despite its documentation (a second
/// backend was observed queueing behind the first), so request it explicitly.
async fn serve(backend: FileChooserBackend) -> zbus::Result<zbus::Connection> {
    let connection = zbus::connection::Builder::session()?
        .serve_at(PORTAL_OBJECT_PATH, backend)?
        .build()
        .await?;
    connection
        .request_name_with_flags(
            PORTAL_BUS_NAME,
            zbus::fdo::RequestNameFlags::DoNotQueue.into(),
        )
        .await?;
    Ok(connection)
}

/// The portal bus name, owned and served before the shell starts.
pub struct ClaimedName {
    connection: zbus::Connection,
    started: Publisher,
}

/// Own the portal bus name before the shell starts its GUI toolkit (#1995).
///
/// xdg-desktop-portal activates this backend during its own startup and owns
/// `org.freedesktop.portal.Desktop` only once the backend's name appears.
/// Building Tauri registers the GtkApplication, and GTK3 then auto-starts
/// `org.freedesktop.portal.Desktop` for its inhibit fallback whenever no
/// GNOME/Xfce session manager runs. A backend that owned its name only after
/// that waits on a frontend that waits on it, and every portal client stalls
/// for the 25 s activation timeout. So the name comes first, and requests wait
/// for `start_portal_service`.
///
/// Drive it to completion on the runtime that will serve the requests, after
/// the process's environment is final: serving spawns the async runtime's
/// worker threads, and environment writes are unsound once other threads run.
pub async fn claim_bus_name() -> zbus::Result<ClaimedName> {
    let (started, receiver) = tokio::sync::watch::channel(None);
    let backend = FileChooserBackend { started: receiver };
    let connection = serve(backend).await?;
    Ok(ClaimedName {
        connection,
        started,
    })
}

/// Serve requests on the claimed name with `host`'s picker until the service
/// has been idle for its timeout, then exit through `host`.
pub fn start_portal_service(host: Arc<dyn PickerHost>, claimed: ClaimedName) {
    log::info!("portal: serving FileChooser as {PORTAL_BUS_NAME}");
    publish(
        &claimed.started,
        host,
        Some(claimed.connection),
        idle_timeout(),
    );
}

fn publish(
    started: &Publisher,
    host: Arc<dyn PickerHost>,
    connection: Option<zbus::Connection>,
    timeout: Duration,
) {
    let lifetime = Arc::new(Lifetime {
        host,
        state: Mutex::new(idle::IdleState::new()),
        connection: Mutex::new(connection),
        timeout,
    });
    // Armed before requests that waited for startup are admitted, so their
    // holds defer this first timer exactly as later requests do.
    let effect = lifetime.state().serving(lifetime.timeout);
    lifetime.apply(effect);
    started.send_replace(Some(lifetime));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::sync::Notify;

    fn val(v: Value<'static>) -> OwnedValue {
        OwnedValue::try_from(v).unwrap()
    }

    #[test]
    fn parses_bool_and_string_options() {
        let mut options = HashMap::new();
        options.insert("multiple".to_string(), val(Value::from(true)));
        options.insert("current_name".to_string(), val(Value::from("a.txt")));

        assert!(opt_bool(&options, "multiple"));
        assert!(!opt_bool(&options, "directory")); // absent → false
        assert_eq!(
            opt_string(&options, "current_name").as_deref(),
            Some("a.txt")
        );
        assert_eq!(opt_string(&options, "missing"), None);
    }

    #[test]
    fn mistyped_options_degrade_to_their_defaults() {
        let mut options = HashMap::new();
        options.insert("multiple".to_string(), val(Value::from("yes")));
        options.insert("current_name".to_string(), val(Value::from(7u32)));
        options.insert("current_folder".to_string(), val(Value::from("/tmp")));
        assert!(!opt_bool(&options, "multiple"));
        assert_eq!(opt_string(&options, "current_name"), None);
        assert_eq!(opt_path_bytes(&options, "current_folder"), None);
    }

    #[test]
    fn parses_nul_terminated_current_folder() {
        let mut options = HashMap::new();
        options.insert(
            "current_folder".to_string(),
            val(Value::from(b"/home/user/Downloads\0".to_vec())),
        );
        assert_eq!(
            opt_path_bytes(&options, "current_folder").as_deref(),
            Some("/home/user/Downloads")
        );

        // Empty / missing / non-UTF-8 degrade to None.
        options.insert("empty".to_string(), val(Value::from(b"\0".to_vec())));
        options.insert("latin1".to_string(), val(Value::from(b"/\xe9\0".to_vec())));
        assert_eq!(opt_path_bytes(&options, "empty"), None);
        assert_eq!(opt_path_bytes(&options, "latin1"), None);
        assert_eq!(opt_path_bytes(&options, "missing"), None);
    }

    #[test]
    fn converts_paths_to_percent_encoded_file_uris() {
        let uris = paths_to_uris(&[
            "/home/user/plain.txt".to_string(),
            "/home/user/with space & stuff.txt".to_string(),
            "relative/ignored.txt".to_string(), // non-absolute → dropped
        ]);
        assert_eq!(
            uris,
            vec![
                "file:///home/user/plain.txt",
                "file:///home/user/with%20space%20&%20stuff.txt",
            ]
        );
    }

    #[test]
    fn cancelled_outcomes_produce_cancelled_reply() {
        let (code, results) = outcome_to_reply(PickerOutcome {
            cancelled: true,
            paths: vec!["/tmp/x".into()],
        });
        assert_eq!(code, RESPONSE_CANCELLED);
        assert!(results.is_empty());

        let (code, _) = outcome_to_reply(PickerOutcome {
            cancelled: false,
            paths: vec![],
        });
        assert_eq!(code, RESPONSE_CANCELLED);

        // Only relative paths: nothing a requester could open.
        let (code, _) = outcome_to_reply(PickerOutcome {
            cancelled: false,
            paths: vec!["relative.txt".into()],
        });
        assert_eq!(code, RESPONSE_CANCELLED);
    }

    #[test]
    fn successful_outcomes_carry_uris() {
        let (code, results) = outcome_to_reply(PickerOutcome {
            cancelled: false,
            paths: vec!["/tmp/chosen.txt".into()],
        });
        assert_eq!(code, RESPONSE_SUCCESS);
        assert_eq!(uris(&results), vec!["file:///tmp/chosen.txt"]);
    }

    fn uris(results: &HashMap<String, OwnedValue>) -> Vec<String> {
        let value = results.get("uris").expect("uris present");
        Vec::<String>::try_from(value.try_clone().unwrap()).unwrap()
    }

    /// Answers every request with `answer`, recording it and keeping its
    /// window hold until `close_windows`.
    struct FakeHost {
        answer: PickerOutcome,
        requests: Mutex<Vec<PickerRequest>>,
        windows: Mutex<Vec<ServiceHold>>,
        exits: AtomicUsize,
        exited: Notify,
    }

    impl FakeHost {
        fn new(answer: PickerOutcome) -> Arc<Self> {
            Arc::new(Self {
                answer,
                requests: Mutex::default(),
                windows: Mutex::default(),
                exits: AtomicUsize::new(0),
                exited: Notify::new(),
            })
        }

        fn close_windows(&self) {
            self.windows.lock().unwrap().clear();
        }

        fn exits(&self) -> usize {
            self.exits.load(Ordering::SeqCst)
        }
    }

    impl PickerHost for FakeHost {
        fn open(&self, request: PickerRequest, window: ServiceHold) -> PickerFuture {
            self.requests.lock().unwrap().push(request);
            self.windows.lock().unwrap().push(window);
            let answer = self.answer.clone();
            Box::pin(async move { answer })
        }

        fn exit(&self) {
            self.exits.fetch_add(1, Ordering::SeqCst);
            self.exited.notify_one();
        }
    }

    /// A backend not on any bus, started with `host` and `timeout`.
    fn started_backend(host: Arc<FakeHost>, timeout: Duration) -> (FileChooserBackend, Publisher) {
        let (started, receiver) = tokio::sync::watch::channel(None);
        publish(&started, host, None, timeout);
        (FileChooserBackend { started: receiver }, started)
    }

    fn handle() -> ObjectPath<'static> {
        ObjectPath::try_from("/org/freedesktop/portal/desktop/request/1_1/t").unwrap()
    }

    #[tokio::test]
    async fn open_requests_reach_the_host_with_their_options_and_reply_with_uris() {
        let host = FakeHost::new(PickerOutcome {
            cancelled: false,
            paths: vec!["/tmp/a b.txt".into(), "/tmp/c.txt".into()],
        });
        let (backend, _started) = started_backend(host.clone(), Duration::from_secs(60));
        let options = HashMap::from([
            ("multiple".to_string(), val(Value::from(true))),
            (
                "current_folder".to_string(),
                val(Value::from(b"/tmp\0".to_vec())),
            ),
        ]);

        let (code, results) = backend
            .open_file(
                handle(),
                "org.example".into(),
                "x11:1f".into(),
                "Upload".into(),
                options,
            )
            .await;

        assert_eq!(code, RESPONSE_SUCCESS);
        assert_eq!(
            uris(&results),
            vec!["file:///tmp/a%20b.txt", "file:///tmp/c.txt"]
        );
        assert_eq!(
            host.requests.lock().unwrap().as_slice(),
            [PickerRequest {
                parent_window: "x11:1f".into(),
                mode: PickerMode::Open,
                title: "Upload".into(),
                multiple: true,
                directory: false,
                current_folder: Some("/tmp".into()),
                current_name: None,
            }]
        );
    }

    #[tokio::test]
    async fn save_requests_carry_the_suggested_name_and_never_ask_for_several() {
        let host = FakeHost::new(PickerOutcome::cancelled());
        let (backend, _started) = started_backend(host.clone(), Duration::from_secs(60));
        let options = HashMap::from([
            ("multiple".to_string(), val(Value::from(true))),
            ("current_name".to_string(), val(Value::from("report.pdf"))),
        ]);

        let (code, results) = backend
            .save_file(
                handle(),
                String::new(),
                String::new(),
                String::new(),
                options,
            )
            .await;

        assert_eq!(code, RESPONSE_CANCELLED);
        assert!(results.is_empty());
        let requests = host.requests.lock().unwrap();
        assert_eq!(requests[0].mode, PickerMode::Save);
        assert!(!requests[0].multiple);
        assert_eq!(requests[0].current_name.as_deref(), Some("report.pdf"));
    }

    #[tokio::test]
    async fn batch_save_is_refused_without_a_picker() {
        let host = FakeHost::new(PickerOutcome::cancelled());
        let (backend, _started) = started_backend(host.clone(), Duration::from_secs(60));
        let (code, _) = backend
            .save_files(
                handle(),
                String::new(),
                String::new(),
                String::new(),
                HashMap::new(),
            )
            .await;
        assert_eq!(code, RESPONSE_CANCELLED);
        assert!(host.requests.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_request_to_a_service_that_never_started_ends_as_other() {
        let (started, receiver) = tokio::sync::watch::channel(None);
        let backend = FileChooserBackend { started: receiver };
        drop(started);
        let (code, results) = backend
            .open_file(
                handle(),
                String::new(),
                String::new(),
                String::new(),
                HashMap::new(),
            )
            .await;
        assert_eq!(code, RESPONSE_OTHER);
        assert!(results.is_empty());
    }

    #[tokio::test]
    async fn an_open_picker_window_keeps_the_idle_service_from_exiting() {
        // Long enough that the first idle timer, armed when the service starts,
        // cannot fire before `open_file` takes its holds on a loaded CI runner.
        const IDLE: Duration = Duration::from_millis(250);
        let host = FakeHost::new(PickerOutcome::cancelled());
        let (backend, _started) = started_backend(host.clone(), IDLE);
        backend
            .open_file(
                handle(),
                String::new(),
                String::new(),
                String::new(),
                HashMap::new(),
            )
            .await;

        // Answered, but its window is still closing.
        tokio::time::sleep(IDLE * 4).await;
        assert_eq!(host.exits(), 0);

        let exited = host.exited.notified();
        host.close_windows();
        tokio::time::timeout(Duration::from_secs(10), exited)
            .await
            .expect("the idle service exits once its last window is gone");
        tokio::time::sleep(IDLE * 2).await;
        assert_eq!(host.exits(), 1, "exit is requested once");
    }
}
