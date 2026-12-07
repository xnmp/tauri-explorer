//! A scripted host text service for the AI suites: it records every call
//! (caller, request, owner checks) and answers from a script, so no test
//! reaches a provider, the OS keyring or a real `ai-connections.json`.
#![allow(dead_code)] // Each suite uses part of it.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use explorer_gpui::model::ai::{
    AiError, Check, Described, OwnerCheck, Reply, Secret, TextRequest, TextService,
};
use futures::channel::oneshot;
use serde_json::{json, Value};

/// One recorded `generate`.
#[derive(Clone)]
pub struct Generated {
    pub caller: String,
    pub request: TextRequest,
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
