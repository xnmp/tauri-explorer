//! A scripted host text service for the AI suites: it records every call
//! (caller, request, owner checks) and answers from a script, so no test
//! reaches a provider, the OS keyring or a real `ai-connections.json`.
#![allow(dead_code)] // Each suite uses part of it.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use explorer_gpui::model::ai::{
    AgentRequest, AiError, Check, Described, OwnerCheck, Reply, Secret, TextRequest, TextService,
};
use explorer_platform::ai::domain::AGENT_MAX_CONCURRENT;
use futures::channel::oneshot;
use serde_json::{json, Value};

/// One recorded `generate`.
#[derive(Clone)]
pub struct Generated {
    pub caller: String,
    pub request: TextRequest,
    pub owner: OwnerCheck,
}

/// One recorded `run_agent`.
#[derive(Clone)]
pub struct Ran {
    pub caller: String,
    pub request: AgentRequest,
    pub owner: OwnerCheck,
}

#[derive(Default)]
pub struct Inner {
    pub available: bool,
    pub unavailable_reason: Option<String>,
    pub revision: u64,
    /// Answers for `generate`, in order; empty answers "{}".
    pub replies: VecDeque<Result<String, AiError>>,
    /// While set, `generate` waits for the test to answer it.
    pub hold: bool,
    pub held: Vec<oneshot::Sender<Result<String, AiError>>>,
    pub generated: Vec<Generated>,
    /// Folder-agent jobs; they share `replies`, `hold` and `held`.
    pub ran: Vec<Ran>,
    /// Whether a CLI connection can run agent jobs.
    pub agent_available: bool,
    pub cancelled: Vec<(String, String)>,
    pub cancelled_callers: Vec<String>,
    pub describes: usize,
    /// The stored configuration and the credentials set, by profile.
    pub configuration: Value,
    pub credentials: Vec<(String, String)>,
    pub saves: Vec<Value>,
}

#[derive(Clone, Default)]
pub struct Scripted(pub Arc<Mutex<Inner>>);

impl Scripted {
    pub fn available() -> Self {
        let s = Self::default();
        {
            let mut inner = s.0.lock().unwrap();
            inner.available = true;
            inner.agent_available = true;
            inner.revision = 3;
            inner.configuration = json!({
                "schemaVersion": 1, "revision": 3, "enabled": true,
                "defaultProfileId": "local",
                "profiles": [{
                    "id": "local", "name": "Local", "model": "m", "timeoutMs": 45000,
                    "transport": "openai-chat-completions",
                    "baseUrl": "http://127.0.0.1:9/v1", "allowInsecureHttp": false,
                    "credential": {"kind": "none"}
                }]
            });
        }
        s
    }

    pub fn reply(&self, text: &str) {
        self.0.lock().unwrap().replies.push_back(Ok(text.into()));
    }

    pub fn fail(&self, code: &str, message: &str) {
        self.0
            .lock()
            .unwrap()
            .replies
            .push_back(Err(AiError::new(code, message)));
    }

    pub fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.0.lock().unwrap()
    }

    pub fn generated(&self) -> Vec<Generated> {
        self.lock().generated.clone()
    }

    pub fn ran(&self) -> Vec<Ran> {
        self.lock().ran.clone()
    }

    /// Answers the oldest held request.
    pub fn release(&self, answer: Result<String, AiError>) {
        let tx = self.lock().held.remove(0);
        let _ = tx.send(answer);
    }
}

fn ready<T: Send + 'static>(value: Result<T, AiError>) -> Reply<T> {
    Box::pin(async move { value })
}

impl TextService for Scripted {
    fn describe(&self, _owner: OwnerCheck) -> Reply<Described> {
        let mut inner = self.lock();
        inner.describes += 1;
        ready(Ok(Described {
            enabled: true,
            available: inner.available,
            revision: inner.revision,
            profile: inner.available.then(|| "local".into()),
            error: inner
                .unavailable_reason
                .as_ref()
                .map(|r| AiError::new("not_configured", r)),
        }))
    }

    fn generate(&self, caller: String, owner: OwnerCheck, request: TextRequest) -> Reply<String> {
        let mut inner = self.lock();
        inner.generated.push(Generated {
            caller,
            request,
            owner,
        });
        if inner.hold {
            let (tx, rx) = oneshot::channel();
            inner.held.push(tx);
            return Box::pin(async move {
                rx.await
                    .unwrap_or_else(|_| Err(AiError::new("cancelled", "dropped")))
            });
        }
        let answer = inner.replies.pop_front().unwrap_or_else(|| Ok("{}".into()));
        ready(answer)
    }

    fn describe_agent(&self, _owner: OwnerCheck) -> Reply<bool> {
        ready(Ok(self.lock().agent_available))
    }

