//! xdg-desktop-portal FileChooser backend (Linux).
//!
//! Lets tauri-explorer serve as the system file picker: when an app (e.g.
//! a browser picking a download location) calls the FileChooser portal,
//! xdg-desktop-portal routes the request to this D-Bus service, which pops
//! a lightweight picker window (address bar + miller columns) and returns
//! the chosen URIs.
//!
//! Activation: `tauri-explorer --file-chooser-portal` (see packaging/ for
//! the .portal and D-Bus .service files and README for portals.conf).
//! The module is gated to Linux at the `mod` declaration in lib.rs.
//!
//! Lifetime: the bus activates the service on demand, and it exits once idle
//! (`idle`), so neither a headless process nor an upgraded-away binary
//! outlives its requests (#1427).

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;
use tauri::AppHandle;

mod idle;
mod parent;
mod parent_identifier;
use zbus::zvariant::{ObjectPath, OwnedValue, Value};

const PORTAL_BUS_NAME: &str = "org.freedesktop.impl.portal.desktop.tauri_explorer";
const PORTAL_OBJECT_PATH: &str = "/org/freedesktop/portal/desktop";

/// Response codes defined by the portal spec.
const RESPONSE_SUCCESS: u32 = 0;
const RESPONSE_CANCELLED: u32 = 1;
/// The request ended some other way: the service stopped before it started.
const RESPONSE_OTHER: u32 = 2;

/// Did the user pick something, or bail?
pub struct PickerOutcome {
    pub cancelled: bool,
    /// Absolute filesystem paths of the selection.
    pub paths: Vec<String>,
}

type PendingMap = Mutex<HashMap<String, tokio::sync::oneshot::Sender<PickerOutcome>>>;

static PENDING: OnceLock<PendingMap> = OnceLock::new();
static NEXT_TOKEN: AtomicU64 = AtomicU64::new(1);

fn pending() -> &'static PendingMap {
    PENDING.get_or_init(|| Mutex::new(HashMap::new()))
}

/// True when this process was started as the portal backend service.
pub fn is_portal_mode() -> bool {
    std::env::args_os().any(|a| a == "--file-chooser-portal")
}

/// Frontend → backend: the picker window's verdict.
pub async fn picker_respond(token: String, paths: Vec<String>, cancelled: bool) {
    resolve(&token, PickerOutcome { cancelled, paths });
}

