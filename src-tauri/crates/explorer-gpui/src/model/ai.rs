//! The shell's port to the host text service (`explorer_platform::ai`,
//! ADR 0033). [`Platform`] forwards to the shared service, as the Tauri
//! app's `src-tauri/src/ai/mod.rs` commands do; tests install a scripted
//! [`TextService`] so no test can reach a provider, the OS keyring or the
//! user's `ai-connections.json`.
//!
//! Every request names its caller (`ai::window_caller`, per window) and an
//! owner check that turns true once that window closes; the shell also
//! cancels a closed window's requests (`cancel_caller`).

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use serde_json::Value;

pub use explorer_platform::ai::OwnerCheck;

pub type Reply<T> = Pin<Box<dyn Future<Output = Result<T, AiError>> + Send>>;

/// A service failure as the user sees it: the platform's code and message.
/// Never carries a credential (the platform's messages name none).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiError {
    pub code: String,
    pub message: String,
}

impl AiError {
    pub fn new(code: &str, message: &str) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }

    pub fn cancelled(&self) -> bool {
        self.code == "cancelled"
    }
}

impl std::fmt::Display for AiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl From<explorer_platform::ai::ServiceError> for AiError {
    fn from(e: explorer_platform::ai::ServiceError) -> Self {
        Self {
            code: e.code.into(),
            message: e.message,
        }
    }
}

/// An API key on its way to the OS credential store. It is moved, never
/// cloned, and neither `Debug` nor `Display` shows it, so a log line or a
/// panic message holding one prints `Secret(..)`.
pub struct Secret(String);

impl Secret {
    pub fn new(value: String) -> Self {
        Self(value)
    }

    pub fn is_blank(&self) -> bool {
        self.0.trim().is_empty()
    }

    /// Hands the value to the credential store.
    pub fn expose(self) -> String {
        self.0
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(..)")
    }
}

/// What the default text profile can do now (`ai_text_describe`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Described {
    pub enabled: bool,
    pub available: bool,
    pub revision: u64,
    /// The profile's name, when one is the default.
    pub profile: Option<String>,
    pub error: Option<AiError>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextRequest {
    pub request_id: String,
    pub instructions: String,
    pub input: String,
    pub max_output_tokens: u32,
    /// Pins the profile the caller described; a save in between refuses it.
    pub expected_revision: Option<u64>,
}

/// One folder-agent job (`ai_agent_run`, #1884): the configured Claude Code
/// or Codex CLI starts in `folder` with read-only file tools.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentRequest {
    pub request_id: String,
    pub folder: String,
    pub instructions: String,
    pub input: String,
    pub max_output_tokens: u32,
    pub timeout_ms: u64,
}

/// A profile check (`ai_connection_check`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub available: bool,
    pub error: Option<AiError>,
}

pub trait TextService: Send + Sync {
    fn describe(&self, owner: OwnerCheck) -> Reply<Described>;
    fn generate(&self, caller: String, owner: OwnerCheck, request: TextRequest) -> Reply<String>;
    /// Whether a CLI connection can run folder-agent jobs
    /// (`ai_agent_describe`'s `available`).
    fn describe_agent(&self, owner: OwnerCheck) -> Reply<bool>;
    /// Runs one folder-agent job for `caller` ([`agent_caller`]); its reply
    /// text.
    fn run_agent(&self, caller: String, owner: OwnerCheck, request: AgentRequest) -> Reply<String>;
    fn cancel(&self, caller: &str, request_id: &str) -> bool;
    fn cancel_caller(&self, caller: &str);
    /// The configuration, credentials reduced to `hasCredential`.
    fn read(&self) -> Reply<Value>;
    fn save(&self, configuration: Value, expected_revision: u64) -> Reply<Value>;
    fn set_credential(&self, profile: String, key: Secret, expected_revision: u64) -> Reply<Value>;
    fn clear_credential(&self, profile: String, expected_revision: u64) -> Reply<Value>;
    fn check(&self, profile: String) -> Reply<Check>;
    fn test(
        &self,
        caller: String,
        profile: String,
        request_id: String,
        expected_revision: u64,
        owner: OwnerCheck,
    ) -> Reply<String>;
}

