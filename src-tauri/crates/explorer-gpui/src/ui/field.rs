//! Native GPUI text fields and toolbar pills.
//!
//! `gpui_kit`'s `Input`/`Textarea` handle editing at `appearance(false)`;
//! [`TextField`] wraps them in one of three semantic field styles
//! ([`FieldStyle::Default`], [`FieldStyle::Compact`], [`FieldStyle::Inline`]).
//! Resizable multi-line fields share [`AreaResize`] for vertical corner-grip
//! dragging. Toolbar filter/address inputs use [`pill`] and [`pill_input`].

use gpui_kit::component::input::{DisplayPoint, Input, InputState, Textarea, TextareaState};
use gpui_kit::component::Sizable as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::theme::{Rgba, ThemeTokens};
use crate::ui::theme::{self, hsla, Tokens};

/// Default line-height multiplier for UI text.
pub use crate::domain::dialog::NORMAL_LINE;

/// Semantic text-field classes. Callers pick the role; [`Field::style`] maps
/// every class to one of three visual styles ([`FieldStyle`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Modal,
    PrDescription,
    GraphPrompt,
    PluginPrompt,
    Settings,
    PluginSetting,
    BranchFilter,
    Report,
    NewFolder,
    NewFolderTile,
    TabRename,
    SettingsSearch,
    KeybindingsSearch,
    PluginsSearch,
    WorkspaceName,
    WorkspaceRename,
}

/// The three native GPUI text-field visual styles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldStyle {
    /// Standard dialog and form inputs / textareas.
    Default,
    /// Compact search, filter, and settings inputs.
    Compact,
    /// Inline in-place rename and create inputs (accent-bordered at rest).
    Inline,
}

/// Box metrics and typography for a [`Field`].
#[derive(Debug, Clone, Copy)]
pub struct Look {
    /// Padding `(vertical, horizontal)` in design px.
    pub pad: (f32, f32),
    /// Font size in design px.
    pub text: f32,
    /// Single line height in design px.
    pub line: f32,
    /// Corner radius in design px.
    pub radius: f32,
    /// Inline editors highlight their border with the accent colour at rest.
    pub accent_at_rest: bool,
    /// Render in the monospace font family.
    pub mono: bool,
}

impl Field {
    /// Maps this field role to one of the three semantic visual styles.
    pub const fn style(self) -> FieldStyle {
        match self {
            Field::NewFolder | Field::NewFolderTile | Field::TabRename => FieldStyle::Inline,
            Field::Settings
            | Field::PluginSetting
            | Field::BranchFilter
            | Field::SettingsSearch
            | Field::PluginsSearch
            | Field::WorkspaceRename => FieldStyle::Compact,
            Field::Modal
            | Field::PrDescription
            | Field::GraphPrompt
            | Field::PluginPrompt
            | Field::Report
            | Field::KeybindingsSearch
            | Field::WorkspaceName => FieldStyle::Default,
        }
    }

    /// Visual metrics for this field.
    pub fn look(self) -> Look {
        let mono = matches!(self, Field::GraphPrompt);
        match self.style() {
            FieldStyle::Default => Look {
                pad: (8., 10.),
                text: 14.,
                line: 14. * NORMAL_LINE,
                radius: 8.,
                accent_at_rest: false,
                mono,
            },
            FieldStyle::Compact => Look {
                pad: (5., 8.),
                text: 13.,
                line: 13. * NORMAL_LINE,
                radius: 6.,
                accent_at_rest: false,
                mono,
            },
            FieldStyle::Inline => Look {
                pad: (2., 6.),
                text: 13.,
                line: 13. * NORMAL_LINE,
                radius: 4.,
                accent_at_rest: true,
                mono,
            },
        }
    }

    /// Placeholder colour under theme `t`.
    pub fn placeholder(self, t: &ThemeTokens) -> Rgba {
        t.text_tertiary
    }

    /// Pointer cursor over this field.
    pub fn cursor(self, disabled: bool) -> CursorStyle {
        if disabled {
            CursorStyle::OperationNotAllowed
        } else {
            CursorStyle::IBeam
        }
    }

