//! The built-in image jobs (Nano Banana, Upscale) and the durable package
//! jobs, behind seams (ADR 0033). The app wires the platform's job entry
//! points (`explorer_platform::nano_banana`, `upscale`), the shared plugin
//! storage the WebView keeps their API keys in (`plugin.<id>.json`, key
//! `apiKey`) and the package job bridge (`installed_plugins::plugin_job_*`).
//! [`AppState::new`](crate::ui::app_state::AppState::new) installs ports
//! that refuse or remember in memory, so no test can start a provider, read
//! a real key or touch the user's profile unless it installs a fake.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use serde_json::Value;

use crate::model::ai::Secret;

pub type Reply<T> = Pin<Box<dyn Future<Output = Result<T, String>> + Send>>;

/// Which built-in produced a job: its event prefix and plugin id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ImageKind {
    NanoBanana,
    Upscale,
}

impl ImageKind {
    /// The plugin id, its storage file's stem and its event prefix.
    pub fn id(self) -> &'static str {
        match self {
            Self::NanoBanana => "nano-banana",
            Self::Upscale => "upscale",
        }
    }

    /// The toast's action name (`JOB_LABELS`).
    pub fn action(self) -> &'static str {
        match self {
            Self::NanoBanana => "Nano Banana",
            Self::Upscale => "Upscale",
        }
    }

    pub fn from_prefix(prefix: &str) -> Option<Self> {
        match prefix {
            "nano-banana" => Some(Self::NanoBanana),
            "upscale" => Some(Self::Upscale),
            _ => None,
        }
    }
}

/// Nano Banana's models (`MODEL_OPTIONS`).
pub const NANO_MODELS: [(&str, &str); 2] = [
    ("nanobanana-pro", "Nano Banana Pro"),
    ("flash-image", "Flash Image"),
];

/// Upscale's factors (`FACTOR_OPTIONS`).
pub const UPSCALE_FACTORS: [(u8, &str); 3] = [
    (2, "2× — double resolution"),
    (3, "3×"),
    (4, "4× — maximum detail"),
];

/// What a job does, as data: Retry starts the same request again. It
/// never holds the key, which is read from storage at each start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageRequest {
    NanoBanana {
        /// Wire paths and a bare file name, as the platform takes them.
        source: String,
        prompt: String,
        output_dir: String,
        output_filename: String,
        model: String,
    },
    Upscale {
        source: String,
        output_dir: String,
        output_filename: String,
        factor: u8,
    },
}

impl ImageRequest {
    pub fn kind(&self) -> ImageKind {
        match self {
            Self::NanoBanana { .. } => ImageKind::NanoBanana,
            Self::Upscale { .. } => ImageKind::Upscale,
        }
    }

    pub fn source(&self) -> &str {
        match self {
            Self::NanoBanana { source, .. } | Self::Upscale { source, .. } => source,
        }
    }

    /// The jobs panel's detail line: the prompt, or "Upscale 2×".
    pub fn detail(&self) -> String {
        match self {
            Self::NanoBanana { prompt, .. } => prompt.clone(),
            Self::Upscale { factor, .. } => format!("Upscale {factor}×"),
        }
    }
}

/// A job's terminal event (`{prefix}-complete` / `{prefix}-error`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobEvent {
    Complete {
        kind: ImageKind,
        job_id: u64,
        output_path: String,
        warning: Option<String>,
    },
    Failed {
        kind: ImageKind,
        job_id: u64,
        error: String,
    },
}

/// Where a window's job events go: its own channel, drained on the UI
/// thread. Once the window is gone the send fails and the event is dropped.
pub type JobSink = futures::channel::mpsc::UnboundedSender<JobEvent>;

/// Starts image jobs.
pub trait ImageJobs: Send + Sync {
    /// Starts `request` with `key` and returns its job id; its outcome
    /// arrives on `sink`, possibly before this reply.
    fn start(&self, request: ImageRequest, key: Secret, sink: JobSink) -> Reply<u64>;

