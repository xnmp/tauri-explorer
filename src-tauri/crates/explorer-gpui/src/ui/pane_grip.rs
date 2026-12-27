//! What moves a split pane (#2466), its address bar and its title, dragged
//! onto another pane's edge, and what moves the preview to another edge of
//! them all (#2469). Where they go is `ui::workspace::pane_drop`'s.

use gpui_kit::*;

use crate::ui::pane::drag_ghost::DragGhost;
use crate::ui::workspace::WorkspaceView;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Moves {
    Pane(u64),
    Preview,
}

/// A pane being dragged, and what makes an element drag it.
#[derive(Clone)]
pub struct PaneGrip {
    pub moves: Moves,
    /// Its folder's name, or the preview's, for the drag's ghost.
    pub name: SharedString,
    /// The window it is in.
    pub source: WeakEntity<WorkspaceView>,
}

impl PaneGrip {
    pub fn preview(source: WeakEntity<WorkspaceView>) -> Self {
        Self {
            moves: Moves::Preview,
            name: "Preview".into(),
            source,
        }
    }

    /// `el` drags the pane. A press that goes nowhere stays `el`'s click.
    pub fn on<E: StatefulInteractiveElement>(self, el: E) -> E {
        el.on_drag(self, |grip, pointer, _, cx| {
            cx.new(|_| match grip.moves {
                Moves::Pane(_) => DragGhost::folder(&grip.name, pointer),
                Moves::Preview => DragGhost::new(1, &grip.name, None, pointer),
            })
        })
    }
}