fn resolve(token: &str, outcome: PickerOutcome) {
    let sender = pending()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .remove(token);
    if let Some(tx) = sender {
        let _ = tx.send(outcome);
    }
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

/// Convert absolute paths to file:// URIs (percent-encoded).
pub fn paths_to_uris(paths: &[String]) -> Vec<String> {
    paths
        .iter()
        .filter_map(|p| url::Url::from_file_path(Path::new(p)).ok())
        .map(|u| u.to_string())
        .collect()
}

// ─── Picker window ──────────────────────────────────────────────────────────

struct PickerRequest {
    parent_window: String,
    mode: &'static str, // "open" | "save"
    title: String,
    multiple: bool,
    directory: bool,
    current_folder: Option<String>,
    current_name: Option<String>,
}

/// Open a picker window and wait for the user's verdict.
async fn run_picker(
    app: &AppHandle,
    lifetime: &Arc<Lifetime>,
    req: PickerRequest,
) -> PickerOutcome {
    let token = format!(
        "picker-{}-{}",
        std::process::id(),
        NEXT_TOKEN.fetch_add(1, Ordering::SeqCst)
    );
    let (tx, rx) = tokio::sync::oneshot::channel();
    pending()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(token.clone(), tx);

    let mut query = format!(
        "picker={}&token={}&multiple={}&directory={}",
        req.mode, token, req.multiple as u8, req.directory as u8
    );
    if let Some(folder) = &req.current_folder {
        query.push_str(&format!("&folder={}", urlencode(folder)));
    }
    if let Some(name) = &req.current_name {
        query.push_str(&format!("&name={}", urlencode(name)));
    }
    if !req.title.is_empty() {
        query.push_str(&format!("&title={}", urlencode(&req.title)));
    }

    let app_for_window = app.clone();
    // The window holds the process until it is destroyed, which completes
    // after the request has been answered.
    let window_hold = lifetime.hold();
    let window_token = token.clone();
    let title = if req.title.is_empty() {
        "Select".to_string()
    } else {
        req.title.clone()
    };
    let main_thread_result = app.run_on_main_thread(move || {
        let url = format!("/?{}", query);
        let built = tauri::WebviewWindowBuilder::new(
            &app_for_window,
            window_token.clone(),
            tauri::WebviewUrl::App(url.into()),
        )
        .title(title)
        .visible(false)
        .inner_size(900.0, 560.0)
        .center()
        .decorations(false)
        .accept_first_mouse(true)
        .build();

        match built {
            Ok(window) => {
                if let Ok(native) = window.gtk_window() {
                    if let Err(error) = parent::attach(&native, &req.parent_window) {
                        log::warn!("portal: could not attach picker to source window: {error}");
                    }
                }
                // Closing the window without choosing = cancel.
                let close_token = window_token.clone();
                let window_hold = Mutex::new(Some(window_hold));
                window.on_window_event(move |event| {
                    if matches!(event, tauri::WindowEvent::Destroyed) {
                        window_hold.lock().unwrap_or_else(|p| p.into_inner()).take();
                        resolve(
                            &close_token,
                            PickerOutcome {
                                cancelled: true,
                                paths: vec![],
                            },
                        );
                    }
                });
                if let Err(error) = window.show() {
                    log::error!("portal: could not show picker: {error}");
                    resolve(
                        &window_token,
                        PickerOutcome {
                            cancelled: true,
                            paths: vec![],
                        },
                    );
                    let _ = window.destroy();
                }
            }
            Err(e) => {
                log::error!("portal: failed to create picker window: {e}");
                resolve(
                    &window_token,
                    PickerOutcome {
                        cancelled: true,
                        paths: vec![],
                    },
                );
            }
        }
    });
    if main_thread_result.is_err() {
        resolve(
            &token,
            PickerOutcome {
                cancelled: true,
                paths: vec![],
            },
        );
    }

    let outcome = rx.await.unwrap_or(PickerOutcome {
        cancelled: true,
        paths: vec![],
    });

    // Destroy rather than close: the verdict is in, and a close request
    // could be vetoed and leave a window holding the process.
    if let Some(window) = tauri::Manager::get_webview_window(app, &token) {
        let _ = window.destroy();
    }
    outcome
}

fn urlencode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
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
    app: AppHandle,
    state: Mutex<idle::IdleState>,
    connection: Mutex<Option<zbus::Connection>>,
    timeout: Duration,
}

/// Held for the whole of one portal request, or for one picker window's life.
struct RequestHold(Arc<Lifetime>);

impl Drop for RequestHold {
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

    fn hold(self: &Arc<Self>) -> RequestHold {
        self.state().hold();
        RequestHold(self.clone())
    }