    /// Asks the running job `job_id` to stop. `true` when it accepted: its
    /// outcome event then reports the cancellation. `false` when the job is
    /// unknown or already past cancelling.
    fn cancel(&self, _job_id: u64) -> bool {
        false
    }
}

/// A built-in plugin with an API key row in the Plugins dialog
/// (`PluginSettings.svelte`'s `type: "password"` rows): its key lives in
/// `plugin.<id>.json` under `apiKey`, the storage both shells share.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KeyedPlugin {
    NanoBanana,
    Upscale,
    /// AI Rename's and AI Organize's Gemini keys. The WebView's plugins
    /// call Gemini with them; the shell's AI built-ins use the text
    /// service instead, so here the rows only keep the shared storage.
    AiRename,
    AiOrganize,
}

impl KeyedPlugin {
    /// The plugin id: its storage file's stem.
    pub fn id(self) -> &'static str {
        match self {
            Self::NanoBanana => "nano-banana",
            Self::Upscale => "upscale",
            Self::AiRename => "ai-rename",
            Self::AiOrganize => "ai-organize",
        }
    }
}

impl From<ImageKind> for KeyedPlugin {
    fn from(kind: ImageKind) -> Self {
        match kind {
            ImageKind::NanoBanana => Self::NanoBanana,
            ImageKind::Upscale => Self::Upscale,
        }
    }
}

/// The built-ins' API keys, in the plugin storage both shells share.
pub trait PluginKeys: Send + Sync {
    /// The stored key, if one is set.
    fn key(&self, plugin: KeyedPlugin) -> Reply<Option<Secret>>;
    /// Stores a key; a blank one clears it.
    fn set_key(&self, plugin: KeyedPlugin, key: Secret) -> Reply<()>;
    /// AI Organize's activation (`seedApiKeyFromAiRename`): with no key
    /// property of its own, it takes AI Rename's ([`seeded_from_ai_rename`]).
    fn seed_ai_organize_key(&self) -> Reply<()>;
}

/// What the jobs panel can ask of a durable package job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Control {
    Cancel,
    Resume,
    Dismiss,
}

/// The shared durable job bridge (`installed_plugins::plugin_job_*`).
pub trait PackageJobs: Send + Sync {
    /// `plugin_jobs_snapshot(label)`, as its JSON value.
    fn snapshot(&self, label: String) -> Reply<Value>;
    fn control(&self, control: Control, job_key: String) -> Reply<()>;
}

// ── The platform's ───────────────────────────────────────────────────────

/// The platform's `PluginJobEvents` sink over a window's channel.
struct Events(JobSink);

impl explorer_platform::plugin_job::PluginJobEvents for Events {
    fn trace_changed(&self) {}

    fn complete(
        &self,
        event: &str,
        payload: explorer_platform::plugin_job::PluginJobCompleteEvent,
    ) {
        if let Some(kind) = event
            .strip_suffix("-complete")
            .and_then(ImageKind::from_prefix)
        {
            let _ = self.0.unbounded_send(JobEvent::Complete {
                kind,
                job_id: payload.job_id,
                output_path: payload.output_path,
                warning: payload.warning,
            });
        }
    }

    fn error(&self, event: &str, payload: explorer_platform::plugin_job::PluginJobErrorEvent) {
        if let Some(kind) = event
            .strip_suffix("-error")
            .and_then(ImageKind::from_prefix)
        {
            let _ = self.0.unbounded_send(JobEvent::Failed {
                kind,
                job_id: payload.job_id,
                error: payload.error,
            });
        }
    }
}

/// The platform's job entry points, on its runtime.
pub struct Platform;

