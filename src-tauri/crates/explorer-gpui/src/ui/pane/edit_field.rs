//! The inline rename/create field (`EntryName.svelte`): one line in Details
//! and List (its `<input>`), a box that wraps and grows in height in Tiles
//! (its `<textarea>`, A:181). Both are GPUI input states of one family, so
//! the pane reads and drives either through this.

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::component::input::{
    DisplayPoint, Input, InputEvent, InputState, Textarea, TextareaState,
};
use gpui_kit::component::Sizable as _;
use gpui_kit::*;

use crate::ui::field::{Field, TextField};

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
                // A `<textarea>` is `white-space: pre-wrap`: spaces ending a
                // row hang past the box's edge (TXT-R1).
                state.set_hanging_spaces(true, cx);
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

    /// The draft as last laid out, one string per drawn line: the wrapping
    /// box's soft-wrapped rows, the one-line field's single line.
    pub fn drawn_lines(&self, cx: &App) -> Vec<String> {
        let value = self.value(cx).to_string();
        let EditField::Wrap(e) = self else {
            return vec![value];
        };
        let map = e.read(cx).display_map();
        let mut starts: Vec<usize> = (0..map.wrap_row_count().max(1))
            .map(|row| map.display_pos_to_buffer_pos(DisplayPoint::new(row, 0)).col)
            .filter(|&col| col <= value.len() && value.is_char_boundary(col))
            .collect();
        starts.dedup();
        starts
            .iter()
            .zip(starts.iter().skip(1).chain(std::iter::once(&value.len())))
            .map(|(&a, &b)| value[a..b].to_string())
            .collect()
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
                TextField::new("new-folder-input", Field::NewFolder, e)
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
    /// Moves the child across by this many px when it is placed: a Tiles
    /// box's offset from its name, which its anchor works out from this
    /// frame's layout before the deferred box is placed (`None`: none).
    pub shift: Option<Rc<Cell<f32>>>,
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
        let shift = self
            .shift
            .as_ref()
            .map(|s| s.get())
            .filter(|s| s.is_finite())
            .unwrap_or(0.0);
        self.masked(window, |window| {
            window.with_element_offset(point(px(shift), px(0.)), |window| {
                child.prepaint(window, cx)
            })
        });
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