/// The shared host text service, on the platform runtime.
pub struct Platform;

fn run<T: Send + 'static>(
    work: impl Future<Output = explorer_platform::ai::domain::Result<T>> + Send + 'static,
) -> Reply<T> {
    Box::pin(async move {
        crate::model::platform::spawn(work)
            .await
            .map_err(AiError::from)
    })
}

/// A committed save's `{"revision": n}` announcement: agent jobs pinned to
/// another revision are cancelled by the platform; windows re-describe when
/// they next ask.
fn announce(_: Value) {}

impl TextService for Platform {
    fn describe(&self, owner: OwnerCheck) -> Reply<Described> {
        use explorer_platform::ai as p;
        run(async move {
            let d = p::describe_owned(owner).await?;
            Ok(Described {
                enabled: d.enabled,
                available: d.available,
                revision: d.configuration_revision,
                profile: d.context.as_ref().map(|c| c.profile_id.clone()),
                error: d.error.map(AiError::from),
            })
        })
    }

    fn generate(&self, caller: String, owner: OwnerCheck, r: TextRequest) -> Reply<String> {
        run(async move {
            explorer_platform::ai::ai_text_generate(
                caller,
                owner,
                r.request_id,
                r.instructions,
                r.input,
                r.max_output_tokens,
                r.expected_revision,
            )
            .await
            .map(|result| result.text)
        })
    }

    fn describe_agent(&self, owner: OwnerCheck) -> Reply<bool> {
        run(async move {
            explorer_platform::ai::describe_agent_owned(owner)
                .await
                .map(|d| d.available)
        })
    }

    fn run_agent(&self, caller: String, owner: OwnerCheck, r: AgentRequest) -> Reply<String> {
        run(async move {
            explorer_platform::ai::ai_agent_run(
                caller,
                owner,
                r.request_id,
                r.folder,
                r.instructions,
                r.input,
                None,
                r.max_output_tokens,
                Some(r.timeout_ms),
                None,
                None,
            )
            .await
            .map(|result| result.text)
        })
    }

    fn cancel(&self, caller: &str, request_id: &str) -> bool {
        explorer_platform::ai::cancel(caller, request_id)
    }

    fn cancel_caller(&self, caller: &str) {
        explorer_platform::ai::cancel_caller(caller);
    }

    fn read(&self) -> Reply<Value> {
        run(explorer_platform::ai::ai_connections_read())
    }

    fn save(&self, configuration: Value, expected_revision: u64) -> Reply<Value> {
        run(explorer_platform::ai::ai_connections_save(
            configuration,
            expected_revision,
            announce,
        ))
    }

    fn set_credential(&self, profile: String, key: Secret, expected_revision: u64) -> Reply<Value> {
        run(explorer_platform::ai::ai_connection_set_credential(
            profile,
            key.expose(),
            expected_revision,
            announce,
        ))
    }

    fn clear_credential(&self, profile: String, expected_revision: u64) -> Reply<Value> {
        run(explorer_platform::ai::ai_connection_clear_credential(
            profile,
            expected_revision,
            announce,
        ))
    }

    fn check(&self, profile: String) -> Reply<Check> {
        run(async move {
            let c = explorer_platform::ai::ai_connection_check(profile).await?;
            Ok(Check {
                available: c.available,
                error: c.error.map(AiError::from),
            })
        })
    }

    fn test(
        &self,
        caller: String,
        profile: String,
        request_id: String,
        expected_revision: u64,
        owner: OwnerCheck,
    ) -> Reply<String> {
        run(async move {
            explorer_platform::ai::ai_connection_test(
                caller,
                profile,
                request_id,
                expected_revision,
                owner,
            )
            .await
            .map(|r| r.text)
        })
    }
}

#[cfg(any(test, feature = "test-support"))]
mod refusing {
    use super::*;

