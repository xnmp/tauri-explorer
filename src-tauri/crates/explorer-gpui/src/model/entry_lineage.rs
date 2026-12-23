//! Entry lineage provider port and per-pane lineage state (#1431, #1443, #1449,
//! RM-35).
//!
//! Production (`PlatformEntryLineage`) reads installed plugin manifests and
//! invokes their declared `entryLineage` backend method through
//! `explorer_platform::installed_plugins`. Tests install `ManualEntryLineage`
//! on `AppState` so UI and model tests never touch installed plugins on disk.

#[cfg(any(test, feature = "test-support"))]
use std::collections::HashMap;
use std::collections::HashSet;
#[cfg(any(test, feature = "test-support"))]
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Mutex,
};

pub use explorer_platform::installed_plugins::EntryLineageProvider;

use crate::domain::entry_lineage::{
    project_lineage, EntryLineage, FlatReason, GroupedLineage, LineageLabels, LineageProjection,
    ListingItem,
};

/// Host-side port for querying declarative `entryLineage` providers.
pub trait EntryLineagePort: Send + Sync {
    /// Enabled installed packages that declare `entryLineage`.
    fn providers(&self) -> Vec<EntryLineageProvider>;

    /// Queries `package_id`'s declared `entryLineage` method for `directory`.
    fn query(&self, package_id: &str, directory: &str) -> Result<EntryLineage, String>;
}

/// Default port for tests: no providers installed.
#[cfg(any(test, feature = "test-support"))]
#[derive(Debug, Default)]
pub struct EmptyEntryLineage;

#[cfg(any(test, feature = "test-support"))]
impl EntryLineagePort for EmptyEntryLineage {
    fn providers(&self) -> Vec<EntryLineageProvider> {
        Vec::new()
    }

    fn query(&self, _package_id: &str, _directory: &str) -> Result<EntryLineage, String> {
        Ok(EntryLineage::default())
    }
}

/// Production port backed by `explorer_platform::installed_plugins`.
#[derive(Debug, Default)]
pub struct PlatformEntryLineage;

impl EntryLineagePort for PlatformEntryLineage {
    fn providers(&self) -> Vec<EntryLineageProvider> {
        futures::executor::block_on(super::plugins::host(
            explorer_platform::installed_plugins::list_entry_lineage_providers(),
        ))
        .unwrap_or_default()
    }

    fn query(&self, package_id: &str, directory: &str) -> Result<EntryLineage, String> {
        let value = futures::executor::block_on(super::plugins::host(
            explorer_platform::installed_plugins::query_entry_lineage(
                "main".into(),
                package_id.to_owned(),
                directory.to_owned(),
            ),
        ))?;
        serde_json::from_value(value).map_err(|error| format!("Invalid entry lineage: {error}"))
    }
}

/// Injectable test fake for `AppState::entry_lineage`.
#[cfg(any(test, feature = "test-support"))]
mod manual {
    use super::*;

    #[derive(Debug, Default)]
    pub struct ManualEntryLineage {
        providers: Mutex<Vec<EntryLineageProvider>>,
        responses: Mutex<HashMap<(String, String), EntryLineage>>,
        calls: AtomicUsize,
    }

    impl ManualEntryLineage {
        pub fn new(providers: Vec<EntryLineageProvider>) -> Self {
            Self {
                providers: Mutex::new(providers),
                responses: Mutex::new(HashMap::new()),
                calls: AtomicUsize::new(0),
            }
        }

        pub fn set_response(&self, package_id: &str, directory: &str, lineage: EntryLineage) {
            self.responses
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert((package_id.to_owned(), directory.to_owned()), lineage);
        }

        pub fn call_count(&self) -> usize {
            self.calls.load(Ordering::Acquire)
        }
    }

    impl EntryLineagePort for ManualEntryLineage {
        fn providers(&self) -> Vec<EntryLineageProvider> {
            self.providers
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone()
        }

        fn query(&self, package_id: &str, directory: &str) -> Result<EntryLineage, String> {
            self.calls.fetch_add(1, Ordering::AcqRel);
            Ok(self
                .responses
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&(package_id.to_owned(), directory.to_owned()))
                .cloned()
                .unwrap_or_default())
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
pub use manual::ManualEntryLineage;

/// Per-pane lineage state: offered providers, user hide toggles ("Show <title>"),
/// and the loaded lineage for the pane's current directory.
#[derive(Clone, Debug, Default)]
pub struct PaneLineage {
    offered: Vec<EntryLineageProvider>,
    hidden: HashSet<String>,
    directory: String,
    loaded: Option<(String, EntryLineage)>,
    pub cycle_fallbacks: usize,
}

impl PaneLineage {
    pub fn offered(&self) -> &[EntryLineageProvider] {
        &self.offered
    }

    pub fn set_providers(&mut self, providers: Vec<EntryLineageProvider>) {
        self.offered = providers;
        if let Some((id, _)) = &self.loaded {
            if !self.offered.iter().any(|p| &p.id == id) {
                self.loaded = None;
            }
        }
    }

    pub fn is_shown(&self, id: &str) -> bool {
        !self.hidden.contains(id)
    }