    /// Minimum height (border box, design px) for a resizable textarea.
    pub fn min_height(self) -> f32 {
        match self {
            Field::Report => 130.,
            _ => 0.,
        }
    }

    /// Natural border-box height (design px) for `rows` lines of text.
    pub fn height(self, rows: usize) -> f32 {
        let look = self.look();
        look.pad.0 * 2. + look.line * rows.max(1) as f32 + 2.
    }
}

/// A text area's text as last wrapped, one string per display row.
pub fn wrapped_rows(state: &TextareaState) -> Vec<String> {
    let value = state.value().to_string();
    let map = state.display_map();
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

/// Default placeholder colour for bare inputs without a theme token.
pub const UA_PLACEHOLDER: Rgba = Rgba::hex(0xa9a9a9);

/// The engine whose textarea resizing the shell follows here: WebView2's
/// Chromium on Windows, WebKit elsewhere (`TXT-R4`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Engine {
    WebKit,
    Chromium,
}

impl Engine {
    pub const HOST: Engine = if cfg!(windows) {
        Engine::Chromium
    } else {
        Engine::WebKit
    };

    /// The least a corner grip makes a textarea (border box, design px),
    /// from its height when first dragged and its minimum height: WebKit
    /// keeps it at least as tall as it opened; Chromium lets it shrink to
    /// the minimum, else to 15px.
    pub fn grip_floor(self, first: f32, css_min: f32) -> f32 {
        match self {
            Engine::WebKit => first.max(css_min),
            Engine::Chromium => css_min.max(15.),
        }
    }
}

/// Bare inputs rendered without a [`TextField`] frame (pickers, search bars,
/// commit boxes, toolbar pills). All share the theme's tertiary placeholder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Prompt {
    QuickOpen,
    Palette,
    OptionPicker,
    ContentSearch,
    ContentFilter,
    ScmFilter,
    CommitMessage,
    ThemePicker,
    Pill,
}

impl Prompt {
    /// Placeholder colour under theme `t`.
    pub fn placeholder(self, t: &ThemeTokens) -> Rgba {
        t.text_tertiary
    }
}

/// An editor whose placeholder colour can be updated for the active theme.
pub trait Placeholder {
    fn paint_placeholder(&self, colour: Hsla, cx: &mut App);
}

impl Placeholder for Entity<InputState> {
    fn paint_placeholder(&self, colour: Hsla, cx: &mut App) {
        self.update(cx, |s, _| s.set_placeholder_color(Some(colour)));
    }
}

impl Placeholder for Entity<TextareaState> {
    fn paint_placeholder(&self, colour: Hsla, cx: &mut App) {
        self.update(cx, |s, _| s.set_placeholder_color(Some(colour)));
    }
}

/// Paints `editor`'s placeholder using `prompt`'s colour under the active theme.
pub fn prompt_placeholder(editor: &impl Placeholder, prompt: Prompt, tk: &Tokens, cx: &mut App) {
    editor.paint_placeholder(hsla(prompt.placeholder(&tk.t)), cx);
}

enum Editor {
    Line(Entity<InputState>),
    Area(Entity<TextareaState>, usize),
}

/// A framed text input or multi-line textarea styled via [`Field`].
#[derive(IntoElement)]
pub struct TextField {
    id: ElementId,
    field: Field,
    editor: Editor,
    disabled: bool,
    invalid: bool,
    centred: bool,
    resize: Option<Entity<AreaResize>>,
    style: StyleRefinement,
}

/// Upper bound on a vertically resized textarea's height (design px).
pub const AREA_MAX_HEIGHT: f32 = 1200.;

/// Clamps a vertical resize drag from `start` by `travel` between `min` and
/// [`AREA_MAX_HEIGHT`], ignoring non-finite deltas.
pub fn dragged_height(start: f32, travel: f32, min: f32) -> f32 {
    let to = start + travel;
    let to = if to.is_finite() { to } else { start };
    to.min(AREA_MAX_HEIGHT).max(min)
}

