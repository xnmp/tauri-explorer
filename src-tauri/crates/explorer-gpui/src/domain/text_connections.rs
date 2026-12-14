//! Settings → AI → Language models (`domain/text-connections.ts`): edits to
//! the host text configuration as the service returns it
//! (`ai_connections_read`), kept as JSON so fields this shell does not edit
//! (saved-key references, future keys) round-trip untouched. The service
//! validates every save; [`validate`] runs the WebView's own checks first,
//! so a bad field is named before anything is sent. Pure.

use serde_json::{json, Value};

pub const MAX_PROFILES: usize = 32;
pub const DEFAULT_TIMEOUT_MS: u64 = 45_000;
pub const HELP: &str =
    "One global text connection for plugin language features. Image connections are configured separately.";
pub const CHECK_HELP: &str = "Save edits before checking or testing. Check connection performs local checks only. Test generation sends a minimal request to the saved provider and may incur a charge.";
pub const SAVED: &str = "Language model settings saved.";
pub const CHECK_PASSED: &str =
    "Local checks passed. Generation and remote authentication have not been tested.";
pub const CONFLICT: &str = "Another window changed these settings. Reload saved settings to resolve the conflict. Your current draft has been kept.";
pub const DELETE_DEFAULT: &str =
    "Choose another default or disable language models before deleting this profile.";
pub const SAVE_FIRST: &str = "Save profile changes before replacing or clearing a key.";
pub const EMPTY_KEY: &str = "Enter a replacement API key.";
pub const NO_PROFILES: &str = "Add a profile to configure a language model.";
pub const NO_DEFAULT: &str = "Select an existing default profile before enabling language models.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transport {
    Codex,
    Claude,
    Chat,
    Messages,
}

impl Transport {
    pub const ALL: [Transport; 4] = [
        Transport::Codex,
        Transport::Claude,
        Transport::Chat,
        Transport::Messages,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Transport::Codex => "codex-cli",
            Transport::Claude => "claude-code-cli",
            Transport::Chat => "openai-chat-completions",
            Transport::Messages => "anthropic-messages",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Transport::Codex => "Codex CLI",
            Transport::Claude => "Claude Code CLI",
            Transport::Chat => "OpenAI-compatible Chat Completions",
            Transport::Messages => "Anthropic Messages",
        }
    }

    pub fn parse(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.id() == id)
    }

    pub fn is_http(self) -> bool {
        matches!(self, Transport::Chat | Transport::Messages)
    }

    fn default_root(self) -> &'static str {
        match self {
            Transport::Messages => "https://api.anthropic.com/v1",
            _ => "https://api.openai.com/v1",
        }
    }
}

/// Where an HTTP profile's key comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    None,
    Environment,
    /// A key saved in the OS credential store; only the service sets it.
    Saved,
}

impl Source {
    pub fn label(self) -> &'static str {
        match self {
            Source::None => "No credential",
            Source::Environment => "Environment variable",
            Source::Saved => "Saved API key",
        }
    }
}

fn bounded(value: &str, max: usize) -> bool {
    !value.trim().is_empty() && value.chars().count() <= max && !value.chars().any(char::is_control)
}

fn ident(value: &str, max: usize) -> bool {
    (1..=max).contains(&value.len())
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// `new URL(baseUrl)` as the WebView checks it: HTTPS without
/// credentials, query or fragment; HTTP only to a local host or with
/// explicit permission.
fn api_root_ok(base: &str, allow_http: bool) -> bool {
    if base.len() > 2048 || base.contains(['?', '#']) || base.chars().any(char::is_whitespace) {
        return false;
    }
    let Some((scheme, rest)) = base.split_once("://") else {
        return false;
    };
    let authority = rest.split('/').next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return false;
    }
    let host = if authority.starts_with('[') {
        authority
            .split_once(']')
            .map_or(authority, |(h, _)| h)
            .to_string()
            + "]"
    } else {
        authority.split(':').next().unwrap_or("").to_string()
    };
    match scheme.to_ascii_lowercase().as_str() {
        "https" => true,
        "http" => allow_http || matches!(host.as_str(), "localhost" | "127.0.0.1" | "[::1]"),
        _ => false,
    }
}