    fn run_agent(&self, caller: String, owner: OwnerCheck, request: AgentRequest) -> Reply<String> {
        let mut inner = self.lock();
        inner.ran.push(Ran {
            caller,
            request,
            owner,
        });
        // The platform's per-caller limit: 2 running plus 4 queued.
        if inner.hold && inner.held.len() >= AGENT_MAX_CONCURRENT + 4 {
            return ready(Err(AiError::new(
                "capacity_reached",
                "Text service queue is full for this caller",
            )));
        }
        if inner.hold {
            let (tx, rx) = oneshot::channel();
            inner.held.push(tx);
            return Box::pin(async move {
                rx.await
                    .unwrap_or_else(|_| Err(AiError::new("cancelled", "dropped")))
            });
        }
        let answer = inner.replies.pop_front().unwrap_or_else(|| Ok("{}".into()));
        ready(answer)
    }

    fn cancel(&self, caller: &str, request_id: &str) -> bool {
        self.lock()
            .cancelled
            .push((caller.into(), request_id.into()));
        true
    }

    fn cancel_caller(&self, caller: &str) {
        self.lock().cancelled_callers.push(caller.into());
    }

    fn read(&self) -> Reply<Value> {
        ready(Ok(self.lock().configuration.clone()))
    }

    fn save(&self, configuration: Value, expected_revision: u64) -> Reply<Value> {
        let mut inner = self.lock();
        if expected_revision != inner.revision {
            return ready(Err(AiError::new(
                "conflict",
                "AI configuration changed; reload and retry",
            )));
        }
        inner.revision += 1;
        let mut saved = configuration;
        saved["revision"] = json!(inner.revision);
        inner.saves.push(saved.clone());
        inner.configuration = saved.clone();
        ready(Ok(saved))
    }

    fn set_credential(&self, profile: String, key: Secret, expected_revision: u64) -> Reply<Value> {
        let mut inner = self.lock();
        if expected_revision != inner.revision {
            return ready(Err(AiError::new("conflict", "AI configuration changed")));
        }
        inner.credentials.push((profile.clone(), key.expose()));
        inner.revision += 1;
        let revision = inner.revision;
        let mut config = inner.configuration.clone();
        config["revision"] = json!(revision);
        if let Some(profiles) = config["profiles"].as_array_mut() {
            for p in profiles.iter_mut().filter(|p| p["id"] == profile) {
                p["credential"] = json!({"kind": "secret", "id": "s1"});
                p["hasCredential"] = json!(true);
            }
        }
        inner.configuration = config.clone();
        ready(Ok(config))
    }

    fn clear_credential(&self, profile: String, expected_revision: u64) -> Reply<Value> {
        let mut inner = self.lock();
        if expected_revision != inner.revision {
            return ready(Err(AiError::new("conflict", "AI configuration changed")));
        }
        inner.credentials.retain(|(p, _)| *p != profile);
        inner.revision += 1;
        let revision = inner.revision;
        let mut config = inner.configuration.clone();
        config["revision"] = json!(revision);
        if let Some(profiles) = config["profiles"].as_array_mut() {
            for p in profiles.iter_mut().filter(|p| p["id"] == profile) {
                p["credential"] = json!({"kind": "none"});
                p["hasCredential"] = json!(false);
            }
        }
        inner.configuration = config.clone();
        ready(Ok(config))
    }

    fn check(&self, _profile: String) -> Reply<Check> {
        ready(Ok(Check {
            available: true,
            error: None,
        }))
    }

    fn test(
        &self,
        caller: String,
        _profile: String,
        request_id: String,
        _expected_revision: u64,
        owner: OwnerCheck,
    ) -> Reply<String> {
        self.generate(
            caller,
            owner,
            TextRequest {
                request_id,
                instructions: "test".into(),
                input: "Connection test".into(),
                max_output_tokens: 16,
                expected_revision: None,
            },
        )
    }
}

/// A window over a temp folder with `files` (and `dirs`), the scripted
/// text service installed and `configure` applied to the state.
pub struct Fixture {
    pub _dir: tempfile::TempDir,
    pub root: std::path::PathBuf,
    pub handle: gpui_kit::AnyWindowHandle,
    pub ws: gpui_kit::Entity<explorer_gpui::ui::workspace::WorkspaceView>,
    pub ai: Scripted,
}

pub fn fixture(
    cx: &mut gpui_kit::TestAppContext,
    ai: Scripted,
    files: &[&str],
    dirs: &[&str],
    configure: impl FnOnce(&mut explorer_gpui::ui::app_state::AppState),
) -> Fixture {
    use gpui_kit::{px, size, AppContext as _, Bounds, Point, WindowBounds, WindowOptions};
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    for f in files {
        std::fs::write(root.join(f), format!("contents of {f}")).unwrap();
    }
    for d in dirs {
        std::fs::create_dir_all(root.join(d)).unwrap();
    }
    let start = explorer_gpui::domain::wire::to_wire(&root);
    cx.executor().allow_parking();
    let service = ai.clone();
    let (handle, ws) = cx.update(|cx| {
        let mut state = explorer_gpui::ui::app_state::AppState::new(None);
        state.settings.new_tab_home = false;
        state.blocking = explorer_gpui::ui::app_state::BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = std::rc::Rc::new(explorer_gpui::model::watch::ManualWatcher::default());
        state.ai = Arc::new(service);
        configure(&mut state);
        explorer_gpui::ui::init(state, cx);
        cx.set_reduce_motion(true);
        let bounds = Bounds {
            origin: Point::default(),
            size: size(px(1200.), px(800.)),
        };
        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            ..Default::default()
        };
        gpui_kit::open_window(opts, cx, move |w, cx| {
            cx.new(|cx| explorer_gpui::ui::workspace::WorkspaceView::new(start, w, cx))
        })
        .expect("window")
    });
    let fx = Fixture {
        _dir: dir,
        root,
        handle,
        ws,
        ai,
    };
    super::settle(cx, fx.handle, 3);
    fx
}

