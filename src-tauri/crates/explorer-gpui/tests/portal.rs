#![cfg(target_os = "linux")]
//! The shell as the FileChooser portal backend (`--file-chooser-portal`,
//! `ui::portal`), on private session buses only, never the user's.
//!
//! - The host in process: each test runs again inside `dbus-run-session`
//!   with a bus config that can activate nothing ([`on_private_bus`]),
//!   claims the portal name there, serves it with a headless app and calls
//!   it as a portal frontend would. A request opens a picker whose answer
//!   is the reply; the service lives while a picker window is open.
//! - The binary: `explorer-gpui --file-chooser-portal` headless (no display
//!   in its environment, `ZED_HEADLESS`) on a private `dbus-daemon` with
//!   private XDG homes, as the app's `src-tauri/tests/portal_lifecycle.rs`
//!   runs the WebView binary: it owns the name before GPUI starts (#1995),
//!   exits once idle (#1427) and exits 1 when it cannot own the name.

mod common;

use std::collections::HashMap;
use std::future::Future;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use explorer_gpui::domain::wire;
use explorer_gpui::ui::app_state::AppState;
use futures::FutureExt as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, TestAppContext};
use zbus::zvariant::{ObjectPath, OwnedValue, Value};

const NAME: &str = "org.freedesktop.impl.portal.desktop.tauri_explorer";
const PATH: &str = "/org/freedesktop/portal/desktop";
const INTERFACE: &str = "org.freedesktop.impl.portal.FileChooser";
const SUCCESS: u32 = 0;
const CANCELLED: u32 = 1;

/// The idle delay both kinds of test run with (debug builds read it from
/// `TAURI_EXPLORER_PORTAL_IDLE_MS`).
const IDLE: Duration = Duration::from_millis(1500);
/// Debug-build cold start and exit under a loaded host.
const PATIENCE: Duration = Duration::from_secs(60);

/// A bus that only routes: no service directory, so nothing installed on
/// this machine (a real portal, the user's backend) can be activated.
const BUS_CONFIG: &str = r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:tmpdir=/tmp</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
"#;

// ─── The client side: a portal frontend's calls ─────────────────────────────

type Reply = (u32, HashMap<String, OwnedValue>);

fn request_path(n: u32) -> ObjectPath<'static> {
    ObjectPath::try_from(format!("{PATH}/request/1_1/t{n}")).unwrap()
}

/// `current_folder` as the frontend sends it: NUL-terminated bytes.
fn folder_option(folder: &Path) -> Value<'static> {
    let mut bytes = folder.as_os_str().as_encoded_bytes().to_vec();
    bytes.push(0);
    Value::from(bytes)
}

async fn call(bus: &zbus::Connection, method: &str, n: u32, folder: Option<&Path>) -> Reply {
    let mut options: HashMap<&str, Value> = HashMap::new();
    if let Some(folder) = folder {
        options.insert("current_folder", folder_option(folder));
    }
    let reply = bus
        .call_method(
            Some(NAME),
            PATH,
            Some(INTERFACE),
            method,
            &(request_path(n), "org.example.Test", "", "Pick", options),
        )
        .await
        .unwrap();
    reply.body().deserialize().unwrap()
}

fn uris(reply: &Reply) -> Vec<String> {
    reply.1.get("uris").map_or_else(Vec::new, |value| {
        Vec::<String>::try_from(value.try_clone().unwrap()).unwrap()
    })
}

async fn owned(bus: &zbus::Connection) -> bool {
    zbus::fdo::DBusProxy::new(bus)
        .await
        .unwrap()
        .name_has_owner(NAME.try_into().unwrap())
        .await
        .unwrap()
}

// ─── The host in process, on a private bus ──────────────────────────────────

const INNER: &str = "EXPLORER_GPUI_PORTAL_TEST_BUS";