fn validate_profile(v: &Value) -> Vec<&'static str> {
    let mut errors = Vec::new();
    let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    if !ident(&s("id"), 128) {
        errors.push("Profile ID must be between 1 and 128 ASCII letters, digits, dots, underscores or hyphens.");
    }
    if !bounded(&s("name"), 256) {
        errors.push("Name must be between 1 and 256 characters without control characters.");
    }
    if !bounded(&s("model"), 256) {
        errors.push("Enter a model ID of up to 256 characters without control characters.");
    }
    let timeout = v.get("timeoutMs").and_then(Value::as_u64);
    if !timeout.is_some_and(|t| (1000..=45_000).contains(&t)) {
        errors.push("Timeout must be between 1 and 45 seconds.");
    }
    let http = Transport::parse(&s("transport")).is_some_and(Transport::is_http);
    if !http {
        let path = s("executablePath");
        if path.len() > 4096 || path.chars().any(char::is_control) {
            errors.push("Executable path must be at most 4096 bytes without control characters.");
        }
        return errors;
    }
    let allow_http = v
        .get("allowInsecureHttp")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if !api_root_ok(&s("baseUrl"), allow_http) {
        errors.push("Enter an HTTPS API root without credentials, query or fragment; HTTP requires a local endpoint or explicit permission.");
    }
    let credential = v.get("credential");
    let field = |k: &str| {
        credential
            .and_then(|c| c.get(k))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    };
    match field("kind").as_str() {
        "environment" => {
            let name = field("name");
            let ok = name.len() <= 128
                && name
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
            if !ok {
                errors.push("Enter an environment variable name, such as DEEPSEEK_API_KEY.");
            }
        }
        "secret" if !ident(&field("id"), 128) => {
            errors.push("The saved credential reference is invalid.");
        }
        _ => {}
    }
    errors
}

/// `validateTextConfiguration`: every problem with `draft`, each profile's
/// prefixed with its name; empty when it may be saved.
pub fn validate(draft: &Draft) -> Vec<String> {
    let profiles: Vec<Value> = draft
        .0
        .get("profiles")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut errors: Vec<String> = profiles
        .iter()
        .flat_map(|p| {
            let name = p.get("name").and_then(Value::as_str).unwrap_or("");
            let name = if name.is_empty() { "Profile" } else { name }.to_string();
            validate_profile(p)
                .into_iter()
                .map(move |e| format!("{name}: {e}"))
        })
        .collect();
    if profiles.len() > MAX_PROFILES {
        errors.push("Save at most 32 profiles.".into());
    }
    let mut ids: Vec<&str> = profiles
        .iter()
        .map(|p| p.get("id").and_then(Value::as_str).unwrap_or(""))
        .collect();
    ids.sort_unstable();
    if ids.windows(2).any(|w| w[0] == w[1]) {
        errors.push("Profile IDs must be unique.".into());
    }
    let default = draft.default_profile();
    if (draft.enabled() || default.is_some())
        && !profiles
            .iter()
            .any(|p| p.get("id").and_then(Value::as_str) == default.as_deref())
    {
        errors.push(NO_DEFAULT.into());
    }
    errors
}

/// One profile's editable fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub model: String,
    pub timeout_secs: u64,
    pub transport: Transport,
    pub executable_path: String,
    pub base_url: String,
    pub allow_http: bool,
    pub source: Source,
    pub env_var: String,
    /// Whether the service resolves a credential for it now.
    pub has_credential: bool,
}

fn text(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::as_str).unwrap_or("").to_string()
}

impl Profile {
    fn read(v: &Value) -> Option<Self> {
        let transport = Transport::parse(v.get("transport")?.as_str()?)?;
        let credential = v.get("credential");
        let kind = credential
            .and_then(|c| c.get("kind"))
            .and_then(Value::as_str)
            .unwrap_or("none");
        Some(Self {
            id: text(v, "id"),
            name: text(v, "name"),
            model: text(v, "model"),
            timeout_secs: v
                .get("timeoutMs")
                .and_then(Value::as_u64)
                .unwrap_or(DEFAULT_TIMEOUT_MS)
                / 1000,
            transport,
            executable_path: text(v, "executablePath"),
            base_url: text(v, "baseUrl"),
            allow_http: v
                .get("allowInsecureHttp")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            source: match kind {
                "environment" => Source::Environment,
                "secret" => Source::Saved,
                _ => Source::None,
            },
            env_var: credential.map(|c| text(c, "name")).unwrap_or_default(),
            has_credential: v
                .get("hasCredential")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        })
    }
}

/// An edit to one profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Edit {
    Name(String),
    Model(String),
    TimeoutSecs(u64),
    Transport(Transport),
    ExecutablePath(String),
    BaseUrl(String),
    AllowHttp(bool),
    Source(Source),
    EnvVar(String),
}