impl ImageJobs for Platform {
    fn start(&self, request: ImageRequest, key: Secret, sink: JobSink) -> Reply<u64> {
        let events = Events(sink);
        let api_key = key.expose();
        let started = async move {
            match request {
                ImageRequest::NanoBanana {
                    source,
                    prompt,
                    output_dir,
                    output_filename,
                    model,
                } => {
                    explorer_platform::nano_banana::start_nano_banana_job(
                        events,
                        explorer_platform::nano_banana::NanoBananaRequest {
                            source_path: source,
                            prompt,
                            output_dir,
                            output_filename,
                            api_key,
                            model,
                        },
                    )
                    .await
                }
                ImageRequest::Upscale {
                    source,
                    output_dir,
                    output_filename,
                    factor,
                } => {
                    explorer_platform::upscale::start_upscale_job(
                        events,
                        explorer_platform::upscale::UpscaleRequest {
                            source_path: source,
                            output_dir,
                            output_filename,
                            api_key,
                            upscale_factor: f64::from(factor),
                        },
                    )
                    .await
                }
            }
        };
        Box::pin(async move {
            crate::model::platform::spawn(started)
                .await
                .map_err(|e| e.to_string())
        })
    }

    fn cancel(&self, job_id: u64) -> bool {
        explorer_platform::plugin_job::cancel_image_job(job_id)
    }
}

fn storage_file(plugin: KeyedPlugin) -> String {
    format!("plugin.{}.json", plugin.id())
}

/// Reads `apiKey` from a plugin storage document.
pub fn stored_key(document: &str) -> Option<Secret> {
    let value: Value = serde_json::from_str(document).ok()?;
    let key = value.get("apiKey")?.as_str()?;
    (!key.is_empty()).then(|| Secret::new(key.to_string()))
}

/// `document` with `apiKey` replaced (the plugin's other storage kept). A
/// blank key is stored as `""`, the WebView's "cleared on purpose".
pub fn with_key(document: &str, key: Secret) -> String {
    let mut value: Value = serde_json::from_str(document).unwrap_or(Value::Null);
    if !value.is_object() {
        value = Value::Object(Default::default());
    }
    let key = if key.is_blank() {
        String::new()
    } else {
        key.expose()
    };
    value["apiKey"] = Value::String(key);
    serde_json::to_string_pretty(&value).unwrap_or_default()
}

/// AI Organize's storage `organize` after `seedApiKeyFromAiRename` with AI
/// Rename's storage `rename`: when it has no `apiKey` property at all (an
/// empty one is a key cleared on purpose), it takes AI Rename's key if that
/// is a non-empty string, its other storage kept (a corrupt document reads
/// as empty, as `createPluginStorage().get` reads it). `None`: no change.
pub fn seeded_from_ai_rename(organize: &str, rename: &str) -> Option<String> {
    let mut stored = match serde_json::from_str::<Value>(organize) {
        Ok(Value::Object(map)) => map,
        _ => Default::default(),
    };
    if stored.contains_key("apiKey") {
        return None;
    }
    let key = stored_key(rename)?;
    stored.insert("apiKey".into(), Value::String(key.expose()));
    serde_json::to_string_pretty(&Value::Object(stored)).ok()
}

/// The shared plugin storage (`plugin.<id>.json` in the config folder).
pub struct PlatformKeys;

impl PluginKeys for PlatformKeys {
    fn key(&self, plugin: KeyedPlugin) -> Reply<Option<Secret>> {
        let read = explorer_platform::config::read_config_file(storage_file(plugin));
        Box::pin(async move {
            let document = crate::model::platform::spawn(read)
                .await
                .map_err(|e| e.to_string())?;
            Ok(stored_key(&document))
        })
    }

    fn set_key(&self, plugin: KeyedPlugin, key: Secret) -> Reply<()> {
        Box::pin(async move {
            let name = storage_file(plugin);
            let document = crate::model::platform::spawn(
                explorer_platform::config::read_config_file(name.clone()),
            )
            .await
            .map_err(|e| e.to_string())?;
            crate::model::platform::spawn(explorer_platform::config::write_config_file(
                name,
                with_key(&document, key),
            ))
            .await
            .map_err(|e| e.to_string())
        })
    }

