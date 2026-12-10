//! The inline rename/create field (`EntryName.svelte`): one line in Details
//! and List (its `<input>`), a box that wraps and grows in height in Tiles
//! (its `<textarea>`, A:181). Both are GPUI input states of one family, so
//! the pane reads and drives either through this.

use std::ops::Range;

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

    /// The field drawn plain (`appearance(false)`): the box around it is
    /// the rename box's, or for `framed` the create row's input look.
    pub fn element(&self, framed: bool) -> AnyElement {
        match self {
            EditField::Line(e) if framed => {
                Input::new(e).small().cleanable(false).into_any_element()
            }
            EditField::Line(e) => Input::new(e)
                .appearance(false)
                .cleanable(false)
                .into_any_element(),
            EditField::Wrap(e) => Textarea::new(e).appearance(false).into_any_element(),
        }
    }
}