/// The configuration being edited.
#[derive(Debug, Clone, PartialEq)]
pub struct Draft(pub Value);

impl Draft {
    pub fn revision(&self) -> u64 {
        self.0.get("revision").and_then(Value::as_u64).unwrap_or(0)
    }

    pub fn enabled(&self) -> bool {
        self.0
            .get("enabled")
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }

    pub fn default_profile(&self) -> Option<String> {
        self.0
            .get("defaultProfileId")
            .and_then(Value::as_str)
            .map(str::to_string)
    }

    pub fn profiles(&self) -> Vec<Profile> {
        self.0
            .get("profiles")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Profile::read).collect())
            .unwrap_or_default()
    }

    pub fn profile(&self, id: &str) -> Option<Profile> {
        self.profiles().into_iter().find(|p| p.id == id)
    }

    fn profile_mut(&mut self, id: &str) -> Option<&mut Value> {
        self.0
            .get_mut("profiles")?
            .as_array_mut()?
            .iter_mut()
            .find(|p| p.get("id").and_then(Value::as_str) == Some(id))
    }

    pub fn set_enabled(&mut self, on: bool) {
        self.0["enabled"] = json!(on);
    }

    pub fn set_default(&mut self, id: Option<&str>) {
        self.0["defaultProfileId"] = json!(id);
    }

    /// Adds a profile (`newTextProfile`): "New connection" over the Codex
    /// CLI, with an existing Codex profile's model. `None` at the limit.
    pub fn add_profile(&mut self) -> Option<String> {
        let profiles = self.profiles();
        if profiles.len() >= MAX_PROFILES {
            return None;
        }
        let id = (1..)
            .map(|n| format!("profile-{n}"))
            .find(|id| !profiles.iter().any(|p| p.id == *id))
            .expect("an unused id");
        let model = profiles
            .iter()
            .find(|p| p.transport == Transport::Codex)
            .map(|p| p.model.clone())
            .unwrap_or_default();
        let new = json!({
            "id": id, "name": "New connection", "model": model,
            "timeoutMs": DEFAULT_TIMEOUT_MS, "transport": "codex-cli", "executablePath": ""
        });
        match self.0.get_mut("profiles").and_then(Value::as_array_mut) {
            Some(list) => list.push(new),
            None => self.0["profiles"] = json!([new]),
        }
        Some(id)
    }

    /// Deletes a profile; the default of an enabled setup cannot go.
    pub fn delete_profile(&mut self, id: &str) -> Result<(), &'static str> {
        if self.enabled() && self.default_profile().as_deref() == Some(id) {
            return Err(DELETE_DEFAULT);
        }
        if let Some(list) = self.0.get_mut("profiles").and_then(Value::as_array_mut) {
            list.retain(|p| p.get("id").and_then(Value::as_str) != Some(id));
        }
        if self.default_profile().as_deref() == Some(id) {
            self.set_default(None);
        }
        Ok(())
    }

    pub fn edit(&mut self, id: &str, edit: Edit) {
        let Some(p) = self.profile_mut(id) else {
            return;
        };
        match edit {
            Edit::Name(v) => p["name"] = json!(v),
            Edit::Model(v) => p["model"] = json!(v),
            Edit::TimeoutSecs(s) => p["timeoutMs"] = json!(s.clamp(1, 45) * 1000),
            Edit::ExecutablePath(v) => p["executablePath"] = json!(v),
            Edit::BaseUrl(v) => p["baseUrl"] = json!(v),
            Edit::AllowHttp(v) => p["allowInsecureHttp"] = json!(v),
            Edit::EnvVar(v) => p["credential"] = json!({"kind": "environment", "name": v}),
            Edit::Source(s) => match s {
                Source::None => p["credential"] = json!({"kind": "none"}),
                Source::Environment => p["credential"] = json!({"kind": "environment", "name": ""}),
                // A saved key is only ever set by the service.
                Source::Saved => {}
            },
            Edit::Transport(t) => {
                let o = p.as_object_mut().expect("a profile object");
                o.insert("transport".into(), json!(t.id()));
                if t.is_http() {
                    o.remove("executablePath");
                    o.entry("baseUrl").or_insert(json!(t.default_root()));
                    o.entry("allowInsecureHttp").or_insert(json!(false));
                    o.entry("credential").or_insert(json!({"kind": "none"}));
                } else {
                    for k in [
                        "baseUrl",
                        "allowInsecureHttp",
                        "credential",
                        "hasCredential",
                    ] {
                        o.remove(k);
                    }
                    o.entry("executablePath").or_insert(json!(""));
                }
            }
        }
        if let Some(o) = p.as_object_mut() {
            if !keeps_presence(o) {
                o.remove("hasCredential");
            }
        }
    }
}

