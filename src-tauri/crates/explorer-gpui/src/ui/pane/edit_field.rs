//! The inline rename/create field (`EntryName.svelte`): one line in Details
//! and List (its `<input>`), a box that wraps and grows in height in Tiles
//! (its `<textarea>`, A:181). Both are GPUI input states of one family, so
//! the pane reads and drives either through this.

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::Sizable as _;
use gpui_kit::*;

pub(super) enum EditField {
    Line(Entity<InputState>),
    Wrap(Entity<TextareaState>),
}

/// The same call on either state.
macro_rules! each {
    ($field:expr, $state:ident => $body:expr) => {
        match $field {
            EditField::Line($state) => $body,
            EditField::Wrap($state) => $body,
        }
    };
}

impl EditField {
    /// A field holding `value` with `select` selected: wrapping for Tiles.
    /// Enter submits (`PressEnter`) in both.
    pub fn new(
        wrap: bool,
        value: SharedString,
        select: Range<usize>,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let field = if wrap {
            EditField::Wrap(cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(1, 12)
                    .submit_on_enter(true)
                    .default_value(value)
            }))
        } else {
            EditField::Line(cx.new(|cx| InputState::new(window, cx).default_value(value)))
        };
        each!(&field, e => e.update(cx, |st, cx| st.set_selected_range(select, cx)));
        field
    }

    pub fn wraps(&self) -> bool {
        matches!(self, EditField::Wrap(_))
    }

    pub fn entity_id(&self) -> EntityId {
        each!(self, e => e.entity_id())
    }

    pub fn value(&self, cx: &App) -> SharedString {
        each!(self, e => e.read(cx).value())
    }

    pub fn selected_range(&self, cx: &App) -> Range<usize> {
        each!(self, e => e.read(cx).selected_range())
    }

    pub fn focus_handle(&self, cx: &App) -> FocusHandle {
        each!(self, e => e.read(cx).focus_handle(cx))
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        each!(self, e => e.update(cx, |st, cx| st.focus(window, cx)))
    }

    pub fn set_value(&self, value: SharedString, window: &mut Window, cx: &mut App) {
        each!(self, e => e.update(cx, |st, cx| st.set_value(value, window, cx)))
    }

    /// Listens to the field's events.
    pub fn subscribe<V: 'static>(
        &self,
        window: &Window,
        cx: &mut Context<V>,
        f: impl Fn(&mut V, &InputEvent, &mut Window, &mut Context<V>) + 'static,
    ) -> Subscription {
        match self {
            EditField::Line(e) => {
                cx.subscribe_in(e, window, move |v, _, ev, w, cx| f(v, ev, w, cx))
            }
            EditField::Wrap(e) => {
                cx.subscribe_in(e, window, move |v, _, ev, w, cx| f(v, ev, w, cx))
            }
        }
    }

    /// The field in `look`.
    pub fn element(&self, look: FieldLook) -> AnyElement {
        match (self, look) {
            (EditField::Line(e), FieldLook::Framed) => {
                Input::new(e).small().cleanable(false).into_any_element()
            }
            // One line `line` tall, whatever line the input's text asks
            // for (its own 1.25rem): the box is the WebView's height.
            (EditField::Line(e), FieldLook::Plain { line, text }) => div()
                .id("rename-line")
                .test_support()
                .flex()
                .items_center()
                .h(line)
                .min_h(line)
                .max_h(line)
                .child(
                    Input::new(e)
                        .appearance(false)
                        .cleanable(false)
                        .px(px(0.))
                        .py(px(0.))
                        .text_size(text),
                )
                .into_any_element(),
            (EditField::Wrap(e), _) => Textarea::new(e).appearance(false).into_any_element(),
        }
    }
}

/// How the field is drawn.
#[derive(Clone, Copy)]
pub(super) enum FieldLook {
    /// The create row's input look.
    Framed,
    /// Plain (`appearance(false)`) inside the rename box, which draws the
    /// edge: one line `line` tall in `text`-sized type.
    Plain { line: Pixels, text: Pixels },
}

/// `child` painted (and hit) only inside `mask`, the clip its anchor sat
/// in: a floating rename box is drawn after the list (`deferred`, so it
/// rises over the neighbouring columns), which would otherwise drop the
/// list's own clip, as the WebView's box is clipped by its scroller
/// (`FileItem.svelte`, `.details-rows`, `.list-scroller`): never past the
/// pane's edge, never over the Details header. `painted` records the
/// clip it was painted in (tests read it).
pub(super) struct Clipped {
    pub child: AnyElement,
    pub mask: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub painted: Rc<Cell<Option<Bounds<Pixels>>>>,
}

impl Clipped {
    fn masked<R>(&self, window: &mut Window, f: impl FnOnce(&mut Window) -> R) -> R {
        match self.mask.get() {
            Some(bounds) => window.with_content_mask(Some(ContentMask { bounds }), f),
            None => f(window),
        }
    }
}

impl Element for Clipped {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let mut child = std::mem::replace(&mut self.child, Empty.into_any_element());
        self.masked(window, |window| child.prepaint(window, cx));
        self.child = child;
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let mut child = std::mem::replace(&mut self.child, Empty.into_any_element());
        self.masked(window, |window| {
            self.painted.set(Some(window.content_mask().bounds));
            child.paint(window, cx)
        });
        self.child = child;
    }
}
