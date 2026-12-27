//! What moves a split pane (#2466): its address bar and its title, dragged
//! onto another pane's edge (`ui::workspace::pane_drop`).

use gpui_kit::*;

use crate::ui::pane::drag_ghost::DragGhost;
use crate::ui::workspace::WorkspaceView;

/// A pane being dragged, and what makes an element drag it.
#[derive(Clone)]
pub struct PaneGrip {
    pub pane: u64,
    /// Its folder's name, for the drag's ghost.
    pub name: SharedString,
    /// The window it is in.
    pub source: WeakEntity<WorkspaceView>,
}

impl PaneGrip {
    /// `el` drags the pane. A press that goes nowhere stays `el`'s click.
    pub fn on<E: StatefulInteractiveElement>(self, el: E) -> E {
        el.on_drag(self, |grip, pointer, _, cx| {
            cx.new(|_| DragGhost::folder(&grip.name, pointer))
        })
    }
}