impl Fixture {
    pub fn path(&self, name: &str) -> String {
        super::wire(&self.root.join(name))
    }

    pub fn settle(&self, cx: &mut gpui_kit::TestAppContext) {
        super::settle(cx, self.handle, 3);
    }

    pub fn keys(&self, cx: &mut gpui_kit::TestAppContext, keystrokes: &str) {
        cx.simulate_keystrokes(self.handle, keystrokes);
        self.settle(cx);
    }

    pub fn with_window<R>(
        &self,
        cx: &mut gpui_kit::TestAppContext,
        f: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App) -> R,
    ) -> R {
        use gpui_kit::AppContext as _;
        cx.update_window(self.handle, |_, w, cx| f(w, cx)).unwrap()
    }

    pub fn toasts(
        &self,
        cx: &mut gpui_kit::TestAppContext,
    ) -> Vec<(explorer_gpui::domain::toast::ToastKind, String)> {
        self.ws.read_with(cx, |ws, _| ws.toasts())
    }

    /// The texts drawn under element `scope`.
    pub fn texts_in(
        &self,
        cx: &mut gpui_kit::TestAppContext,
        scope: impl Into<gpui_kit::ElementId>,
    ) -> Vec<String> {
        let want: gpui_kit::ElementId = scope.into();
        self.with_window(cx, |w, _| {
            gpui_kit::base::test_support::texts(w)
                .into_iter()
                .filter(|t| t.path().contains(&want))
                .map(|t| t.text().to_string())
                .collect()
        })
    }

    /// The index of the menu row labelled `label` under `scope` (the file
    /// menu's `popup-menu` or the `ai-submenu`).
    pub fn menu_row(&self, cx: &mut gpui_kit::TestAppContext, scope: &str, label: &str) -> usize {
        let want = gpui_kit::ElementId::from(gpui_kit::SharedString::from(scope.to_string()));
        self.with_window(cx, |w, _| {
            gpui_kit::base::test_support::texts(w)
                .into_iter()
                .filter(|t| t.path().contains(&want) && t.text() == label)
                .find_map(|t| {
                    t.path().iter().rev().find_map(|id| match id {
                        gpui_kit::ElementId::NamedInteger(name, ix)
                            if name.as_ref() == "menu-row" || name.as_ref() == "submenu-row" =>
                        {
                            Some(*ix as usize)
                        }
                        _ => None,
                    })
                })
                .unwrap_or_else(|| panic!("no {label:?} row under {scope}"))
        })
    }

    /// Right-clicks entry `name`.
    pub fn right_click(&self, cx: &mut gpui_kit::TestAppContext, name: &str) {
        use gpui_kit::test::TestWindowExt as _;
        let id = format!("entry-{}", self.path(name));
        self.with_window(cx, |w, cx| w.right_click(id, cx));
        self.settle(cx);
    }

    /// Clicks the file menu's row `label`.
    pub fn menu_click(&self, cx: &mut gpui_kit::TestAppContext, label: &str) {
        use gpui_kit::test::TestWindowExt as _;
        let ix = self.menu_row(cx, "popup-menu", label);
        self.with_window(cx, |w, cx| w.within("popup-menu").click(ix, cx));
        self.settle(cx);
    }

    /// Clicks the open AI submenu's row `label`.
    pub fn submenu_click(&self, cx: &mut gpui_kit::TestAppContext, label: &str) {
        use gpui_kit::test::TestWindowExt as _;
        let ix = self.menu_row(cx, "ai-submenu", label);
        self.with_window(cx, |w, cx| {
            w.within("ai-submenu").click(("submenu-item", ix), cx)
        });
        self.settle(cx);
    }

    /// The palette's rows after typing `query` into it.
    pub fn palette(&self, cx: &mut gpui_kit::TestAppContext, query: &str) -> Vec<String> {
        if self.ws.read_with(cx, |ws, _| ws.picker().is_none()) {
            self.keys(cx, "ctrl-shift-p");
        }
        cx.simulate_input(self.handle, query);
        self.settle(cx);
        self.palette_rows(cx)
    }

    pub fn palette_rows(&self, cx: &mut gpui_kit::TestAppContext) -> Vec<String> {
        self.ws.read_with(cx, |ws, cx| {
            ws.picker()
                .map(|p| p.read(cx).item_labels())
                .unwrap_or_default()
        })
    }
}