    fn seed_ai_organize_key(&self) -> Reply<()> {
        Box::pin(async move {
            let read = |plugin| async move {
                crate::model::platform::spawn(explorer_platform::config::read_config_file(
                    storage_file(plugin),
                ))
                .await
                .map_err(|e| e.to_string())
            };
            let organize = read(KeyedPlugin::AiOrganize).await?;
            let rename = read(KeyedPlugin::AiRename).await?;
            let Some(seeded) = seeded_from_ai_rename(&organize, &rename) else {
                return Ok(());
            };
            crate::model::platform::spawn(explorer_platform::config::write_config_file(
                storage_file(KeyedPlugin::AiOrganize),
                seeded,
            ))
            .await
            .map_err(|e| e.to_string())
        })
    }
}

/// The shared durable job bridge, on the platform runtime.
pub struct PlatformPackageJobs;

impl PackageJobs for PlatformPackageJobs {
    fn snapshot(&self, label: String) -> Reply<Value> {
        Box::pin(async move {
            crate::model::platform::spawn(
                explorer_platform::installed_plugins::plugin_jobs_snapshot(label),
            )
            .await
            .map_err(|e| e.to_string())
        })
    }

    fn control(&self, control: Control, job_key: String) -> Reply<()> {
        use explorer_platform::installed_plugins as ip;
        Box::pin(async move {
            let done = match control {
                Control::Cancel => {
                    crate::model::platform::spawn(ip::plugin_job_cancel(job_key)).await
                }
                Control::Resume => {
                    crate::model::platform::spawn(ip::plugin_job_resume(job_key)).await
                }
                Control::Dismiss => {
                    crate::model::platform::spawn(ip::plugin_job_dismiss(job_key)).await
                }
            };
            done.map(|_| ()).map_err(|e| e.to_string())
        })
    }
}

// ── Without the platform (tests, and the state before `ui::run`) ─────────

/// Refuses every start: no provider is reachable.
pub struct Unavailable;

impl ImageJobs for Unavailable {
    fn start(&self, _: ImageRequest, _: Secret, _: JobSink) -> Reply<u64> {
        Box::pin(async { Err("Image jobs are not available".to_string()) })
    }
}

/// Keys in memory: never the user's storage.
#[derive(Clone, Default)]
pub struct MemoryKeys(pub Arc<Mutex<std::collections::HashMap<KeyedPlugin, String>>>);

impl PluginKeys for MemoryKeys {
    fn key(&self, plugin: KeyedPlugin) -> Reply<Option<Secret>> {
        let key = self.0.lock().unwrap().get(&plugin).cloned();
        Box::pin(async move { Ok(key.filter(|k| !k.is_empty()).map(Secret::new)) })
    }

    fn set_key(&self, plugin: KeyedPlugin, key: Secret) -> Reply<()> {
        let key = if key.is_blank() {
            String::new()
        } else {
            key.expose()
        };
        self.0.lock().unwrap().insert(plugin, key);
        Box::pin(async { Ok(()) })
    }

    fn seed_ai_organize_key(&self) -> Reply<()> {
        let mut keys = self.0.lock().unwrap();
        if !keys.contains_key(&KeyedPlugin::AiOrganize) {
            if let Some(key) = keys
                .get(&KeyedPlugin::AiRename)
                .filter(|k| !k.is_empty())
                .cloned()
            {
                keys.insert(KeyedPlugin::AiOrganize, key);
            }
        }
        Box::pin(async { Ok(()) })
    }
}

/// No durable jobs.
pub struct NoPackageJobs;

impl PackageJobs for NoPackageJobs {
    fn snapshot(&self, label: String) -> Reply<Value> {
        Box::pin(async move {
            Ok(serde_json::json!({"originWindow": label, "watermark": 0, "jobs": []}))
        })
    }

