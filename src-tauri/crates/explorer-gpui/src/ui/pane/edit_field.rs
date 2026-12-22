//! The inline rename/create field (`EntryName.svelte`): one line in Details
//! and List (its `<input>`), a box that wraps and grows in height in Tiles
//! (its `<textarea>`, A:181). Both are GPUI input states of one family, so
//! the pane reads and drives either through this.

use std::ops::Range;
use std::rc::Rc;

use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::Sizable as _;
use gpui_kit::*;

use crate::domain::word_boundary::{self, Outcome, WordEdit};
use crate::ui::field::{Field, TextField};
use crate::ui::theme::Tokens;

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
                let mut state = TextareaState::new(window, cx)
                    .auto_grow(1, WRAP_MAX_ROWS)
                    .submit_on_enter(true)
                    .default_value(value);
                // `.tile-rename { text-align: center }`: each wrapped row
                // centred on its own (the vendored kit's row alignment).
                state.set_row_align(Some(TextAlign::Center), cx);
                // `overflow: hidden`: the box grows to its text and never
                // scrolls, so it draws no scrollbar (the editor's own
                // would flash a thumb whenever a wrap lands a frame before
                // the box grows).
                state.set_scrollbar_renderer(Some(Rc::new(|_, _, _| Empty.into_any_element())));
                state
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

    /// Applies a word command with the WebView's boundaries
    /// (`domain::word_boundary`, #1746) instead of the kit's.
    pub fn word_edit(&self, command: WordEdit, extend: bool, window: &mut Window, cx: &mut App) {
        each!(self, e => e.update(cx, |st, cx| {
            let text = st.value();
            match word_boundary::apply(
                &text,
                st.selected_range(),
                st.is_selection_reversed(),
                command,
                extend,
            ) {
                Outcome::Select { range, reversed } => {
                    st.set_selected_range_with_direction(range, reversed, cx)
                }
                Outcome::Delete(range) if !range.is_empty() => {
                    st.set_selected_range(range, cx);
                    st.replace("", window, cx);
                }
                Outcome::Delete(_) => {}
            }
        }))
    }

    pub fn set_value(&self, value: SharedString, window: &mut Window, cx: &mut App) {
        each!(self, e => e.update(cx, |st, cx| st.set_value(value, window, cx)))
    }

    /// How many rows the draft was last laid out in (one for a one-line
    /// field).
    pub fn rows(&self, cx: &App) -> usize {
        match self {
            EditField::Line(_) => 1,
            EditField::Wrap(e) => e.read(cx).display_map().wrap_row_count().max(1),
        }
    }

    /// The wrapping box's rows step exactly `pitch` apart (`line-height:
    /// 1.4` at the zoom, unrounded: PX2-N2); the one-line field keeps its
    /// line.
    pub fn set_line_pitch(&self, pitch: Pixels, cx: &mut App) {
        if let EditField::Wrap(e) = self {
            e.update(cx, |st, cx| st.set_line_pitch(Some(pitch), cx));
        }
    }

    /// Wraps a new wrapping field's draft at `wrap` across before its first
    /// layout, so [`Self::rows`] is right on the first frame.
    pub fn prewrap(&self, text: Pixels, wrap: Pixels, cx: &mut App) {
        if let EditField::Wrap(e) = self {
            let font = font(crate::ui::theme::ui_font_family(cx));
            e.update(cx, |st, cx| {
                st.prewrap(font, text, wrap + px(WRAP_RESERVE), cx)
            });
        }
    }

    /// The draft as last laid out, one string per drawn line: the wrapping
    /// box's soft-wrapped rows, the one-line field's single line.
    pub fn drawn_lines(&self, cx: &App) -> Vec<String> {
        match self {
            EditField::Wrap(e) => crate::ui::field::wrapped_rows(e.read(cx)),
            EditField::Line(e) => vec![e.read(cx).value().to_string()],
        }
    }

    /// Where the draft's first character was last drawn (window px), if
    /// it was laid out.
    pub fn text_start(&self, cx: &App) -> Option<Bounds<Pixels>> {
        let first = self.value(cx).chars().next()?.len_utf8();
        self.range_bounds(0..first, cx)
    }

    /// Where the draft's bytes `range` (on one drawn line) were last laid
    /// out (window px).
    pub fn range_bounds(&self, range: Range<usize>, cx: &App) -> Option<Bounds<Pixels>> {
        each!(self, e => e.read(cx).range_to_bounds(&range))
    }

    /// A press on the rename box's own frame (its padding or edge), which
    /// in the WebView is the `<input>`'s or `<textarea>`'s and places the
    /// caret: handled as a press on the text at the nearest point of
    /// `text`, the box's content area (TXT-R2). A press already inside
    /// `text` is the editor's own and is left to it.
    pub fn press_frame(
        &self,
        event: &MouseDownEvent,
        text: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(at) = nearest_inside(event.position, text) else {
            return;
        };
        let event = MouseDownEvent {
            position: at,
            ..event.clone()
        };
        each!(self, e => e.update(cx, |st, cx| st.press(&event, window, cx)))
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
            // `.new-folder-input` (`InlineNewFolder.svelte:253-276`): the
            // shared field frame, accent-edged, red on an invalid name.
            (EditField::Line(e), FieldLook::Framed { invalid, centred }) => {
                let class = if centred {
                    Field::NewFolderTile
                } else {
                    Field::NewFolder
                };
                TextField::new("new-folder-input", class, e)
                    .invalid(invalid)
                    .centred(centred)
                    .w_full()
                    .into_any_element()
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
            // The Tiles box (`.tile-rename`): its text wraps at `wrap`
            // across, whatever the box's width now, each row centred in
            // the box's `inner` width (`text-align: center`). The kit's
            // multi-line editor insets its text by its padding and wraps
            // short of its right edge by a reserve, so it is laid out that
            // much wider; an editor as wide as the box wrapped ~30px before
            // the box was full (RN: `h.pn` / `g`). A width that followed
            // the box would change the wrap at every keystroke, and the kit
            // takes a new wrap width's row count a frame late: the box
            // would flash a line taller. The editor's text area (inset and
            // reserve included) is symmetric about its centre, which is
            // put on the box's centre, so a centred row is centred in the
            // box; the editor overhangs the box on both sides and is
            // clipped to it (`overflow: hidden`), so a press beside the box
            // is not the field's.
            (
                EditField::Wrap(e),
                FieldLook::Wrapped {
                    line,
                    text,
                    wrap,
                    inner,
                },
            ) => {
                let editor = wrap + px(WRAP_INSET * 2. + WRAP_RESERVE);
                div()
                    .w(inner)
                    .overflow_hidden()
                    .child(
                        div()
                            .id("rename-wrap")
                            .test_support()
                            .flex_none()
                            .w(editor)
                            .ml((inner - editor) / 2.)
                            .child(
                                Textarea::new(e)
                                    .appearance(false)
                                    .xsmall()
                                    .text_size(text)
                                    .line_height(line),
                            ),
                    )
                    .into_any_element()
            }
            (EditField::Wrap(e), _) => Textarea::new(e).appearance(false).into_any_element(),
            (EditField::Line(e), FieldLook::Wrapped { line, text, .. }) => {
                EditField::Line(e.clone()).element(FieldLook::Plain { line, text })
            }
        }
    }
}