/// Vertical resize state for a multi-line [`TextField`] ([`TextField::resizable`]).
#[derive(Debug, Default)]
pub struct AreaResize {
    /// Dragged border-box height (design px), once resized.
    height: Option<f32>,
    /// Active drag origin: `(pointer_y, start_height)`.
    from: Option<(f32, f32)>,
}

impl AreaResize {
    /// The dragged border-box height (design px), if resized.
    pub fn height(&self) -> Option<f32> {
        self.height
    }
}

struct AreaGrip(EntityId);

struct AreaGripView;

impl Render for AreaGripView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

impl TextField {
    /// A single-line text field.
    pub fn new(id: impl Into<ElementId>, field: Field, state: &Entity<InputState>) -> Self {
        Self::with(id, field, Editor::Line(state.clone()))
    }

    /// A multi-line text field `rows` lines tall that wraps and scrolls.
    pub fn area(
        id: impl Into<ElementId>,
        field: Field,
        state: &Entity<TextareaState>,
        rows: usize,
    ) -> Self {
        Self::with(id, field, Editor::Area(state.clone(), rows.max(1)))
    }

    fn with(id: impl Into<ElementId>, field: Field, editor: Editor) -> Self {
        TextField {
            id: id.into(),
            field,
            editor,
            disabled: false,
            invalid: false,
            centred: false,
            resize: None,
            style: StyleRefinement::default(),
        }
    }

    /// Enables a bottom-right corner grip that drags this textarea's height.
    pub fn resizable(mut self, resize: &Entity<AreaResize>) -> Self {
        self.resize = Some(resize.clone());
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Marks the field as invalid (critical border colour).
    pub fn invalid(mut self, invalid: bool) -> Self {
        self.invalid = invalid;
        self
    }

    /// Centres single-line input text.
    pub fn centred(mut self, centred: bool) -> Self {
        self.centred = centred;
        self
    }
}

impl Styled for TextField {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

/// Horizontal inset built into `gpui_kit`'s `xsmall` `Textarea`, subtracted
/// from the outer frame's horizontal padding.
pub(crate) const AREA_INSET: f32 = 4.0;

impl RenderOnce for TextField {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let tk = Tokens::get(cx);
        let look = self.field.look();
        let focused = match &self.editor {
            Editor::Line(e) => e.read(cx).focus_handle(cx).is_focused(window),
            Editor::Area(e, _) => e.read(cx).focus_handle(cx).is_focused(window),
        };
        let placeholder = hsla(self.field.placeholder(&tk.t));
        match &self.editor {
            Editor::Line(e) => e.paint_placeholder(placeholder, cx),
            Editor::Area(e, _) => e.paint_placeholder(placeholder, cx),
        }

        let fill = tk.t.control_fill;
        let hover = tk.t.control_fill_secondary;
        let stroke = if self.invalid {
            tk.t.critical
        } else if (focused && !self.disabled) || look.accent_at_rest {
            tk.t.accent
        } else {
            tk.t.control_stroke
        };
        let opacity = if self.disabled { 0.5 } else { 1.0 };
        let (pad_y, pad_x) = look.pad;
        let inset = match self.editor {
            Editor::Line(_) => 0.,
            Editor::Area(..) => AREA_INSET,
        };

        let grip = match (&self.editor, &self.resize) {
            (Editor::Area(_, rows), Some(resize)) => {
                let natural = self.field.height(*rows);
                let floor = Engine::HOST.grip_floor(natural, self.field.min_height());
                Some(area_grip_with_id("area-grip", resize, natural, floor, &tk))
            }
            _ => None,
        };

