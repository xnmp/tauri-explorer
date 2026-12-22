//! Installed plugin packages (ADR 0033) over the shared lifecycle
//! (`explorer_platform::installed_plugins`): list, install, enable, disable
//! and remove. Their native backends and durable jobs run as under the
//! WebView shell; their web frontends are not run here. [`Platform`] is the
//! app's; tests install a [`Memory`] catalogue, so no test touches the
//! user's plugin profile.

use std::future::Future;
use std::pin::Pin;
#[cfg(any(test, feature = "test-support"))]
use std::sync::Mutex;
use std::sync::{Arc, OnceLock};

#[cfg(any(test, feature = "test-support"))]
use crate::model::LockExt;
use futures::future::{BoxFuture, FutureExt as _, Shared};
use serde_json::Value;

pub type Reply<T> = Pin<Box<dyn Future<Output = Result<T, String>> + Send>>;

/// One installed package, as the Plugins dialog lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    pub id: String,
    pub name: String,
    pub description: String,
    pub version: String,
    pub enabled: bool,
    pub sdk_version: u32,
}

impl Package {
    /// Reads one `list_installed_plugins` entry (`{manifest, enabled, ..}`).
    pub fn from_value(v: &Value) -> Option<Self> {
        let m = v.get("manifest")?;
        let text = |k: &str| m.get(k).and_then(Value::as_str).map(str::to_string);
        Some(Self {
            id: text("id")?,
            name: text("name")?,
            description: text("description").unwrap_or_default(),
            version: text("version").unwrap_or_default(),
            enabled: v.get("enabled").and_then(Value::as_bool).unwrap_or(true),
            sdk_version: m.get("sdkVersion").and_then(Value::as_u64).unwrap_or(0) as u32,
        })
    }

    /// Whether `query` matches its name, description or version.
    pub fn matches(&self, query: &str) -> bool {
        let q = query.trim().to_lowercase();
        q.is_empty()
            || [&self.name, &self.description, &self.version]
                .iter()
                .any(|f| f.to_lowercase().contains(&q))
    }
}

pub trait Packages: Send + Sync {
    fn list(&self) -> Reply<Vec<Package>>;
    /// Installs the `.teplugin` package at `path` (a wire path).
    fn install(&self, path: String) -> Reply<Package>;
    fn set_enabled(&self, id: String, enabled: bool) -> Reply<()>;
    fn uninstall(&self, id: String) -> Reply<()>;
}

/// The plugin host's start-up (`start`), once begun.
static STARTUP: OnceLock<Shared<BoxFuture<'static, ()>>> = OnceLock::new();

/// Starts the shared plugin host off the calling thread: profile ownership,
/// the durable ledger and its recovery, package backends, the install queue
/// (ADR 0033). [`host`] calls wait for it. `installed_plugins::shutdown`
/// waits for a start under way and refuses a later one.
pub fn start(sink: HostSink) {
    let work = crate::model::platform::spawn_blocking(move || {
        if let Err(e) = explorer_platform::installed_plugins::initialize(Arc::new(sink)) {
            log::warn!("plugin host did not start: {e}");
        }
    });
    let _ = STARTUP.set(work.boxed().shared());
}

/// Runs a plugin host call on the platform runtime, once the host has
/// started: before, it would read packages whose recovery is still under way.
pub fn host<T: Send + 'static>(
    work: impl Future<Output = Result<T, explorer_platform::error::AppError>> + Send + 'static,
) -> Reply<T> {
    Box::pin(async move {
        if let Some(started) = STARTUP.get() {
            started.clone().await;
        }
        crate::model::platform::spawn(work)
            .await
            .map_err(|e| e.to_string())
    })
}

/// The shared lifecycle, on the platform runtime.
pub struct Platform;

impl Packages for Platform {
    fn list(&self) -> Reply<Vec<Package>> {
        Box::pin(async {
            let value =
                host(explorer_platform::installed_plugins::list_installed_plugins()).await?;
            Ok(value
                .as_array()
                .map(|a| a.iter().filter_map(Package::from_value).collect())
                .unwrap_or_default())
        })
    }

    fn install(&self, path: String) -> Reply<Package> {
        Box::pin(async move {
            let value = host(explorer_platform::installed_plugins::install_plugin(path)).await?;
            Package::from_value(&value).ok_or_else(|| "The package was not readable".to_string())
        })
    }

    fn set_enabled(&self, id: String, enabled: bool) -> Reply<()> {
        host(explorer_platform::installed_plugins::set_plugin_package_enabled(id, enabled))
    }

    fn uninstall(&self, id: String) -> Reply<()> {
        host(explorer_platform::installed_plugins::uninstall_plugin(id))
    }
}

#[cfg(any(test, feature = "test-support"))]
mod memory {
    use super::*;

    /// An in-memory catalogue (tests). `failures` makes an operation on a package id fail.
    #[derive(Clone, Default)]
    pub struct Memory(pub Arc<Mutex<MemoryInner>>);

    #[derive(Default)]
    pub struct MemoryInner {
        pub packages: Vec<Package>,
        pub enable_errors: std::collections::HashMap<String, String>,
        pub start_errors: std::collections::HashMap<String, String>,
        pub installable: Vec<(String, Package)>,
        pub calls: Vec<String>,
    }

