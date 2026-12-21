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
#[cfg(any(test, feature = "test-support"))]
use std::sync::{Arc, Mutex};

use explorer_platform::config_merge::ConfigChanges;
use serde_json::{Map, Value};

use crate::model::ai::Secret;
#[cfg(any(test, feature = "test-support"))]
use crate::model::LockExt;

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
    /// property of its own, it takes AI Rename's ([`ai_organize_seed`]).
    fn seed_ai_organize_key(&self) -> Reply<()>;
    /// Plugin `id`'s whole storage document (`plugin.<id>.json`), empty when
    /// there is none (AI Columns' definitions and values).
    fn storage(&self, id: &'static str) -> Reply<String>;
    /// A per-key merge into that document.
    fn merge_storage(&self, id: &'static str, changes: ConfigChanges) -> Reply<()>;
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
        if crate::model::parity_hold::active() {
            // Accepted and never finished: the sink gets no event.
            static HELD: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
            let id = HELD.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            drop(sink);
            return Box::pin(std::future::ready(Ok(id)));
        }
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
    storage_name(plugin.id())
}

fn storage_name(id: &str) -> String {
    format!("plugin.{id}.json")
}

/// Reads `apiKey` from a plugin storage document.
pub fn stored_key(document: &str) -> Option<Secret> {
    let value: Value = serde_json::from_str(document).ok()?;
    let key = value.get("apiKey")?.as_str()?;
    (!key.is_empty()).then(|| Secret::new(key.to_string()))
}

/// The plugin storage change that stores `key` under `apiKey`: a per-key
/// merge through `explorer_platform::config_merge` (#2093), so the plugin's
/// other storage, and anything another writer changed in it meanwhile, is
/// kept. A blank key is stored as `""`, the WebView's "cleared on purpose".
/// The seed lets a missing or blank file take it; this shell holds no other
/// storage of the plugin, so its whole document is that one key.
pub fn key_changes(key: Secret) -> ConfigChanges {
    let key = if key.is_blank() {
        String::new()
    } else {
        key.expose()
    };
    ConfigChanges {
        set: Map::from_iter([("apiKey".to_string(), Value::String(key))]),
        seed: Some(Map::new()),
        ..ConfigChanges::default()
    }
}

/// AI Organize's storage change for `seedApiKeyFromAiRename`, given AI
/// Rename's storage `rename`: AI Rename's key, when it is a non-empty
/// string, as a fill, which the merge adds only while AI Organize's storage
/// has no `apiKey` property at all (an empty one is a key cleared on
/// purpose), judged on the file as it is at the write, not as it was read.
/// `None`: AI Rename has no key to give.
pub fn ai_organize_seed(rename: &str) -> Option<ConfigChanges> {
    let key = stored_key(rename)?;
    Some(ConfigChanges {
        fill: Map::from_iter([("apiKey".to_string(), Value::String(key.expose()))]),
        seed: Some(Map::new()),
        ..ConfigChanges::default()
    })
}

/// The shared plugin storage (`plugin.<id>.json` in the config folder).
pub struct PlatformKeys;

impl PluginKeys for PlatformKeys {
    fn key(&self, plugin: KeyedPlugin) -> Reply<Option<Secret>> {
        if crate::model::parity_hold::active() {
            // A held job never reaches a provider, so any key will do.
            return Box::pin(async { Ok(Some(Secret::new("parity-hold".into()))) });
        }
        let read = explorer_platform::config::read_config_file(storage_file(plugin));
        Box::pin(async move {
            let document = crate::model::platform::spawn(read)
                .await
                .map_err(|e| e.to_string())?;
            Ok(stored_key(&document))
        })
    }

    fn set_key(&self, plugin: KeyedPlugin, key: Secret) -> Reply<()> {
        let merge =
            explorer_platform::config::merge_config_file(storage_file(plugin), key_changes(key));
        Box::pin(async move {
            crate::model::platform::spawn(merge)
                .await
                .map(|_| ())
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
            let rename = read(KeyedPlugin::AiRename).await?;
            let Some(changes) = ai_organize_seed(&rename) else {
                return Ok(());
            };
            crate::model::platform::spawn(explorer_platform::config::merge_config_file(
                storage_file(KeyedPlugin::AiOrganize),
                changes,
            ))
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
        })
    }

    fn storage(&self, id: &'static str) -> Reply<String> {
        let read = explorer_platform::config::read_config_file(storage_name(id));
        Box::pin(async move {
            crate::model::platform::spawn(read)
                .await
                .map_err(|e| e.to_string())
        })
    }

    fn merge_storage(&self, id: &'static str, changes: ConfigChanges) -> Reply<()> {
        let merge = explorer_platform::config::merge_config_file(storage_name(id), changes);
        Box::pin(async move {
            crate::model::platform::spawn(merge)
                .await
                .map(|_| ())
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

// ── Without the platform (tests) ─────────────────────────────────────────

#[cfg(any(test, feature = "test-support"))]
mod fakes {
    use super::*;

    /// Refuses every start: no provider is reachable.
    pub struct Unavailable;

    impl ImageJobs for Unavailable {
        fn start(&self, _: ImageRequest, _: Secret, _: JobSink) -> Reply<u64> {
            Box::pin(async { Err("Image jobs are not available".to_string()) })
        }
    }

    /// Keys in memory: never the user's storage.
    #[derive(Clone, Default)]
    pub struct MemoryKeys(
        pub Arc<Mutex<std::collections::HashMap<KeyedPlugin, String>>>,
        /// Other plugin storage documents, by plugin id.
        pub Arc<Mutex<std::collections::HashMap<String, Map<String, Value>>>>,
    );

    impl PluginKeys for MemoryKeys {
        fn key(&self, plugin: KeyedPlugin) -> Reply<Option<Secret>> {
            let key = self.0.lock_or_recover().get(&plugin).cloned();
            Box::pin(async move { Ok(key.filter(|k| !k.is_empty()).map(Secret::new)) })
        }

        fn set_key(&self, plugin: KeyedPlugin, key: Secret) -> Reply<()> {
            let key = if key.is_blank() {
                String::new()
            } else {
                key.expose()
            };
            self.0.lock_or_recover().insert(plugin, key);
            Box::pin(async { Ok(()) })
        }

        fn seed_ai_organize_key(&self) -> Reply<()> {
            let mut keys = self.0.lock_or_recover();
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

        fn storage(&self, id: &'static str) -> Reply<String> {
            let doc = self.1.lock_or_recover().get(id).cloned();
            let text = doc
                .map(|d| Value::Object(d).to_string())
                .unwrap_or_default();
            Box::pin(async move { Ok(text) })
        }

        fn merge_storage(&self, id: &'static str, changes: ConfigChanges) -> Reply<()> {
            let mut docs = self.1.lock_or_recover();
            let doc = docs
                .entry(id.to_string())
                .or_insert_with(|| changes.seed.clone().unwrap_or_default());
            changes.apply_to(doc);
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
}

#[cfg(any(test, feature = "test-support"))]
pub use fakes::{MemoryKeys, NoPackageJobs, Unavailable};

#[cfg(test)]
mod tests {
    use super::*;

    /// The file `changes` leave of a storage document, as the platform's
    /// merge applies them (`None` for a missing file).
    fn applied(changes: &ConfigChanges, document: Option<Value>) -> Value {
        let mut object = match document {
            Some(Value::Object(map)) => map,
            Some(_) => unreachable!("the merge refuses a non-object"),
            None => changes.seed.clone().expect("a missing file takes the seed"),
        };
        changes.apply_to(&mut object);
        Value::Object(object)
    }

    /// `seedApiKeyFromAiRename`: AI Organize takes AI Rename's key only when
    /// its storage has no `apiKey` property at all (an empty one is a key
    /// cleared on purpose), and only a non-empty string; the rest of its
    /// storage is kept.
    #[test]
    fn ai_organize_seeds_its_key_from_ai_renames_only_when_it_has_none() {
        use serde_json::json;
        let rename = r#"{"apiKey": "rename-placeholder", "count": 3}"#;
        let seeded =
            |organize: Option<Value>| applied(&ai_organize_seed(rename).unwrap(), organize);
        assert_eq!(seeded(None), json!({"apiKey": "rename-placeholder"}));
        assert_eq!(
            seeded(Some(json!({"model": "flash"}))),
            json!({"model": "flash", "apiKey": "rename-placeholder"})
        );
        for kept in [
            json!({"apiKey": ""}),
            json!({"apiKey": "own"}),
            json!({"apiKey": null}),
        ] {
            assert_eq!(seeded(Some(kept.clone())), kept, "the property exists");
        }
        for rename in ["", "{}", r#"{"apiKey": ""}"#, r#"{"apiKey": 7}"#, "garbage"] {
            assert!(ai_organize_seed(rename).is_none(), "{rename}");
        }
    }

    #[test]
    fn a_stored_key_reads_and_writes_beside_the_plugins_other_storage() {
        use serde_json::json;
        assert!(stored_key("").is_none());
        assert!(
            stored_key(r#"{"apiKey": ""}"#).is_none(),
            "cleared on purpose"
        );
        assert!(stored_key("not json").is_none());
        let doc = applied(
            &key_changes(Secret::new("new".into())),
            Some(json!({"apiKey": "old", "theme": "x"})),
        );
        assert_eq!(
            doc,
            json!({"apiKey": "new", "theme": "x"}),
            "other storage kept"
        );
        let cleared = applied(&key_changes(Secret::new("  ".into())), Some(doc));
        assert!(stored_key(&cleared.to_string()).is_none());
        assert_eq!(
            applied(&key_changes(Secret::new("k".into())), None),
            json!({"apiKey": "k"})
        );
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