        let editor = match self.editor {
            Editor::Line(e) => Styled::h(
                Input::new(&e)
                    .appearance(false)
                    .cleanable(false)
                    .disabled(self.disabled)
                    .px(px(0.))
                    .py(px(0.))
                    .text_size(tk.text_px(look.text))
                    .when(self.centred, |i| i.text_center()),
                tk.px(look.line),
            )
            .into_any_element(),
            Editor::Area(e, rows) => {
                let natural = self.field.height(rows);
                let extra = self
                    .resize
                    .as_ref()
                    .and_then(|r| r.read(cx).height)
                    .map_or(0., |h| h - natural);
                Textarea::new(&e)
                    .appearance(false)
                    .disabled(self.disabled)
                    .xsmall()
                    .text_size(tk.text_px(look.text))
                    .line_height(tk.px(look.line))
                    .h(tk.px((look.line * rows as f32 + extra).max(0.)))
                    .into_any_element()
            }
        };

        let mut frame = div()
            .id(self.id)
            .relative()
            .flex()
            .items_center()
            .min_w_0()
            .bg(hsla(fill))
            .rounded(tk.radius(look.radius))
            .border_1()
            .border_color(hsla(stroke))
            .text_color(tk.c(|t| t.text_primary))
            .when(look.mono, |d| d.font_family(theme::css_monospace(cx)))
            .opacity(opacity)
            .cursor(self.field.cursor(self.disabled))
            .when(!self.disabled && !look.accent_at_rest, |d| {
                d.hover(move |s| s.bg(hsla(hover)))
            });
        if !self.invalid {
            frame = crate::ui::bevel::field(frame, &tk);
        }
        frame.style().refine(&self.style);
        frame
            .py(tk.px(pad_y))
            .px(tk.px(pad_x - inset))
            .child(div().flex_1().min_w_0().child(editor))
            .children(grip)
            .test_support()
    }
}

/// Bottom-right resize grip for a vertically resizable textarea.
pub(crate) fn area_grip_with_id(
    grip_id: &'static str,
    resize: &Entity<AreaResize>,
    natural: f32,
    floor: f32,
    tk: &Tokens,
) -> AnyElement {
    let id = resize.entity_id();
    let scale = tk.scale;
    let down = resize.clone();
    let moved = resize.clone();
    div()
        .id(grip_id)
        .test_support()
        .absolute()
        .right(tk.px(1.))
        .bottom(tk.px(1.))
        .size(tk.px(10.))
        .cursor(CursorStyle::ResizeUpDown)
        .child(crate::ui::icons::artwork_image(
            crate::ui::icons::glyph("resize-grip", tk.t.text_tertiary),
            f32::from(tk.px(10.)),
        ))
        .on_mouse_down(MouseButton::Left, move |e, _, cx| {
            let y = f32::from(e.position.y);
            down.update(cx, |r, _| r.from = Some((y, r.height.unwrap_or(natural))));
            cx.stop_propagation();
        })
        .on_drag(AreaGrip(id), |_, _, _, cx| cx.new(|_| AreaGripView))
        .on_drag_move::<AreaGrip>(move |e, window, cx| {
            if e.drag(cx).0 != id {
                return;
            }
            let y = f32::from(e.event.position.y);
            let changed = moved.update(cx, |r, cx| {
                let Some((y0, h0)) = r.from else {
                    return false;
                };
                let next = dragged_height(h0, (y - y0) / scale, floor);
                let changed = r.height != Some(next);
                r.height = Some(next);
                if changed {
                    cx.notify();
                }
                changed
            });
            if changed {
                window.refresh();
            }
        })
        .into_any_element()
}

/// Fill and border colour for a toolbar pill (filter bar, address bar).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PillChrome {
    pub fill: Rgba,
    pub stroke: Rgba,
}

/// Returns rest or focused colours for a toolbar pill.
pub fn pill_chrome(rest: (Rgba, Rgba), focused: bool, t: &ThemeTokens) -> PillChrome {
    if focused {
        PillChrome {
            fill: t.control_fill_secondary,
            stroke: t.accent,
        }
    } else {
        PillChrome {
            fill: rest.0,
            stroke: rest.1,
        }
    }
}

/// Dimensions of a toolbar pill (`radius >= 999` rounds to a full pill).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PillBox {
    pub height: f32,
    pub radius: f32,
    pub pad_x: f32,
}

pub const FILTER_PILL: PillBox = PillBox {
    height: 30.,
    radius: 999.,
    pad_x: 10.,
};
pub const FILTER_WIDTH: f32 = 220.;
pub const FILTER_GAP: f32 = 6.;
pub const PILL_TEXT: f32 = 13.;

