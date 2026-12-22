//! A plugin's virtual folder (`demo://`): the pane lists the plugin's fixed
//! tree like any folder, with no watcher or disk read behind it.

use std::sync::Arc;

use explorer_core::dir_arena::DirArenaBuilder;
use gpui_kit::*;

use super::PaneView;
use crate::domain::virtual_folder::{DemoEntry, DEMO_MTIME_SECS};

impl PaneView {
    pub(super) fn load_virtual(
        &mut self,
        ticket: u64,
        path: &str,
        entries: &[DemoEntry],
        cx: &mut Context<Self>,
    ) {
        self.watch = None;
        self.refresh_timer = None;
        let mut arena = DirArenaBuilder::with_capacity(path.to_string(), entries.len());
        for e in entries {
            arena.push(
                e.name.as_bytes(),
                e.dir,
                false,
                false,
                true,
                None,
                e.size,
                Some(DEMO_MTIME_SECS),
                0,
                None,
            );
        }
        if !self.state.apply_load(ticket, Ok(Arc::new(arena.build()))) {
            return;
        }
        self.loading_reveal = (None, false);
        self.follow_graph(None, cx);
        self.repo_scope = None;
        self.read_git_ahead(cx);
        if let Some((_, landing)) = self.on_landing.take_if(|(t, _)| *t == ticket) {
            self.say_landed(landing, true, true, cx);
        }
        self.sync_peek(cx);
        cx.notify();
    }
}