/// Whether this is the run of `test` inside a private session bus. The
/// first run starts that one (`dbus-run-session` with [`BUS_CONFIG`], an
/// environment holding no display or bus of the user's) and checks it
/// passed; it never touches a bus itself.
fn on_private_bus(test: &str) -> bool {
    if std::env::var(INNER).as_deref() == Ok("1") {
        assert!(
            std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some(),
            "dbus-run-session names the private bus"
        );
        return true;
    }
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("bus.conf");
    std::fs::write(&config, BUS_CONFIG).unwrap();
    let out = Command::new("dbus-run-session")
        .arg(format!("--config-file={}", config.display()))
        .arg("--")
        .arg(std::env::current_exe().unwrap())
        .args([test, "--exact", "--nocapture", "--test-threads=1"])
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", dir.path())
        .env(INNER, "1")
        .env(
            "TAURI_EXPLORER_PORTAL_IDLE_MS",
            IDLE.as_millis().to_string(),
        )
        .output()
        .expect("dbus-run-session runs");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success() && stdout.contains("1 passed"),
        "{test} on a private bus: {}\n{stdout}\n{}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    false
}

struct Served {
    root: PathBuf,
    _dir: tempfile::TempDir,
    bus: zbus::Connection,
}

/// A headless app serving the portal name it claimed on this run's bus,
/// over a folder holding `a.txt`, `b.txt` and `sub/`.
fn serve(cx: &mut TestAppContext) -> Served {
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    std::fs::create_dir(root.join("sub")).unwrap();
    for f in ["a.txt", "b.txt"] {
        std::fs::write(root.join(f), f).unwrap();
    }
    cx.executor().allow_parking();
    cx.update(|cx| {
        let mut state = AppState::new(None);
        state.blocking = explorer_gpui::ui::app_state::BlockingPool::Executor;
        state.home = wire::to_wire(&root);
        state.watcher = std::rc::Rc::new(explorer_gpui::model::watch::ManualWatcher::default());
        explorer_gpui::ui::init(state, cx);
        cx.set_reduce_motion(true);
    });
    let claimed = block_on(explorer_platform::portal::claim_bus_name()).expect("the name is ours");
    let host = cx.update(explorer_gpui::ui::portal::serve);
    explorer_platform::portal::start_portal_service(host, claimed);
    let bus = block_on(zbus::Connection::session()).unwrap();
    Served {
        root,
        _dir: dir,
        bus,
    }
}

/// Runs `future` to completion on the platform runtime (zbus needs Tokio).
fn block_on<F>(future: F) -> F::Output
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    futures::executor::block_on(explorer_gpui::model::platform::spawn(future))
}

/// `future`, started on the platform runtime, polled while the app runs.
type Pending<T> = Pin<Box<dyn Future<Output = T> + Send>>;

fn start<F>(future: F) -> Pending<F::Output>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    Box::pin(explorer_gpui::model::platform::spawn(future))
}