/// A styled toolbar pill container.
pub fn pill(
    id: impl Into<ElementId>,
    b: PillBox,
    chrome: PillChrome,
    tk: &Tokens,
) -> Stateful<Div> {
    let pill = div()
        .id(id)
        .relative()
        .flex()
        .items_center()
        .min_w_0()
        .h(tk.px(b.height))
        .px(tk.px(b.pad_x))
        .map(|d| {
            if b.radius >= 999. {
                d.rounded_full()
            } else {
                d.rounded(tk.radius(b.radius))
            }
        })
        .bg(hsla(chrome.fill))
        .border_1()
        .border_color(hsla(chrome.stroke))
        .text_size(tk.text_px(PILL_TEXT))
        .text_color(tk.c(|t| t.text_primary));
    crate::ui::bevel::field(pill, tk)
}

/// Compatibility no-op stub; native GPUI pills use clean borders instead of
/// inset box-shadow overlay quads.
pub fn top_highlight(_colour: Rgba, _radius: f32, _tk: &Tokens) -> Div {
    div().absolute()
}

/// Transparent, borderless input inside a [`pill`].
pub fn pill_input(state: &Entity<InputState>, tk: &Tokens, cx: &mut App) -> Input {
    prompt_placeholder(state, Prompt::Pill, tk, cx);
    let line = tk.px(PILL_TEXT * NORMAL_LINE);
    Styled::h(
        Input::new(state)
            .appearance(false)
            .cleanable(false)
            .px(px(0.))
            .py(px(0.))
            .text_size(tk.text_px(PILL_TEXT))
            .line_height(line),
        line,
    )
}

#[cfg(test)]
mod tests {
    use super::{dragged_height, Engine, Field, FieldStyle, AREA_MAX_HEIGHT};
    use gpui_kit::CursorStyle;

    #[test]
    fn fields_map_to_three_semantic_styles_and_clean_cursors() {
        assert_eq!(Field::Modal.style(), FieldStyle::Default);
        assert_eq!(Field::Report.style(), FieldStyle::Default);
        assert_eq!(Field::Settings.style(), FieldStyle::Compact);
        assert_eq!(Field::SettingsSearch.style(), FieldStyle::Compact);
        assert_eq!(Field::NewFolder.style(), FieldStyle::Inline);
        assert_eq!(Field::TabRename.style(), FieldStyle::Inline);
        assert!(Field::GraphPrompt.look().mono);
        assert!(!Field::Modal.look().mono);

        for field in [Field::Modal, Field::Settings, Field::TabRename] {
            assert_eq!(field.cursor(false), CursorStyle::IBeam);
            assert_eq!(field.cursor(true), CursorStyle::OperationNotAllowed);
        }
    }

    #[test]
    fn grip_drag_stays_within_bounds_and_ignores_non_finite() {
        assert_eq!(dragged_height(176., 40., 176.), 216.);
        assert_eq!(dragged_height(216., -300., 176.), 176.);
        assert_eq!(dragged_height(176., 1e9, 176.), AREA_MAX_HEIGHT);
        assert_eq!(dragged_height(200., f32::NAN, 176.), 200.);
        assert_eq!(dragged_height(200., f32::INFINITY, 176.), 200.);
        assert_eq!(dragged_height(200., f32::NEG_INFINITY, 176.), 200.);
    }

    #[test]
    fn a_grip_shrinks_below_the_opening_height_only_on_windows() {
        assert_eq!(Engine::WebKit.grip_floor(48., 44.), 48.);
        assert_eq!(Engine::WebKit.grip_floor(48., 130.), 130.);
        assert_eq!(Engine::Chromium.grip_floor(48., 44.), 44.);
        assert_eq!(Engine::Chromium.grip_floor(98., 0.), 15.);
        let host = Engine::HOST.grip_floor(48., 44.);
        assert_eq!(host, if cfg!(windows) { 44. } else { 48. });
    }
}
