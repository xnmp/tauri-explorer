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
        el.on_drag(self, |grip, pointer, _, cx| cx.new(|_| grip.ghost(pointer)))
    }

    /// Starts the drag from a press the view followed itself.
    pub fn start(self, window: &mut Window, cx: &mut App) {
        let ghost = cx.new(|_| self.ghost(Point::default()));
        cx.start_drag(AnyDrag {
            view: ghost.into(),
            // `AnyDrag` takes an `Arc`; the drag never leaves the UI thread.
            #[allow(clippy::arc_with_non_send_sync)]
            value: std::sync::Arc::new(self),
            cursor_offset: Point::default(),
            cursor_style: None,
            external_payload_source: None,
            on_unclaimed: None,
            outside_image: None,
        });
        window.refresh();
    }

    fn ghost(&self, pointer: Point<Pixels>) -> DragGhost {
        match self.moves {
            Moves::Pane(_) => DragGhost::folder(&self.name, pointer),
            Moves::Preview => DragGhost::new(1, &self.name, None, pointer),
        }
    }
}