    /// Toggles `"Show <title>"` for `id`. Returns whether it is now shown.
    pub fn toggle_provider(&mut self, id: &str) -> bool {
        if self.hidden.remove(id) {
            true
        } else {
            self.hidden.insert(id.to_owned());
            false
        }
    }

    /// Shows every offered provider, or hides them all when all are shown.
    /// Returns whether they are now shown.
    pub fn toggle_all(&mut self) -> bool {
        let show = self.offered.iter().any(|p| self.hidden.contains(&p.id));
        for provider in &self.offered {
            if show {
                self.hidden.remove(&provider.id);
            } else {
                self.hidden.insert(provider.id.clone());
            }
        }
        show
    }

    /// The first non-hidden offered provider.
    pub fn active_provider(&self) -> Option<&EntryLineageProvider> {
        self.offered.iter().find(|p| !self.hidden.contains(&p.id))
    }

    pub fn set_directory(&mut self, directory: &str) {
        if self.directory != directory {
            self.directory = directory.to_owned();
            self.loaded = None;
        }
    }

    pub fn directory(&self) -> &str {
        &self.directory
    }

    /// Records a loaded lineage for `directory` + `provider_id`. Returns `true`
    /// when the revision changed (or no lineage was loaded yet).
    pub fn apply_loaded(
        &mut self,
        directory: &str,
        provider_id: &str,
        lineage: EntryLineage,
    ) -> bool {
        if self.directory != directory {
            return false;
        }
        if let Some((current_id, current)) = &self.loaded {
            if current_id == provider_id && current.revision == lineage.revision {
                return false;
            }
        }
        self.loaded = Some((provider_id.to_owned(), lineage));
        true
    }

    /// Current lineage for the active provider, if loaded.
    pub fn current(&self) -> Option<&EntryLineage> {
        let active = self.active_provider()?;
        let (id, lineage) = self.loaded.as_ref()?;
        (id == &active.id).then_some(lineage)
    }

    /// Projects the active lineage onto `listing`.
    pub fn projection(
        &mut self,
        listing: &[ListingItem],
        windows: bool,
    ) -> Option<LineageProjection> {
        let lineage = self.current()?.clone();
        let proj = project_lineage(listing, &lineage, windows);
        if matches!(proj, LineageProjection::Flat(FlatReason::Cycle)) {
            self.cycle_fallbacks += 1;
        }
        Some(proj)
    }

    /// Normalized prompt/title labels for the active lineage, if the provider
    /// supplied a `labels` map (#1449).
    pub fn labels(&self, windows: bool) -> Option<LineageLabels> {
        let lineage = self.current()?;
        LineageLabels::normalize(lineage.labels.as_ref(), windows)
    }
}

/// If a revealed file sat at depth 0 before lineage grouping arrived and has
/// now been regrouped under a closed parent, returns the peek chain to open
/// (#1443). A file hidden by a user collapse is never reopened.
pub fn late_reveal_chain(
    revealed_path: &str,
    was_depth_zero: bool,
    projection: &GroupedLineage,
) -> Option<Vec<String>> {
    if !was_depth_zero {
        return None;
    }
    let chain = projection.reveal_chain(revealed_path);
    (!chain.is_empty()).then_some(chain)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::entry_lineage::LineageParent;
    use std::collections::BTreeMap;

    #[test]
    fn pane_lineage_toggles_providers_dedups_revisions_and_handles_late_reveal() {
        let mut pane = PaneLineage::default();
        pane.set_providers(vec![EntryLineageProvider {
            package_id: "xnmp.trace-explorer".into(),
            id: "trace.lineage".into(),
            title: "Traces".into(),
            method: "entry_lineage".into(),
        }]);
        pane.set_directory("/pics");
        assert!(pane.is_shown("trace.lineage"));
        assert_eq!(pane.active_provider().unwrap().id, "trace.lineage");

        let mut parents = BTreeMap::new();
        parents.insert(
            "/pics/b.png".into(),
            vec![LineageParent::Entry {
                path: "/pics/a.png".into(),
            }],
        );
        let lineage = EntryLineage {
            revision: "1.abc".into(),
            parents,
            labels: None,
        };
        assert!(pane.apply_loaded("/pics", "trace.lineage", lineage.clone()));
        // Same revision is a no-op.
        assert!(!pane.apply_loaded("/pics", "trace.lineage", lineage));

        let listing = vec![
            ListingItem {
                path: "/pics/a.png".into(),
                name: "a.png".into(),
                is_dir: false,
            },
            ListingItem {
                path: "/pics/b.png".into(),
                name: "b.png".into(),
                is_dir: false,
            },
        ];
        let Some(LineageProjection::Grouped(grouped)) = pane.projection(&listing, false) else {
            panic!("expected grouped");
        };
        assert_eq!(
            late_reveal_chain("/pics/b.png", true, &grouped),
            Some(vec!["/pics/a.png".into()])
        );
        assert_eq!(late_reveal_chain("/pics/b.png", false, &grouped), None);

        // Turning off "Show Traces" disables grouping.
        assert!(!pane.toggle_provider("trace.lineage"));
        assert!(pane.active_provider().is_none());
        assert!(pane.projection(&listing, false).is_none());
    }
}