    fn ready<T: Send + 'static>(v: Result<T, String>) -> Reply<T> {
        Box::pin(async move { v })
    }

    impl Packages for Memory {
        fn list(&self) -> Reply<Vec<Package>> {
            let inner = self.0.lock_or_recover();
            ready(Ok(inner.packages.clone()))
        }

        fn install(&self, path: String) -> Reply<Package> {
            let mut inner = self.0.lock_or_recover();
            inner.calls.push(format!("install {path}"));
            let found = inner
                .installable
                .iter()
                .find(|(p, _)| *p == path)
                .map(|(_, pkg)| pkg.clone());
            match found {
                Some(pkg) => {
                    inner.packages.retain(|p| p.id != pkg.id);
                    inner.packages.push(pkg.clone());
                    ready(Ok(pkg))
                }
                None => ready(Err("Not a plugin package".into())),
            }
        }

        fn set_enabled(&self, id: String, enabled: bool) -> Reply<()> {
            let mut inner = self.0.lock_or_recover();
            inner.calls.push(format!("enable {id} {enabled}"));
            if enabled {
                if let Some(e) = inner.enable_errors.get(&id) {
                    return ready(Err(e.clone()));
                }
            }
            let start_error = enabled
                .then(|| inner.start_errors.get(&id).cloned())
                .flatten();
            match inner.packages.iter_mut().find(|p| p.id == id) {
                Some(p) => {
                    p.enabled = enabled;
                    ready(start_error.map_or(Ok(()), Err))
                }
                None => ready(Err("Plugin package is not installed".into())),
            }
        }

        fn uninstall(&self, id: String) -> Reply<()> {
            let mut inner = self.0.lock_or_recover();
            inner.calls.push(format!("uninstall {id}"));
            inner.packages.retain(|p| p.id != id);
            ready(Ok(()))
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
pub use memory::{Memory, MemoryInner};

/// Per-package failures shown on their rows (#1597): a failure is a fact
/// about one enabled install, so a listing where the package is disabled
/// or gone clears it.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Failures(std::collections::BTreeMap<String, String>);

impl Failures {
    pub fn record(&mut self, id: &str, message: String) {
        self.0.insert(id.to_string(), message);
    }

    pub fn get(&self, id: &str) -> Option<&str> {
        self.0.get(id).map(String::as_str)
    }

    /// Keeps only failures of packages `listing` shows enabled.
    pub fn prune(&mut self, listing: &[Package]) {
        self.0
            .retain(|id, _| listing.iter().any(|p| p.id == *id && p.enabled));
    }
}

/// The plugin host sink the shell installs (`PluginHost`): events reach
/// the UI thread through a channel `ui::plugins_dialog` drains.
pub struct HostSink(pub futures::channel::mpsc::UnboundedSender<(String, Value)>);

/// Tauri's event-name rule, kept so a plugin's notification name behaves
/// the same in both shells (an invalid one is the plugin's RPC error).
pub fn valid_event_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '/' | ':' | '_'))
}

impl explorer_platform::installed_plugins::PluginHost for HostSink {
    fn emit(&self, event: &str, payload: Value) -> Result<(), String> {
        if !valid_event_name(event) {
            return Err(format!("Invalid event name: {event}"));
        }
        self.0
            .unbounded_send((event.to_string(), payload))
            .map_err(|e| e.to_string())
    }

    fn config_file_changed(&self, _filename: &str) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn package(id: &str, enabled: bool) -> Package {
        Package {
            id: id.into(),
            name: id.to_uppercase(),
            description: String::new(),
            version: "1.0.0".into(),
            enabled,
            sdk_version: 3,
        }
    }

    #[test]
    fn a_listed_entry_reads_its_manifest() {
        let p = Package::from_value(&json!({
            "enabled": false, "digest": "x",
            "manifest": {"id": "xnmp.trace-explorer", "name": "Trace Explorer",
                "description": "Traces", "version": "1.4.2", "sdkVersion": 2}
        }))
        .unwrap();
        assert_eq!(p.name, "Trace Explorer");
        assert!(!p.enabled);
        assert_eq!(p.sdk_version, 2);
        assert!(p.matches("trace") && p.matches("1.4") && !p.matches("zzz"));
        assert!(Package::from_value(&json!({"manifest": {}})).is_none());
    }

    #[test]
    fn a_failure_outlives_nothing_but_its_enabled_install() {
        let mut f = Failures::default();
        f.record("a", "could not start".into());
        f.record("b", "could not start".into());
        f.prune(&[package("a", true), package("b", false)]);
        assert_eq!(f.get("a"), Some("could not start"));
        assert_eq!(f.get("b"), None, "disabled");
        f.prune(&[]);
        assert_eq!(f.get("a"), None, "removed");
    }

    #[test]
    fn event_names_follow_the_webview_rule() {
        assert!(valid_event_name("plugin-jobs:event"));
        assert!(!valid_event_name("bad name"));
        assert!(!valid_event_name(""));
    }
}