    fn control(&self, _: Control, _: String) -> Reply<()> {
        Box::pin(async { Err("Background operation is no longer retained".to_string()) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `seedApiKeyFromAiRename`: AI Organize takes AI Rename's key only when
    /// its storage has no `apiKey` property at all (an empty one is a key
    /// cleared on purpose), and only a non-empty string; the rest of its
    /// storage is kept, and a corrupt one reads as empty.
    #[test]
    fn ai_organize_seeds_its_key_from_ai_renames_only_when_it_has_none() {
        let rename = r#"{"apiKey": "rename-placeholder", "count": 3}"#;
        let seeded = |organize: &str, rename: &str| {
            seeded_from_ai_rename(organize, rename)
                .map(|doc| serde_json::from_str::<Value>(&doc).unwrap())
        };
        assert_eq!(
            seeded("", rename),
            Some(serde_json::json!({"apiKey": "rename-placeholder"}))
        );
        assert_eq!(
            seeded(r#"{"model": "flash"}"#, rename),
            Some(serde_json::json!({"model": "flash", "apiKey": "rename-placeholder"}))
        );
        assert_eq!(
            seeded("not json", rename),
            Some(serde_json::json!({"apiKey": "rename-placeholder"}))
        );
        assert_eq!(
            seeded(r#"{"apiKey": ""}"#, rename),
            None,
            "cleared on purpose"
        );
        assert_eq!(seeded(r#"{"apiKey": "own"}"#, rename), None);
        assert_eq!(
            seeded(r#"{"apiKey": null}"#, rename),
            None,
            "the property exists"
        );
        for rename in ["", "{}", r#"{"apiKey": ""}"#, r#"{"apiKey": 7}"#, "garbage"] {
            assert_eq!(seeded("", rename), None, "{rename}");
        }
    }

    #[test]
    fn a_stored_key_reads_and_writes_beside_the_plugins_other_storage() {
        assert!(stored_key("").is_none());
        assert!(
            stored_key(r#"{"apiKey": ""}"#).is_none(),
            "cleared on purpose"
        );
        assert!(stored_key("not json").is_none());
        let doc = with_key(
            r#"{"apiKey": "old", "theme": "x"}"#,
            Secret::new("new".into()),
        );
        let value: Value = serde_json::from_str(&doc).unwrap();
        assert_eq!(value["apiKey"], "new");
        assert_eq!(value["theme"], "x", "other storage kept");
        let cleared = with_key(&doc, Secret::new("  ".into()));
        assert!(stored_key(&cleared).is_none());
        assert!(with_key("[1]", Secret::new("k".into())).contains("\"apiKey\": \"k\""));
    }

    #[test]
    fn events_map_to_their_kind_and_unknown_prefixes_are_dropped() {
        use explorer_platform::plugin_job::{
            PluginJobCompleteEvent, PluginJobErrorEvent, PluginJobEvents,
        };
        let (tx, mut rx) = futures::channel::mpsc::unbounded();
        let events = Events(tx);
        events.complete(
            "upscale-complete",
            PluginJobCompleteEvent {
                job_id: 4,
                output_path: "/o.png".into(),
                warning: None,
            },
        );
        events.error(
            "nano-banana-error",
            PluginJobErrorEvent {
                job_id: 5,
                error: "nano-banana job timed out".into(),
            },
        );
        events.error(
            "other-error",
            PluginJobErrorEvent {
                job_id: 6,
                error: "x".into(),
            },
        );
        let got: Vec<JobEvent> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
        assert_eq!(
            got,
            [
                JobEvent::Complete {
                    kind: ImageKind::Upscale,
                    job_id: 4,
                    output_path: "/o.png".into(),
                    warning: None
                },
                JobEvent::Failed {
                    kind: ImageKind::NanoBanana,
                    job_id: 5,
                    error: "nano-banana job timed out".into()
                },
            ]
        );
    }
}