/// Runs the app (scheduler and frames of every window) until `done`.
fn run_until<T>(
    cx: &mut TestAppContext,
    what: &str,
    mut done: impl FnMut(&mut TestAppContext) -> Option<T>,
) -> T {
    let deadline = Instant::now() + PATIENCE;
    loop {
        cx.run_until_parked();
        for handle in cx.windows() {
            let _ = cx.update_window(handle, |_, w, cx| {
                w.simulate_next_frame(cx);
                w.render_frame(cx)
            });
        }
        if let Some(value) = done(cx) {
            return value;
        }
        assert!(Instant::now() < deadline, "never: {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn answer<T>(cx: &mut TestAppContext, pending: &mut Pending<T>) -> T {
    run_until(cx, "the reply", |_| pending.as_mut().now_or_never())
}

/// The picker windows open now.
fn pickers(cx: &mut TestAppContext) -> Vec<AnyWindowHandle> {
    cx.windows()
}

fn wait_for_pickers(cx: &mut TestAppContext, count: usize) -> Vec<AnyWindowHandle> {
    run_until(cx, "the pickers", |cx| {
        let open = pickers(cx);
        (open.len() == count).then_some(open)
    })
}

fn picker_folder(cx: &mut TestAppContext, handle: AnyWindowHandle) -> String {
    let ws = cx
        .update(|cx| explorer_gpui::ui::workspace_of(handle, cx))
        .expect("a picker workspace");
    ws.read_with(cx, |ws, cx| {
        ws.active_pane().read(cx).state.path().to_string()
    })
}

fn double_click(cx: &mut TestAppContext, handle: AnyWindowHandle, path: &Path) {
    let id = format!("entry-{}", wire::to_wire(path));
    cx.update_window(handle, |_, w, cx| w.double_click(id, cx))
        .unwrap();
}

fn click(cx: &mut TestAppContext, handle: AnyWindowHandle, id: &'static str) {
    cx.update_window(handle, |_, w, cx| w.click(id, cx))
        .unwrap();
}

fn is_owned(served: &Served) -> bool {
    let bus = served.bus.clone();
    block_on(async move { owned(&bus).await })
}

fn file_uri(path: &Path) -> String {
    url::Url::from_file_path(path).unwrap().to_string()
}

/// An OpenFile request opens a picker in its folder, and the file the
/// user picks there is the portal's reply.
#[gpui_kit::test]
fn a_request_opens_a_picker_whose_choice_is_the_reply(cx: &mut TestAppContext) {
    if !on_private_bus("a_request_opens_a_picker_whose_choice_is_the_reply") {
        return;
    }
    let served = serve(cx);
    let (bus, root) = (served.bus.clone(), served.root.clone());
    let mut reply = start(async move { call(&bus, "OpenFile", 1, Some(&root)).await });
    let [picker] = wait_for_pickers(cx, 1)[..] else {
        unreachable!()
    };
    assert_eq!(picker_folder(cx, picker), wire::to_wire(&served.root));
    double_click(cx, picker, &served.root.join("a.txt"));
    let reply = answer(cx, &mut reply);
    assert_eq!(reply.0, SUCCESS);
    assert_eq!(uris(&reply), [file_uri(&served.root.join("a.txt"))]);
    run_until(cx, "the picker closes", |cx| {
        pickers(cx).is_empty().then_some(())
    });
}

/// Cancel, and closing the picker window, each reply cancelled; SaveFile
/// opens a picker too.
#[gpui_kit::test]
fn cancelling_or_closing_the_picker_replies_cancelled(cx: &mut TestAppContext) {
    if !on_private_bus("cancelling_or_closing_the_picker_replies_cancelled") {
        return;
    }
    let served = serve(cx);
    for (n, method) in [(1, "OpenFile"), (2, "SaveFile")] {
        let (bus, root) = (served.bus.clone(), served.root.clone());
        let mut reply = start(async move { call(&bus, method, n, Some(&root)).await });
        let [picker] = wait_for_pickers(cx, 1)[..] else {
            unreachable!()
        };
        if n == 1 {
            click(cx, picker, "picker-cancel");
        } else {
            cx.update_window(picker, |_, w, _| w.remove_window())
                .unwrap();
        }
        let reply = answer(cx, &mut reply);
        assert_eq!(reply.0, CANCELLED, "{method}");
        assert!(uris(&reply).is_empty());
    }
}

/// Two requests in flight open two pickers, each answering its own.
#[gpui_kit::test]
fn two_requests_get_two_pickers_and_their_own_answers(cx: &mut TestAppContext) {
    if !on_private_bus("two_requests_get_two_pickers_and_their_own_answers") {
        return;
    }
    let served = serve(cx);
    let (bus, root) = (served.bus.clone(), served.root.clone());
    let mut first = start(async move { call(&bus, "OpenFile", 1, Some(&root)).await });
    wait_for_pickers(cx, 1);
    let (bus, sub) = (served.bus.clone(), served.root.join("sub"));
    let mut second = start(async move { call(&bus, "OpenFile", 2, Some(&sub)).await });
    let open = wait_for_pickers(cx, 2);
    let in_sub = wire::to_wire(&served.root.join("sub"));
    let (in_root, in_sub): (Vec<_>, Vec<_>) = open
        .into_iter()
        .partition(|&handle| picker_folder(cx, handle) != in_sub);
    let (in_root, in_sub) = (in_root[0], in_sub[0]);
    click(cx, in_sub, "picker-cancel");
    let second = answer(cx, &mut second);
    assert_eq!(second.0, CANCELLED);
    assert!(
        first.as_mut().now_or_never().is_none(),
        "the other request is still open"
    );
    double_click(cx, in_root, &served.root.join("b.txt"));
    let first = answer(cx, &mut first);
    assert_eq!(uris(&first), [file_uri(&served.root.join("b.txt"))]);
}

/// The service keeps its name while a picker window is open, however long
/// past the idle delay, and gives it up (to exit) once the window is gone
/// and it has been idle.
#[gpui_kit::test]
fn an_open_picker_keeps_the_service_and_it_leaves_once_idle(cx: &mut TestAppContext) {
    if !on_private_bus("an_open_picker_keeps_the_service_and_it_leaves_once_idle") {
        return;
    }
    let served = serve(cx);
    let (bus, root) = (served.bus.clone(), served.root.clone());
    let mut reply = start(async move { call(&bus, "OpenFile", 1, Some(&root)).await });
    let [picker] = wait_for_pickers(cx, 1)[..] else {
        unreachable!()
    };
    let open_until = Instant::now() + IDLE * 3;
    run_until(cx, "three idle delays", |_| {
        (Instant::now() > open_until).then_some(())
    });
    assert!(is_owned(&served), "an open picker holds the service");
    click(cx, picker, "picker-cancel");
    assert_eq!(answer(cx, &mut reply).0, CANCELLED);
    run_until(cx, "the name released", |_| {
        (!is_owned(&served)).then_some(())
    });
}

// ─── The binary, headless, on a private bus ─────────────────────────────────

struct Owned(Child);

impl Drop for Owned {
    fn drop(&mut self) {
        // Only this child, by its own handle.
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Session {
    _daemon: Owned,
    address: String,
    dir: tempfile::TempDir,
}

/// xdg-desktop-portal still starting: activatable, never answering
/// (`portal_lifecycle.rs`' stand-in).
const STARTING_FRONTEND_SERVICE: &str = "[D-BUS Service]
Name=org.freedesktop.portal.Desktop
Exec=/bin/sh -c 'exec sleep 60'
";

fn session(frontend: Option<&str>) -> Session {
    let dir = tempfile::tempdir().unwrap();
    for sub in ["config", "data", "cache", "state", "runtime", "home"] {
        std::fs::create_dir(dir.path().join(sub)).unwrap();
    }
    std::fs::set_permissions(
        dir.path().join("runtime"),
        std::os::unix::fs::PermissionsExt::from_mode(0o700),
    )
    .unwrap();
    let config = match frontend {
        None => BUS_CONFIG.to_owned(),
        Some(service) => {
            let services = dir.path().join("services");
            std::fs::create_dir(&services).unwrap();
            std::fs::write(
                services.join("org.freedesktop.portal.Desktop.service"),
                service,
            )
            .unwrap();
            BUS_CONFIG.replace(
                "</busconfig>",
                &format!(
                    "  <servicedir>{}</servicedir>\n</busconfig>",
                    services.display()
                ),
            )
        }
    };
    let config_path = dir.path().join("bus.conf");
    std::fs::write(&config_path, config).unwrap();
    let mut daemon = Command::new("dbus-daemon")
        .arg(format!("--config-file={}", config_path.display()))
        .args(["--nofork", "--print-address=1"])
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut address = String::new();
    BufReader::new(daemon.stdout.take().unwrap())
        .read_line(&mut address)
        .unwrap();
    Session {
        _daemon: Owned(daemon),
        address: address.trim().to_owned(),
        dir,
    }
}

impl Session {
    /// The binary in portal mode, with nothing of the user's in its
    /// environment: no display (GPUI starts headless), this bus, private
    /// homes.
    fn portal(&self) -> Owned {
        let mut portal = self.portal_command();
        Owned(portal.env("ZED_HEADLESS", "1").spawn().unwrap())
    }

    fn portal_command(&self) -> Command {
        let root = self.dir.path();
        let mut command = Command::new(env!("CARGO_BIN_EXE_explorer-gpui"));
        command
            .arg("--file-chooser-portal")
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", root.join("home"))
            .env("DBUS_SESSION_BUS_ADDRESS", &self.address)
            .env("XDG_CONFIG_HOME", root.join("config"))
            .env("XDG_DATA_HOME", root.join("data"))
            .env("XDG_CACHE_HOME", root.join("cache"))
            .env("XDG_STATE_HOME", root.join("state"))
            .env("XDG_RUNTIME_DIR", root.join("runtime"))
            .env(
                "TAURI_EXPLORER_PORTAL_IDLE_MS",
                IDLE.as_millis().to_string(),
            )
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        command
    }

    async fn bus(&self) -> zbus::Connection {
        zbus::connection::Builder::address(self.address.as_str())
            .unwrap()
            .build()
            .await
            .unwrap()
    }
}

async fn wait_owned(bus: &zbus::Connection, portal: &mut Owned, within: Duration) {
    let deadline = Instant::now() + within;
    while !owned(bus).await {
        assert!(
            portal.0.try_wait().unwrap().is_none(),
            "the portal exited before owning {NAME}"
        );
        assert!(
            Instant::now() < deadline,
            "the portal did not own {NAME} within {within:?}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn exit_within(portal: &mut Owned, limit: Duration) -> ExitStatus {
    let deadline = Instant::now() + limit;
    loop {
        if let Some(status) = portal.0.try_wait().unwrap() {
            return status;
        }
        assert!(Instant::now() < deadline, "the portal is still running");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// With nothing to serve the binary releases its name and exits 0,
/// leaving the profile's `gpui-state.json` alone: the profile's own
/// instance may be running beside it.
#[tokio::test]
async fn an_idle_portal_releases_its_name_and_exits() {
    let session = session(None);
    let bus = session.bus().await;
    let mut portal = session.portal();
    wait_owned(&bus, &mut portal, PATIENCE).await;
    let status = exit_within(&mut portal, PATIENCE).await;
    assert!(status.success(), "{status}");
    assert!(!owned(&bus).await);
    let state = session
        .dir
        .path()
        .join("config/tauri-explorer/gpui-state.json");
    assert!(!state.exists(), "the portal wrote {}", state.display());
}

/// A request sent as soon as the name appears waits for the app to start
/// and is answered (SaveFiles: refused without a picker), and the process
/// still exits once idle.
#[tokio::test]
async fn a_request_sent_as_the_name_appears_is_answered() {
    let session = session(None);
    let bus = session.bus().await;
    let mut portal = session.portal();
    wait_owned(&bus, &mut portal, PATIENCE).await;
    let reply = tokio::time::timeout(PATIENCE, call(&bus, "SaveFiles", 1, None))
        .await
        .expect("answered once the app started");
    assert_eq!(reply.0, CANCELLED);
    let status = exit_within(&mut portal, PATIENCE).await;
    assert!(status.success(), "{status}");
}

/// An OpenFile request's picker window (headless here, as the test asks)
/// keeps the binary serving past the idle delay.
#[tokio::test]
async fn an_open_picker_keeps_the_binary_serving() {
    let session = session(None);
    let bus = session.bus().await;
    let mut portal = session.portal();
    wait_owned(&bus, &mut portal, PATIENCE).await;
    let request = tokio::spawn({
        let bus = bus.clone();
        async move { call(&bus, "OpenFile", 1, None).await }
    });
    tokio::time::sleep(IDLE * 4).await;
    assert!(portal.0.try_wait().unwrap().is_none(), "still serving");
    assert!(owned(&bus).await);
    assert!(!request.is_finished(), "the picker has not answered");
    request.abort();
}

/// A second backend cannot own the name: it exits 1 at once instead of
/// queueing behind the first, which keeps serving.
#[tokio::test]
async fn a_backend_that_cannot_own_the_name_exits_1() {
    let session = session(None);
    let bus = session.bus().await;
    let mut first = session.portal();
    wait_owned(&bus, &mut first, PATIENCE).await;
    let mut second = session.portal();
    let status = exit_within(&mut second, PATIENCE).await;
    assert_eq!(status.code(), Some(1), "{status}");
    assert!(
        first.0.try_wait().unwrap().is_none(),
        "the first still serves"
    );
}

/// #1995: the name is owned while the portal frontend is still starting,
/// well inside the 25 s activation timeout a backend that asked the
/// frontend first would wait out.
#[tokio::test]
async fn the_name_is_owned_while_the_portal_frontend_is_still_starting() {
    let session = session(Some(STARTING_FRONTEND_SERVICE));
    let bus = session.bus().await;
    let mut portal = session.portal();
    wait_owned(&bus, &mut portal, Duration::from_secs(12)).await;
}

/// Without a display (and without asking for headless) no picker could be
/// seen: the backend exits 1 without taking the name, rather than hold a
/// requester on a picker nobody sees.
#[tokio::test]
async fn a_backend_without_a_display_exits_without_the_name() {
    let session = session(None);
    let bus = session.bus().await;
    let mut portal = Owned(session.portal_command().spawn().unwrap());
    let status = exit_within(&mut portal, PATIENCE).await;
    assert_eq!(status.code(), Some(1), "{status}");
    assert!(!owned(&bus).await);
}