/// `hasCredential` is the service's read-only marker: it stays only while
/// the profile's credential is unchanged from what the service described.
fn keeps_presence(o: &serde_json::Map<String, Value>) -> bool {
    o.get("credential")
        .and_then(|c| c.get("kind"))
        .and_then(Value::as_str)
        == Some("secret")
}

/// `TextProfileEditor.svelte`'s `.settings-help` under the CLI's
/// executable path.
pub const CLI_HELP: &str = "Uses the CLI's saved login. API keys are not read from this form.";

/// `TextProfileEditor.svelte`'s `.settings-help` under an HTTP profile's
/// API root, naming the path its adapter appends.
pub fn root_help(transport: Transport) -> String {
    let path = if transport == Transport::Messages {
        "messages"
    } else {
        "chat/completions"
    };
    format!("Include the version and any path prefix. The adapter appends {path}. DeepSeek and compatible local endpoints support custom roots and model IDs.")
}

/// The status line under the key field.
pub fn credential_status(profile: &Profile) -> String {
    let presence = if profile.has_credential {
        "Credential present"
    } else {
        "No credential available"
    };
    format!(
        "{presence}. Saved keys are never read back. Environment values are resolved by the backend."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> Draft {
        Draft(json!({
            "schemaVersion": 1, "revision": 4, "enabled": true, "defaultProfileId": "codex",
            "profiles": [
                {"id": "codex", "name": "Codex", "model": "gpt-6-luna", "timeoutMs": 45000,
                 "transport": "codex-cli", "executablePath": ""},
                {"id": "ds", "name": "DeepSeek", "model": "chat", "timeoutMs": 30000,
                 "transport": "openai-chat-completions", "baseUrl": "https://api.deepseek.com/v1",
                 "allowInsecureHttp": false, "credential": {"kind": "secret", "id": "k1"},
                 "hasCredential": true}
            ]
        }))
    }

    #[test]
    fn profiles_read_their_connection_and_key_presence() {
        let d = config();
        let p = d.profile("ds").unwrap();
        assert_eq!(p.transport, Transport::Chat);
        assert_eq!(p.source, Source::Saved);
        assert!(p.has_credential);
        assert_eq!(p.timeout_secs, 30);
        assert!(credential_status(&p).starts_with("Credential present."));
        assert_eq!(d.profile("codex").unwrap().transport, Transport::Codex);
    }

    #[test]
    fn a_new_profile_copies_the_codex_model_and_gets_a_free_id() {
        let mut d = config();
        let id = d.add_profile().unwrap();
        assert_eq!(id, "profile-1");
        let p = d.profile(&id).unwrap();
        assert_eq!(
            (p.name.as_str(), p.model.as_str()),
            ("New connection", "gpt-6-luna")
        );
        assert_eq!(d.add_profile().unwrap(), "profile-2");
    }

    #[test]
    fn the_enabled_default_cannot_be_deleted_until_disabled() {
        let mut d = config();
        assert_eq!(d.delete_profile("codex"), Err(DELETE_DEFAULT));
        d.set_enabled(false);
        d.delete_profile("codex").unwrap();
        assert_eq!(d.default_profile(), None);
        assert!(d.profile("codex").is_none());
    }

    #[test]
    fn switching_transport_keeps_a_saved_key_reference_only_for_http() {
        let mut d = config();
        d.edit("codex", Edit::Transport(Transport::Messages));
        let p = d.profile("codex").unwrap();
        assert_eq!(p.base_url, "https://api.anthropic.com/v1");
        assert_eq!(p.source, Source::None);
        d.edit("ds", Edit::Transport(Transport::Claude));
        let v = &d.0["profiles"][1];
        assert!(v.get("credential").is_none() && v.get("hasCredential").is_none());
        assert_eq!(d.profile("ds").unwrap().executable_path, "");
    }

    #[test]
    fn a_changed_credential_drops_the_presence_marker() {
        let mut d = config();
        d.edit("ds", Edit::Name("Renamed".into()));
        assert!(d.profile("ds").unwrap().has_credential, "unrelated edit");
        d.edit("ds", Edit::Source(Source::Environment));
        d.edit("ds", Edit::EnvVar("DEEPSEEK_API_KEY".into()));
        let p = d.profile("ds").unwrap();
        assert_eq!(
            (p.source, p.env_var.as_str()),
            (Source::Environment, "DEEPSEEK_API_KEY")
        );
        assert!(!p.has_credential);
        d.edit("ds", Edit::TimeoutSecs(400));
        assert_eq!(d.profile("ds").unwrap().timeout_secs, 45);
    }

    /// `validateTextConfiguration` (`language-models-settings.spec.ts`
    /// "disabling allows removing the final profile"): enabling with no
    /// default is refused with the WebView's message.
    #[test]
    fn enabling_without_a_default_profile_is_refused() {
        assert!(validate(&config()).is_empty(), "{:?}", validate(&config()));
        let mut d = config();
        d.set_enabled(false);
        d.delete_profile("codex").unwrap();
        d.delete_profile("ds").unwrap();
        assert!(validate(&d).is_empty(), "disabled with no profiles is fine");
        d.set_enabled(true);
        assert_eq!(validate(&d), [NO_DEFAULT]);
        let mut d = config();
        d.set_default(Some("gone"));
        assert_eq!(validate(&d), [NO_DEFAULT]);
    }

    #[test]
    fn each_bad_field_is_named_with_its_profile() {
        let mut d = config();
        d.edit("ds", Edit::BaseUrl("http://example.com/v1".into()));
        d.edit("codex", Edit::Model("  ".into()));
        let errors = validate(&d);
        assert_eq!(
            errors,
            [
                "Codex: Enter a model ID of up to 256 characters without control characters.",
                "DeepSeek: Enter an HTTPS API root without credentials, query or fragment; HTTP requires a local endpoint or explicit permission.",
            ]
        );
        // HTTP is allowed locally or with permission.
        for (url, allow, ok) in [
            ("http://localhost:11434/v1", false, true),
            ("http://127.0.0.1/v1", false, true),
            ("http://[::1]:8080/v1", false, true),
            ("http://example.com/v1", true, true),
            ("https://user:pw@example.com/v1", false, false),
            ("https://example.com/v1?key=1", false, false),
            ("https://example.com/v1#x", false, false),
            ("ftp://example.com", false, false),
            ("example.com", false, false),
            ("", false, false),
        ] {
            assert_eq!(api_root_ok(url, allow), ok, "{url} allow={allow}");
        }
        let mut d = config();
        d.edit("ds", Edit::Source(Source::Environment));
        d.edit("ds", Edit::EnvVar("1BAD".into()));
        assert_eq!(
            validate(&d),
            ["DeepSeek: Enter an environment variable name, such as DEEPSEEK_API_KEY."]
        );
        d.edit("ds", Edit::EnvVar("DEEPSEEK_API_KEY".into()));
        assert!(validate(&d).is_empty());
    }

    #[test]
    fn malformed_or_oversized_drafts_are_reported_not_panicked_on() {
        let d = Draft(
            json!({"enabled": true, "defaultProfileId": null, "profiles": [
                {"id": "", "name": "x".repeat(300), "model": "m", "timeoutMs": 999_999, "transport": "codex-cli",
                 "executablePath": "a\u{7}b"},
                {"id": "", "name": "", "model": "m", "timeoutMs": 1000, "transport": "nonsense"}
            ]}),
        );
        let errors = validate(&d);
        assert!(errors.iter().any(|e| e.contains("Profile ID must be")));
        assert!(errors.iter().any(|e| e.contains("Timeout must be")));
        assert!(errors.iter().any(|e| e.contains("Executable path")));
        assert!(
            errors.iter().any(|e| e.starts_with("Profile: ")),
            "an unnamed profile"
        );
        assert!(errors.contains(&"Profile IDs must be unique.".to_string()));
        assert!(errors.contains(&NO_DEFAULT.to_string()));
        let many: Vec<Value> = (0..40)
            .map(|i| {
                json!({"id": format!("p{i}"), "name": "n", "model": "m", "timeoutMs": 1000,
                            "transport": "codex-cli", "executablePath": ""})
            })
            .collect();
        let d = Draft(json!({"enabled": false, "defaultProfileId": null, "profiles": many}));
        assert_eq!(validate(&d), ["Save at most 32 profiles."]);
        assert_eq!(validate(&Draft(json!(null))), Vec::<String>::new());
    }
}
