//! The plugin file view a pane shows (ADR 0035): its backend session, the
//! groups the backend sent, and the layout last made of them. What the pane
//! draws and answers keys from; how it is drawn is `ui::pane::file_view`.

use std::rc::Rc;

use explorer_platform::installed_plugins::file_view::{
    FileItem, FileReference, FileVersion, FileViewUpdate,
};

use crate::domain::file_view::{Groups, Layout, Sizes};
use crate::domain::linked_tiles::Memory;

#[derive(Debug, Clone)]
pub struct FileView {
    pub package_id: String,
    pub package_version: String,
    /// The view's id in the plugin's manifest.
    pub view_id: String,
    pub title: String,
    pub session: String,
    pub directory: String,
    pub groups: Groups,
    /// Whether the backend has answered at all.
    pub loaded: bool,
    memory: Memory,
    layout: Option<(LayoutKey, Rc<Layout>)>,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct LayoutKey {
    pub projection: u64,
    pub groups: u64,
    pub creating: bool,
    pub filtered: bool,
    pub sizes: Sizes,
}

/// A file shown by the view that is not in the folder's listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LooseFile {
    pub path: String,
    pub version: Option<FileVersion>,
}

impl FileView {
    pub fn new(
        session: String,
        package_id: String,
        package_version: String,
        view_id: String,
        title: String,
        directory: String,
    ) -> Self {
        Self {
            session,
            package_id,
            package_version,
            view_id,
            title,
            directory,
            groups: Groups::default(),
            loaded: false,
            memory: Memory::default(),
            layout: None,
        }
    }

    /// Takes an update of this view's session; returns whether it changed
    /// what is shown.
    pub fn receive(&mut self, update: FileViewUpdate) -> Result<bool, String> {
        // An update that only reports an error leaves what is shown.
        let changed = update.error.is_some() || self.groups.receive(update)?;
        self.loaded |= changed;
        Ok(changed)
    }

    /// The layout last made.
    pub fn layout(&self) -> Option<&Rc<Layout>> {
        self.layout.as_ref().map(|(_, layout)| layout)
    }

    pub(super) fn layout_for(
        &mut self,
        key: LayoutKey,
        build: impl FnOnce(&Groups, &mut Memory) -> Layout,
    ) -> Rc<Layout> {
        if let Some((_, layout)) = self.layout.as_ref().filter(|(k, _)| *k == key) {
            return layout.clone();
        }
        let layout = Rc::new(build(&self.groups, &mut self.memory));
        self.layout = Some((key, layout.clone()));
        layout
    }

    /// The version of `path` when the view shows it.
    pub fn file(&self, path: &str) -> Option<LooseFile> {
        let version = match self.groups.find(path) {
            Some((_, Some(FileItem { version, .. }))) => *version,
            Some((group, None)) => group.version,
            None => self.reference(path)?.version,
        };
        Some(LooseFile {
            path: path.to_string(),
            version,
        })
    }

    fn reference(&self, path: &str) -> Option<&FileReference> {
        self.groups.reference(path)
    }
}
