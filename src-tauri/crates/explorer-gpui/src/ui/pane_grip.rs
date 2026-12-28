//! What moves a split pane (#2466), its address bar and its title, dragged
//! to another place among the panes, and what moves the preview to another edge of
//! them all (#2469). Where they go is `ui::workspace::pane_drop`'s.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::*;

use crate::ui::pane::drag_ghost::DragGhost;
use crate::ui::workspace::WorkspaceView;

/// How far from where it was picked up a pane goes before it has a place to
/// go (design px): let go nearer, it stays.
const PICKED_UP: f32 = 40.0;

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
    /// Where the drag began, once it has.
    from: Rc<Cell<Point<Pixels>>>,
}

impl PaneGrip {
    pub fn new(moves: Moves, name: SharedString, source: WeakEntity<WorkspaceView>) -> Self {
        Self {
            moves,
            name,
            source,
            from: Rc::default(),
        }
    }

    pub fn preview(source: WeakEntity<WorkspaceView>) -> Self {
        Self::new(Moves::Preview, "Preview".into(), source)
    }

    /// Whether at `at` it has hardly left where it was picked up.
    pub fn barely_moved(&self, at: Point<Pixels>, scale: f32) -> bool {
        (at - self.from.get()).magnitude() < f64::from(PICKED_UP * scale)
    }

    /// `el` drags the pane. A press that goes nowhere stays `el`'s click.
    pub fn on<E: StatefulInteractiveElement>(self, el: E) -> E {
        el.on_drag(self, |grip, pointer, window, cx| {
            let ghost = grip.picked_up(pointer, window);
            cx.new(|_| ghost)
        })
    }

    /// `el`, a title, drags what it names and says so under the pointer. A
    /// press on it makes its pane the active one, as one in the pane does.
    pub fn title<E: StatefulInteractiveElement + Styled>(self, el: E) -> E {
        let (moves, source) = (self.moves, self.source.clone());
        let el = el.cursor(CursorStyle::OpenHand);
        self.on(el)
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                if let Moves::Pane(id) = moves {
                    // What the title is in would take the keyboard next.
                    window.prevent_default();
                    let _ = source.update(cx, |ws, cx| ws.activate_pane(id, window, cx));
                }
            })
    }

    /// Starts the drag from a press the view followed itself.
    pub fn start(self, window: &mut Window, cx: &mut App) {
        let ghost = self.picked_up(Point::default(), window);
        let ghost = cx.new(|_| ghost);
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

    fn picked_up(&self, pointer: Point<Pixels>, window: &Window) -> DragGhost {
        self.from.set(window.mouse_position());
        match self.moves {
            Moves::Pane(_) => DragGhost::folder(&self.name, pointer),
            Moves::Preview => DragGhost::new(1, &self.name, None, pointer),
        }
    }
}