/// `at` moved into `area` (a hair inside its far edges, which hit testing
/// leaves out), or `None` when it is inside already or `area` is empty.
fn nearest_inside(at: Point<Pixels>, area: Bounds<Pixels>) -> Option<Point<Pixels>> {
    if area.size.width <= px(1.) || area.size.height <= px(1.) || area.contains(&at) {
        return None;
    }
    let clamp = |v: Pixels, lo: Pixels, len: Pixels| v.max(lo).min(lo + len - px(0.5));
    Some(point(
        clamp(at.x, area.left(), area.size.width),
        clamp(at.y, area.top(), area.size.height),
    ))
}

/// The Tiles box grows to every line of its draft (`autoSizeRename`'s
/// `scrollHeight`, uncapped); a 255-byte name of the widest glyphs needs
/// about 20 lines at the widest box, so only a draft far past any name
/// the platform accepts meets this cap.
const WRAP_MAX_ROWS: usize = 64;

/// The multi-line editor's own inset across at `xsmall`
/// (`gpui_component::Size::XSmall.input_px()`; 0 down).
const WRAP_INSET: f32 = 4.0;
/// How far short of its right edge the multi-line editor wraps
/// (`gpui-base` `input::base::element::RIGHT_MARGIN`).
const WRAP_RESERVE: f32 = 10.0;

/// The create row's framed input's height as drawn ([`FieldLook::Framed`]):
/// its line inside its padding and 1px border.
pub(super) fn framed_height(tk: &Tokens) -> Pixels {
    let look = Field::NewFolder.look();
    tk.px(look.line) + tk.px(look.pad.0) * 2. + px(2.)
}

/// How the field is drawn.
#[derive(Clone, Copy)]
pub(super) enum FieldLook {
    /// The create row's input (`.new-folder-input`): red-edged when
    /// `invalid`, its text centred in Tiles (`.tile-new-folder-input`).
    Framed { invalid: bool, centred: bool },
    /// Plain (`appearance(false)`) inside the rename box, which draws the
    /// edge: one line `line` tall in `text`-sized type.
    Plain { line: Pixels, text: Pixels },
    /// Plain inside the Tiles box: `line`-tall lines of `text`-sized type
    /// wrapping at `wrap` across, centred in the box's `inner` width.
    Wrapped {
        line: Pixels,
        text: Pixels,
        wrap: Pixels,
        inner: Pixels,
    },
}