    fn apply(self: &Arc<Self>, effect: idle::Effect) {
        match effect {
            idle::Effect::Nothing => {}
            idle::Effect::ArmTimer { generation, delay } => {
                let lifetime = self.clone();
                tauri::async_runtime::spawn(async move {
                    tokio::time::sleep(delay).await;
                    let effect = lifetime.state().timer_elapsed(generation);
                    lifetime.apply(effect);
                });
            }
            idle::Effect::ReleaseName => {
                let lifetime = self.clone();
                tauri::async_runtime::spawn(async move {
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
                tauri::async_runtime::spawn(async move {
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
                    lifetime.app.exit(0);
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
/// end (`tests/portal_lifecycle.rs`); release builds always use the default.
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

/// Requests can reach the interface before Tauri has started; they wait for
/// the lifetime `start_portal_service` publishes. `None` until then.
type Started = tokio::sync::watch::Receiver<Option<Arc<Lifetime>>>;

struct FileChooserBackend {
    started: Started,
}

impl FileChooserBackend {
    /// `None` only if the process is ending without Tauri ever starting.
    async fn lifetime(&self) -> Option<Arc<Lifetime>> {
        let mut started = self.started.clone();
        let published = started.wait_for(Option::is_some).await.ok()?;
        published.clone()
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
        let Some(lifetime) = self.lifetime().await else {
            return (RESPONSE_OTHER, HashMap::new());
        };
        let _hold = lifetime.hold();
        let req = PickerRequest {
            parent_window,
            mode: "open",
            title,
            multiple: opt_bool(&options, "multiple"),
            directory: opt_bool(&options, "directory"),
            current_folder: opt_path_bytes(&options, "current_folder"),
            current_name: None,
        };
        outcome_to_reply(run_picker(&lifetime.app, &lifetime, req).await)
    }

    async fn save_file(
        &self,
        _handle: ObjectPath<'_>,
        _app_id: String,
        parent_window: String,
        title: String,
        options: HashMap<String, OwnedValue>,
    ) -> (u32, HashMap<String, OwnedValue>) {
        let Some(lifetime) = self.lifetime().await else {
            return (RESPONSE_OTHER, HashMap::new());
        };
        let _hold = lifetime.hold();
        let req = PickerRequest {
            parent_window,
            mode: "save",
            title,
            multiple: false,
            directory: false,
            current_folder: opt_path_bytes(&options, "current_folder"),
            current_name: opt_string(&options, "current_name"),
        };
        outcome_to_reply(run_picker(&lifetime.app, &lifetime, req).await)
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

/// The portal bus name, owned and served before Tauri starts.
pub struct ClaimedName {
    connection: zbus::Connection,
    started: tokio::sync::watch::Sender<Option<Arc<Lifetime>>>,
}

/// Own the portal bus name before `tauri::Builder::build` (#1995).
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
/// Call it after the process's environment is final: serving spawns the async
/// runtime's worker threads, and environment writes are unsound once other
/// threads run.
pub fn claim_bus_name() -> zbus::Result<ClaimedName> {
    let (started, receiver) = tokio::sync::watch::channel(None);
    let backend = FileChooserBackend { started: receiver };
    let connection = tauri::async_runtime::block_on(serve(backend))?;
    Ok(ClaimedName {
        connection,
        started,
    })
}

/// Serve requests on the claimed name until the service has been idle for its
/// timeout. Called from setup() when running with --file-chooser-portal.
pub fn start_portal_service(app: &AppHandle, claimed: ClaimedName) {
    log::info!("portal: serving FileChooser as {PORTAL_BUS_NAME}");
    let lifetime = Arc::new(Lifetime {
        app: app.clone(),
        state: Mutex::new(idle::IdleState::new()),
        connection: Mutex::new(Some(claimed.connection)),
        timeout: idle_timeout(),
    });
    // Armed before requests that waited for startup are admitted, so their
    // holds defer this first timer exactly as later requests do.
    let effect = lifetime.state().serving(lifetime.timeout);
    lifetime.apply(effect);
    claimed.started.send_replace(Some(lifetime));
}

#[cfg(test)]
mod tests {
    use super::*;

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

        // Empty / missing degrade to None.
        options.insert("empty".to_string(), val(Value::from(b"\0".to_vec())));
        assert_eq!(opt_path_bytes(&options, "empty"), None);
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
    }

    #[test]
    fn successful_outcomes_carry_uris() {
        let (code, results) = outcome_to_reply(PickerOutcome {
            cancelled: false,
            paths: vec!["/tmp/chosen.txt".into()],
        });
        assert_eq!(code, RESPONSE_SUCCESS);
        let value = results.get("uris").expect("uris present");
        let uris = Vec::<String>::try_from(value.try_clone().unwrap()).unwrap();
        assert_eq!(uris, vec!["file:///tmp/chosen.txt"]);
    }
}