    /// A service that refuses everything: [`crate::ui::app_state::AppState::new`]
    /// installs it in test builds, so a test that forgets its fake cannot reach a provider.
    pub struct Refusing;

    fn refused<T: Send + 'static>() -> Reply<T> {
        Box::pin(async {
            Err(AiError::new(
                "unavailable",
                "Language models are not available in this build",
            ))
        })
    }

    impl TextService for Refusing {
        fn describe(&self, _: OwnerCheck) -> Reply<Described> {
            Box::pin(async {
                Ok(Described {
                    enabled: false,
                    available: false,
                    revision: 0,
                    profile: None,
                    error: Some(AiError::new(
                        "unavailable",
                        "Language models are not available in this build",
                    )),
                })
            })
        }
        fn generate(&self, _: String, _: OwnerCheck, _: TextRequest) -> Reply<String> {
            refused()
        }
        fn describe_agent(&self, _: OwnerCheck) -> Reply<bool> {
            Box::pin(async { Ok(false) })
        }
        fn run_agent(&self, _: String, _: OwnerCheck, _: AgentRequest) -> Reply<String> {
            refused()
        }
        fn cancel(&self, _: &str, _: &str) -> bool {
            false
        }
        fn cancel_caller(&self, _: &str) {}
        fn read(&self) -> Reply<Value> {
            refused()
        }
        fn save(&self, _: Value, _: u64) -> Reply<Value> {
            refused()
        }
        fn set_credential(&self, _: String, _: Secret, _: u64) -> Reply<Value> {
            refused()
        }
        fn clear_credential(&self, _: String, _: u64) -> Reply<Value> {
            refused()
        }
        fn check(&self, _: String) -> Reply<Check> {
            refused()
        }
        fn test(&self, _: String, _: String, _: String, _: u64, _: OwnerCheck) -> Reply<String> {
            refused()
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
pub use refusing::Refusing;

/// One window's life, as AI requests see it: [`WindowOwner::check`] turns
/// true once [`WindowOwner::close`] runs, so a request the window started
/// stops at its next check even when its cancel races the close.
#[derive(Clone, Default)]
pub struct WindowOwner(Arc<AtomicBool>);

impl WindowOwner {
    pub fn check(&self) -> OwnerCheck {
        let closed = self.0.clone();
        Arc::new(move || closed.load(Ordering::Acquire))
    }

    pub fn close(&self) {
        self.0.store(true, Ordering::Release);
    }

    pub fn is_closed(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

/// The caller identity of a window's core AI features (AI filter, AI
/// rename, AI organize): one per window, as the app's
/// `window_caller(label)`.
pub fn window_caller(window_id: u64) -> String {
    explorer_platform::ai::window_caller(&format!("gpui-{window_id}"))
}

/// The caller identity of a window's folder-agent jobs (AI columns): its
/// own quota and cancellation records, as the app's `agent_caller(label)`.
pub fn agent_caller(window_id: u64) -> String {
    explorer_platform::ai::agent_caller(&format!("gpui-{window_id}"))
}

/// The Language models settings' caller for connection tests.
pub fn settings_caller(window_id: u64) -> String {
    format!("settings:gpui-{window_id}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_never_prints_its_value() {
        let s = Secret::new("sk-live-123".into());
        assert_eq!(format!("{s:?}"), "Secret(..)");
        assert!(!format!("{:?}", Some(&s)).contains("sk-live"));
        assert_eq!(s.expose(), "sk-live-123");
    }

    #[test]
    fn a_window_owner_reports_closed_only_after_close() {
        let owner = WindowOwner::default();
        let check = owner.check();
        assert!(!check());
        owner.close();
        assert!(check());
        assert!(owner.check()(), "a check taken after close is closed too");
    }

    #[test]
    fn window_callers_are_distinct_per_window() {
        assert_ne!(window_caller(1), window_caller(2));
        assert!(window_caller(1).starts_with("window:"));
        assert_ne!(
            agent_caller(1),
            window_caller(1),
            "agent jobs have their own"
        );
    }
}
