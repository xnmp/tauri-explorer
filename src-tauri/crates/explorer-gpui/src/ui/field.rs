//! The shell's text fields, drawn from the WebView's input CSS (#2022,
//! backlog `KIT-1`, `KIT-3`, `KIT-4`). The kit's `Input`/`Textarea` still
//! edits the text, at `appearance(false)`; the frame around it (fill,
//! stroke, the 2px bottom edge, hover, focus, disabled, invalid, padding,
//! type size) is ours, one [`Field`] per WebView class, as `ui/modal.rs`
//! is for dialog cards. The kit's own box (its fill, 8px radius, ring
//! focus and 24/32px size ladder) appears nowhere.
//!
//! [`Field::chrome`] is the paint for a state, read from the theme's
//! tokens; [`TextField`] draws it. The pane filter and the address field
//! are a pill, not a field: [`pill`] (`KIT-2`). Measured values and their
//! sources: `docs/gpui-polish-spec.md` § "Text fields".

use gpui_kit::component::input::{DisplayPoint, Input, InputState, Textarea, TextareaState};
use gpui_kit::component::Sizable as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::theme::{Rgba, ThemeTokens};
use crate::ui::theme::{self, hsla, Tokens};

/// CSS `line-height: normal` for the UI face (Inter: ascender + descender
/// over the em, 1.2109). A field's text line is this times its type size.
pub use crate::domain::dialog::NORMAL_LINE;

/// One WebView text-field class.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    /// `modal.css` `.modal-card .form-field input` (the PR dialog's Title
    /// and Base branch).
    Modal,
    /// `GitGraphDialogs.svelte` `.pr-action-card textarea`: the PR
    /// description, four rows.
    PrDescription,
    /// `GitGraphDialogs.svelte` `.prompt-input`: the graph's branch, tag
    /// and rename prompts, in the mono face.
    GraphPrompt,
    /// `plugins/plugin-dialog.css` `.plugin-dialog .prompt-input` (Nano
    /// Banana's prompt and output name).
    PluginPrompt,
    /// `settings/settings-form.css` `.settings-input` (language models).
    Settings,
    /// `PluginSettings.svelte` `.text-input` (plugin API keys).
    PluginSetting,
    /// `GitGraphBranchFilter.svelte` `.bf-search` / `.bf-path-search`.
    BranchFilter,
    /// `UserReportDialog.svelte` `input, textarea`.
    Report,
    /// `InlineNewFolder.svelte` `.new-folder-input`: shown only while
    /// naming, so accent-edged at rest.
    NewFolder,
    /// `.new-folder-input.tile-new-folder-input`: in the create tile's
    /// flex column `flex: 1` (a 0% basis on a `fit-content` column)
    /// overrides `height: 24px`, so it is one line and its edges tall.
    NewFolderTile,
    /// `window-tab-bar.css` `.tab-rename-input`.
    TabRename,
    /// `SettingsDialog.svelte` `.settings-search` (the Settings filter).
    SettingsSearch,
    /// `KeybindingsSettings.svelte` `.search-input` (the shortcut search).
    KeybindingsSearch,
    /// `PluginsDialog.svelte` `.plugins-search` (the plugin filter).
    PluginsSearch,
    /// `WorkspaceDialog.svelte` `.save-input` (a new workspace's name).
    WorkspaceName,
    /// `WorkspaceDialog.svelte` `.rename-input` (a workspace renamed in
    /// its row).
    WorkspaceRename,
}

/// How a focused field shows its focus.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Focus {
    /// `:focus { outline: none; border-color: var(--accent) }`, the bottom
    /// edge included.
    Border,
    /// A 2px `--focus-stroke-outer` outline at `offset` (negative: inset).
    /// The page's `:focus-visible` rule (`+page.svelte`, offset -2) where
    /// the class sets none of its own.
    Outline { offset: f32 },
    /// `outline: none` and nothing else: the box already shows the edit.
    None,
}

/// A field class's measured box, in design px (`docs/gpui-polish-spec.md`).
#[derive(Debug, Clone, Copy)]
pub struct Look {
    /// Padding (vertical, horizontal).
    pub pad: (f32, f32),
    /// Type size.
    pub text: f32,
    /// The text line: `line-height` where the class sets one, else
    /// [`NORMAL_LINE`] times the type size.
    pub line: f32,
    /// A fixed border-box height (`height:`), else padding + lines +
    /// borders.
    pub height: Option<f32>,
    pub radius: f32,
    pub fill: fn(&ThemeTokens) -> Rgba,
    pub stroke: fn(&ThemeTokens) -> Rgba,
    /// A 2px bottom edge in its own colour (`border-bottom-width: 2px`).
    pub bottom: Option<fn(&ThemeTokens) -> Rgba>,
    /// `:hover:not(:disabled)` fill.
    pub hover: Option<fn(&ThemeTokens) -> Rgba>,
    pub focus: Focus,
    /// The edge of an `.error` field.
    pub invalid: fn(&ThemeTokens) -> Rgba,
    /// `:disabled { opacity }` (1: the class sets none).
    pub disabled_opacity: f32,
    /// `font-family: var(--font-mono)`.
    pub mono: bool,
    /// `::placeholder { color }`: the class's own rule, else the engine's
    /// default ([`UA_PLACEHOLDER`]).
    pub placeholder: Option<fn(&ThemeTokens) -> Rgba>,
}

impl Look {
    /// The text line in zoomed px: a CSS `normal` line (the type size
    /// times [`NORMAL_LINE`]) in whole device pixels as WebKit lays it
    /// (`domain::dialog::webkit_normal_line`), a class's own `line-height`
    /// as it is.
    pub fn line_at(&self, zoom: f32) -> f32 {
        if (self.line - self.text * NORMAL_LINE).abs() < 1e-4 {
            crate::domain::dialog::webkit_normal_line(self.text, zoom) * zoom
        } else {
            self.line * zoom
        }
    }
}

/// A text area's one-line text as last drawn, one string per wrapped row
/// (a row's hanging spaces end it).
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

/// The engine the WebView renders with here: WebView2's Chromium on
/// Windows, WebKit elsewhere (WebKitGTK, WKWebView). Their user-agent
/// defaults differ where a page sets nothing (`TXT-R4`).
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

    /// The UA `::placeholder` colour: WebKit's `darkGray` (`html.css`);
    /// Chromium's #757575 (headless Chromium 148, light and dark
    /// `color-scheme` alike). WKWebView's is taken to be WebKit's.
    pub const fn placeholder(self) -> Rgba {
        match self {
            Engine::WebKit => Rgba::hex(0xa9a9a9),
            Engine::Chromium => Rgba::hex(0x757575),
        }
    }

    /// The least a `resize: vertical` grip makes a textarea (border box,
    /// design px), from its height when first dragged and its CSS
    /// `min-height`: WebKit keeps it at least as tall as it was when first
    /// resized (`Element::minimumSizeForResizing`); Chromium lets it shrink
    /// to the `min-height`, else to 15px (headless Chromium 148: a 100px
    /// textarea drags down to 15px, one with `min-height: 52px` to 52).
    pub fn grip_floor(self, first: f32, css_min: f32) -> f32 {
        match self {
            Engine::WebKit => first.max(css_min),
            Engine::Chromium => css_min.max(15.),
        }
    }
}

/// The engine's user-agent placeholder colour ([`Engine::placeholder`]),
/// for a class that sets no placeholder colour of its own.
pub const UA_PLACEHOLDER: Rgba = Engine::HOST.placeholder();

/// What the field is doing now.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Status {
    pub focused: bool,
    pub hovered: bool,
    pub disabled: bool,
    pub invalid: bool,
}

/// The paint for one [`Status`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Chrome {
    pub fill: Rgba,
    /// The top, left and right edges (1px).
    pub stroke: Rgba,
    /// The bottom edge, `bottom_width` px.
    pub bottom: Rgba,
    pub bottom_width: f32,
    /// The focus outline, if any: colour, width, offset.
    pub ring: Option<(Rgba, f32, f32)>,
    pub opacity: f32,
}

/// `#c42b1c`: `InlineNewFolder.svelte`'s hard-coded error edge.
const NEW_FOLDER_ERROR: Rgba = Rgba::hex(0xc42b1c);

impl Field {
    pub fn look(self) -> Look {
        let line = |text: f32| text * NORMAL_LINE;
        // `--control-fill` / `--control-stroke` / `--radius-sm` (8px), the
        // `.error` edge `--system-critical`: the family most classes share.
        let base = Look {
            pad: (6., 8.),
            text: 13.,
            line: line(13.),
            height: None,
            radius: 8.,
            fill: |t| t.control_fill,
            stroke: |t| t.control_stroke,
            bottom: None,
            hover: None,
            focus: Focus::Border,
            invalid: |t| t.critical,
            disabled_opacity: 1.,
            mono: false,
            placeholder: None,
        };
        match self {
            // `padding: 10px var(--spacing-md)`, 14px (`--font-size-body`),
            // `border-bottom: 2px var(--control-stroke-secondary)`, hover
            // `--control-fill-secondary`, focus accent all round, disabled .5
            // (`modal.css:71-110`).
            // `::placeholder { color: var(--text-tertiary) }` (`modal.css:87-89`).
            Field::Modal => Look {
                placeholder: Some(|t| t.text_tertiary),
                pad: (10., 12.),
                text: 14.,
                line: line(14.),
                bottom: Some(|t| t.control_stroke_secondary),
                hover: Some(|t| t.control_fill_secondary),
                disabled_opacity: 0.5,
                ..base
            },
            // `padding: var(--spacing-sm)`, `font: inherit` (14px), 1px
            // `--control-stroke` all round, focus `outline: 2px solid
            // var(--focus-stroke-outer); outline-offset: 1px`
            // (`GitGraphDialogs.svelte:319-322`).
            Field::PrDescription => Look {
                pad: (8., 8.),
                text: 14.,
                line: line(14.),
                focus: Focus::Outline { offset: 1. },
                ..base
            },
            // `padding: 6px 8px; background: var(--background-card); border:
            // 1px solid var(--divider); border-radius: 6px`, 14px mono, focus
            // accent (`GitGraphDialogs.svelte:319-333`).
            Field::GraphPrompt => Look {
                text: 14.,
                line: line(14.),
                radius: 6.,
                fill: |t| t.card,
                stroke: |t| t.divider,
                mono: true,
                ..base
            },
            // `padding: 10px 14px`, 14px, focus accent, disabled .6
            // (`plugin-dialog.css:151-174`).
            // `::placeholder` `--text-tertiary` (`plugin-dialog.css:167-169`).
            Field::PluginPrompt => Look {
                placeholder: Some(|t| t.text_tertiary),
                pad: (10., 14.),
                text: 14.,
                line: line(14.),
                disabled_opacity: 0.6,
                ..base
            },
            // `height: 32px; line-height: 18px; padding: 6px 10px`, 13px,
            // hover `--control-fill-secondary`, focus accent, disabled .5
            // (`settings-form.css:23-54`).
            // `::placeholder` `--text-tertiary` (`settings-form.css:40-42`).
            Field::Settings => Look {
                placeholder: Some(|t| t.text_tertiary),
                pad: (6., 10.),
                line: 18.,
                height: Some(32.),
                hover: Some(|t| t.control_fill_secondary),
                disabled_opacity: 0.5,
                ..base
            },
            // `padding: 6px 8px`, 13px after `font: inherit`, which keeps
            // the page's 1.5 line (33.5px tall in WebKit, FRAC-R3),
            // `:focus-visible` 2px outline at 2px (`PluginSettings.svelte:94-95`).
            Field::PluginSetting => Look {
                line: 13. * 1.5,
                focus: Focus::Outline { offset: 2. },
                ..base
            },
            // `padding: 4px 8px; border: 1px solid var(--divider);
            // background: var(--background-card)`, 14px; no focus rule of
            // its own, so the page's inset ring (`GitGraphBranchFilter.svelte:272-280`).
            Field::BranchFilter => Look {
                pad: (4., 8.),
                text: 14.,
                line: line(14.),
                fill: |t| t.card,
                stroke: |t| t.divider,
                focus: Focus::Outline { offset: -2. },
                ..base
            },
            // `border: 1px solid var(--surface-stroke); padding: 9px 10px;
            // font: inherit` (the label's 13px); no focus rule, so the
            // page's inset ring (`UserReportDialog.svelte:541-550`).
            Field::Report => Look {
                pad: (9., 10.),
                // `font: inherit` takes the label's 13px at the page's
                // `line-height: 1.5`: 19.5px lines (a 39.5px input, and
                // 176px for the 8-row textarea).
                line: 13. * 1.5,
                stroke: |t| t.surface_stroke,
                focus: Focus::Outline { offset: -2. },
                ..base
            },
            // `height: 24px; padding: 0 6px; border: 1px solid var(--accent);
            // border-radius: 3px`, 13px, `outline: none`, `.error` `#c42b1c`
            // (`InlineNewFolder.svelte:253-276`).
            Field::NewFolder => Look {
                pad: (0., 6.),
                height: Some(24.),
                radius: 3.,
                stroke: |t| t.accent,
                focus: Focus::None,
                invalid: |_| NEW_FOLDER_ERROR,
                ..base
            },
            Field::NewFolderTile => Look {
                height: None,
                ..Field::NewFolder.look()
            },
            // `padding: 2px 6px; border: 1px solid var(--accent);
            // border-radius: 4px`, 12px, `outline: none`
            // (`window-tab-bar.css:502-514`).
            // `padding: 8px 12px`, `--font-size-body` (14px), focus accent
            // (`WorkspaceDialog.svelte:228-241`).
            Field::WorkspaceName => Look {
                pad: (8., 12.),
                text: 14.,
                line: line(14.),
                ..base
            },
            // `.rename-input`: `width: 100%; font-size: 13px; padding: 4px
            // 8px` over `.save-input`'s box.
            Field::WorkspaceRename => Look {
                pad: (4., 8.),
                ..base
            },
            Field::TabRename => Look {
                pad: (2., 6.),
                text: 12.,
                line: line(12.),
                radius: 4.,
                stroke: |t| t.accent,
                focus: Focus::None,
                ..base
            },
            // `padding: 5px 10px`, 13px, `--control-fill` inside
            // `--control-stroke`, radius `--radius-sm`, focus accent,
            // `::placeholder` `--text-tertiary` (`SettingsDialog.svelte:608-628`).
            // The fill is the translucent token over the card it sits on,
            // never composed over a ground of its own (`PX2-N18`).
            Field::SettingsSearch => Look {
                placeholder: Some(|t| t.text_tertiary),
                pad: (5., 10.),
                ..base
            },
            // `padding: 8px 12px`, 13px, focus accent, `::placeholder`
            // `--text-tertiary` (`KeybindingsSettings.svelte:357-377`).
            Field::KeybindingsSearch => Look {
                placeholder: Some(|t| t.text_tertiary),
                pad: (8., 12.),
                ..base
            },
            // `padding: 6px 8px; font: inherit; font-size: 13px`, no
            // `::placeholder` rule, `:focus-visible` a 2px outline 2px out
            // (`PluginsDialog.svelte:49-50`). `font: inherit` carries the
            // page's `line-height: 1.5` too: a 19.5px line, a 33.5px box
            // (46px in the WebView at 140%, `PX2-N16`).
            Field::PluginsSearch => Look {
                line: 13. * 1.5,
                focus: Focus::Outline { offset: 2. },
                ..base
            },
        }
    }

    /// The placeholder's colour under theme `t`.
    pub fn placeholder(self, t: &ThemeTokens) -> Rgba {
        self.look().placeholder.map_or(UA_PLACEHOLDER, |p| p(t))
    }

    /// The pointer over the whole field, its padding included: an I-beam,
    /// as over an `<input>`; disabled, `not-allowed` where the stylesheet
    /// says so (`.modal-card .form-field input:disabled`), else WebKit's
    /// arrow.
    pub fn cursor(self, disabled: bool) -> CursorStyle {
        match (disabled, self) {
            (false, _) => CursorStyle::IBeam,
            (true, Field::Modal) => CursorStyle::OperationNotAllowed,
            (true, _) => CursorStyle::Arrow,
        }
    }

    /// The field's paint in `status` under theme `t`.
    pub fn chrome(self, status: Status, t: &ThemeTokens) -> Chrome {
        let look = self.look();
        let hovered = status.hovered && !status.disabled;
        let fill = match look.hover {
            Some(hover) if hovered => hover(t),
            _ => (look.fill)(t),
        };
        let stroke = (look.stroke)(t);
        let bottom = look.bottom.map_or(stroke, |b| b(t));
        let focused = status.focused && !status.disabled;
        let (stroke, bottom, ring) = match look.focus {
            Focus::Border if focused => (t.accent, t.accent, None),
            Focus::Outline { offset } if focused => {
                (stroke, bottom, Some((t.focus_stroke, 2., offset)))
            }
            _ => (stroke, bottom, None),
        };
        // `.error` follows `:focus` in each sheet at the same specificity.
        let (stroke, bottom) = if status.invalid {
            ((look.invalid)(t), (look.invalid)(t))
        } else {
            (stroke, bottom)
        };
        Chrome {
            fill,
            stroke,
            bottom,
            bottom_width: if look.bottom.is_some() { 2. } else { 1. },
            ring,
            opacity: if status.disabled {
                look.disabled_opacity
            } else {
                1.
            },
        }
    }

    /// The CSS `min-height` of a resizable textarea (border box, design
    /// px): Report Issue's `textarea { min-height: 130px }`.
    pub fn min_height(self) -> f32 {
        match self {
            Field::Report => 130.,
            _ => 0.,
        }
    }

    /// The border-box height of a one-line field, or of `rows` lines.
    pub fn height(self, rows: usize) -> f32 {
        let look = self.look();
        let bottom = if look.bottom.is_some() { 2. } else { 1. };
        look.height
            .unwrap_or(look.pad.0 * 2. + look.line * rows.max(1) as f32 + 1. + bottom)
    }
}

/// The inputs drawn bare, without a [`TextField`] frame (the kit's editor
/// at `appearance(false)` inside each surface's own chrome; the dialogs'
/// framed filters are [`Field`]s), by the
/// WebView class whose `::placeholder` colour each takes (`TXT-R3`). The
/// tab search's (`WindowTabPicker.svelte:104`, `--text-secondary`) is the
/// kit's muted colour already.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Prompt {
    /// Quick Open's `.search-input` (`QuickOpen.svelte:425-427`).
    QuickOpen,
    /// The Command Palette's `.search-input` (`CommandPalette.svelte:290-292`).
    Palette,
    /// `.search-input` (`OptionPicker.svelte:180-182`).
    OptionPicker,
    /// Search in Files' query, `.search-input` (`ContentSearchDialog.svelte:440-442`).
    ContentSearch,
    /// Search in Files' result filter, `.filter-input`
    /// (`ContentSearchDialog.svelte:516-518`).
    ContentFilter,
    /// `.scm-filter-input` (`ScmSidebarView.svelte:483-485`).
    ScmFilter,
    /// `.commit-message` (`scm/ScmCommitPanel.svelte:172-174`).
    CommitMessage,
    /// The theme and layout pickers' `.search-input`
    /// (`ThemePicker.svelte:264-272`): no rule of its own.
    ThemePicker,
    /// The filter and address pills: `.filter-input` (`FilterBar.svelte:218-220`)
    /// and `.path-input` (`BreadcrumbAutocomplete.svelte:192-194`).
    Pill,
}

impl Prompt {
    pub const ALL: [Prompt; 9] = [
        Prompt::QuickOpen,
        Prompt::Palette,
        Prompt::OptionPicker,
        Prompt::ContentSearch,
        Prompt::ContentFilter,
        Prompt::ScmFilter,
        Prompt::CommitMessage,
        Prompt::ThemePicker,
        Prompt::Pill,
    ];

    /// The placeholder's colour under theme `t`: the class's
    /// `::placeholder` rule, else the engine's default ([`UA_PLACEHOLDER`]).
    pub fn placeholder(self, t: &ThemeTokens) -> Rgba {
        match self {
            Prompt::ThemePicker => UA_PLACEHOLDER,
            _ => t.text_tertiary,
        }
    }
}

/// An editor whose placeholder takes a colour of its own (the vendored
/// gpui-base's `set_placeholder_color`; the kit's `Input` would paint the
/// theme's muted colour, `--text-secondary`).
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

/// Paints `editor`'s placeholder in `prompt`'s CSS colour under the active
/// theme. Call it where the editor is drawn, so a theme change follows.
pub fn prompt_placeholder(editor: &impl Placeholder, prompt: Prompt, tk: &Tokens, cx: &mut App) {
    editor.paint_placeholder(hsla(prompt.placeholder(&tk.t)), cx);
}

/// The kit editor a [`TextField`] frames.
enum Editor {
    Line(Entity<InputState>),
    Area(Entity<TextareaState>, usize),
}

/// One text field: the kit's editor inside a [`Field`]'s frame. Size it
/// as any element (`w_full`, `flex_1`, `max_w`).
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

/// The most a `resize: vertical` drag makes a field (design px). The CSS
/// sets no `max-height`, so WebKit follows the pointer as far as it goes;
/// this bound only keeps a runaway drag from laying out a box without end.
pub const AREA_MAX_HEIGHT: f32 = 1200.;

/// A `resize: vertical` drag's border-box height (design px): the height
/// when the drag began plus the pointer's travel, never under `min`, the
/// field's own height (WebKit keeps a textarea at least the size it had
/// when first resized: `Element::minimumSizeForResizing`), nor over
/// [`AREA_MAX_HEIGHT`]. A broken travel keeps the height it began at.
pub fn dragged_height(start: f32, travel: f32, min: f32) -> f32 {
    let to = start + travel;
    let to = if to.is_finite() { to } else { start };
    to.min(AREA_MAX_HEIGHT).max(min)
}

/// A textarea's vertical resize (`resize: vertical`): the height its grip
/// was dragged to, and the drag in progress. The view that owns the field
/// keeps one per field ([`TextField::resizable`]).
#[derive(Debug, Default)]
pub struct AreaResize {
    /// The border-box height once dragged (design px).
    height: Option<f32>,
    /// The drag: the pointer's window y and the height when it began.
    from: Option<(f32, f32)>,
}

impl AreaResize {
    /// The dragged border-box height (design px), if the grip was used.
    pub fn height(&self) -> Option<f32> {
        self.height
    }
}

/// A grip being dragged: the [`AreaResize`] it resizes.
struct AreaGrip(EntityId);

struct AreaGripView;

impl Render for AreaGripView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

impl TextField {
    /// A one-line field.
    pub fn new(id: impl Into<ElementId>, field: Field, state: &Entity<InputState>) -> Self {
        Self::with(id, field, Editor::Line(state.clone()))
    }

    /// A multi-line field `rows` lines tall (`<textarea rows>`); the text
    /// wraps and scrolls inside it.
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

    /// `resize: vertical`: a corner grip drags a multi-line field's height,
    /// kept in `resize`, from its rows' height up to [`AREA_MAX_HEIGHT`].
    pub fn resizable(mut self, resize: &Entity<AreaResize>) -> Self {
        self.resize = Some(resize.clone());
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// The `.error` edge.
    pub fn invalid(mut self, invalid: bool) -> Self {
        self.invalid = invalid;
        self
    }

    /// `text-align: center` (one-line fields only).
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

/// The kit's multi-line editor insets its text by its own padding at
/// `xsmall` (`Size::XSmall.input_px()`, 0 down), so the frame pads less.
pub(crate) const AREA_INSET: f32 = 4.0;

impl RenderOnce for TextField {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let tk = Tokens::get(cx);
        let look = self.field.look();
        let focused = match &self.editor {
            Editor::Line(e) => e.read(cx).focus_handle(cx).is_focused(window),
            Editor::Area(e, _) => e.read(cx).focus_handle(cx).is_focused(window),
        };
        let status = Status {
            focused,
            hovered: false,
            disabled: self.disabled,
            invalid: self.invalid,
        };
        let chrome = self.field.chrome(status, &tk.t);
        let placeholder = hsla(self.field.placeholder(&tk.t));
        match &self.editor {
            Editor::Line(e) => e.paint_placeholder(placeholder, cx),
            Editor::Area(e, _) => e.paint_placeholder(placeholder, cx),
        }
        let hover = self
            .field
            .chrome(
                Status {
                    hovered: true,
                    ..status
                },
                &tk.t,
            )
            .fill;
        let (pad_y, pad_x) = look.pad;
        let bw = chrome.bottom_width;
        let split_bottom = look.bottom.is_some();
        let inset = match self.editor {
            Editor::Line(_) => 0.,
            Editor::Area(..) => AREA_INSET,
        };
        // A one-line field without a 2px bottom edge takes its padding and
        // line as one authored length plus its device-pixel edges, as
        // WebKit lays it out (fractional content, borders floored to the
        // device grid): GPUI rounds each length on its own, which left a
        // 6/19.5/6 box 45px at 140% where the WebView's is 46 (`PX2-N16`).
        let one_line = matches!(self.editor, Editor::Line(_)) && !split_bottom;
        // The 1px edge floored to the device grid, one pixel at least
        // (`domain::dialog::webkit_hairline`).
        let edge = crate::domain::dialog::webkit_hairline(tk.scale) * tk.scale;
        let line_box = (look.height.is_none() && one_line)
            .then(|| px((2. * pad_y * tk.scale + look.line_at(tk.scale) + 2. * edge).round()));
        let grip = match (&self.editor, &self.resize) {
            (Editor::Area(_, rows), Some(resize)) => {
                let natural = self.field.height(*rows);
                let floor = Engine::HOST.grip_floor(natural, self.field.min_height());
                Some(area_grip(resize, natural, floor, &tk))
            }
            _ => None,
        };
        let editor = match self.editor {
            // `Styled::h`: `Input::h` sizes only a multi-line editor.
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
                // A dragged height adds to the rows' text area.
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
            .bg(hsla(chrome.fill))
            .rounded(tk.px(look.radius))
            .border(px(edge))
            .border_color(hsla(chrome.stroke))
            .text_color(tk.c(|t| t.text_primary))
            .when(look.mono, |d| d.font_family(theme::css_monospace(cx)))
            .when_some(look.height, |d, h| d.h(tk.px(h)).flex_none())
            .when_some(line_box, |d, h| d.h(h).flex_none())
            .opacity(chrome.opacity)
            .cursor(self.field.cursor(self.disabled))
            .when(look.hover.is_some() && !self.disabled, |d| {
                d.hover(move |s| s.bg(hsla(hover)))
            });
        frame.style().refine(&self.style);
        frame
            .map(|d| {
                if split_bottom {
                    // CSS draws the bottom edge in its own colour; a GPUI
                    // quad has one border colour, so the frame drops its
                    // bottom edge and a quad as wide as the box draws it,
                    // curving up the rounded corners as the CSS edge does.
                    d.border_b(px(0.)).pb(tk.px(pad_y + bw)).child(
                        div()
                            .absolute()
                            .left(-tk.px(1.))
                            .right(-tk.px(1.))
                            .bottom_0()
                            .h(tk.px(look.radius * 2.))
                            .rounded_b(tk.px(look.radius))
                            .border_b(tk.px(bw))
                            .border_color(hsla(chrome.bottom)),
                    )
                } else {
                    d.pb(tk.px(pad_y))
                }
            })
            .pt(tk.px(pad_y))
            .pl(tk.px(pad_x - inset))
            .pr(tk.px(pad_x - inset))
            .children(chrome.ring.map(|(color, width, offset)| {
                // `outline` sits `offset` outside the border box (inside
                // when negative), following its corners.
                let reach = |edge: f32| -tk.px(edge + offset + width);
                div()
                    .absolute()
                    .top(reach(1.))
                    .left(reach(1.))
                    .right(reach(1.))
                    .bottom(reach(if split_bottom { 0. } else { bw }))
                    .rounded(tk.px((look.radius + offset + width).max(0.)))
                    .border(tk.px(width))
                    .border_color(hsla(color))
            }))
            .child(div().flex_1().min_w_0().child(editor))
            .children(grip)
            .test_support()
    }
}

/// A resizable textarea's corner grip (the UA resizer of `resize:
/// vertical`; the SCM message box's glyph): a press starts a drag that
/// moves the field's bottom edge with the pointer ([`dragged_height`]),
/// wherever the pointer goes until the button is released.
fn area_grip(resize: &Entity<AreaResize>, natural: f32, floor: f32, tk: &Tokens) -> AnyElement {
    let id = resize.entity_id();
    let scale = tk.scale;
    let down = resize.clone();
    let moved = resize.clone();
    div()
        .id("area-grip")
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
            let changed = moved.update(cx, |r, _| {
                let Some((y0, h0)) = r.from else {
                    return false;
                };
                let next = dragged_height(h0, (y - y0) / scale, floor);
                let changed = r.height != Some(next);
                r.height = Some(next);
                changed
            });
            if changed {
                window.refresh();
            }
        })
        .into_any_element()
}

/// The shared chrome of the pane filter (`FilterBar.svelte` `.filter-bar`)
/// and the address field being edited (`NavigationBar.svelte`
/// `.breadcrumbs-container.editing`): a pill whose `:focus-within` takes an
/// accent edge, the secondary control fill and a 2px accent glow at 15%.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PillChrome {
    pub fill: Rgba,
    pub stroke: Rgba,
    /// `box-shadow: 0 0 0 2px color-mix(in srgb, var(--accent) 15%,
    /// transparent)` while focused.
    pub glow: Option<Rgba>,
}

/// The pill's paint: `rest` (fill, stroke) at rest, the `:focus-within`
/// rule (`FilterBar.svelte:148-152`, `NavigationBar.svelte:572-576`) while
/// `focused`.
pub fn pill_chrome(rest: (Rgba, Rgba), focused: bool, t: &ThemeTokens) -> PillChrome {
    if focused {
        PillChrome {
            fill: t.control_fill_secondary,
            stroke: t.accent,
            glow: Some(t.accent.mix_transparent(15.0)),
        }
    } else {
        PillChrome {
            fill: rest.0,
            stroke: rest.1,
            glow: None,
        }
    }
}

/// The pill's box: height, radius (999: a full pill), horizontal padding.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PillBox {
    pub height: f32,
    pub radius: f32,
    pub pad_x: f32,
}

/// `.filter-bar`: 30px, `--radius-pill`, `0 10px`, 220px wide.
pub const FILTER_PILL: PillBox = PillBox {
    height: 30.,
    radius: 999.,
    pad_x: 10.,
};
/// `.filter-bar { width: 220px }` (fixed, so it does not grow when the
/// clear button appears).
pub const FILTER_WIDTH: f32 = 220.;
/// `.filter-bar { gap: 6px }`.
pub const FILTER_GAP: f32 = 6.;
/// `.filter-input` / `.path-input`: 13px, transparent, no border.
pub const PILL_TEXT: f32 = 13.;

/// A pill frame `id` in `chrome`; the caller adds its width, children,
/// handlers and `test_support`.
pub fn pill(
    id: impl Into<ElementId>,
    b: PillBox,
    chrome: PillChrome,
    tk: &Tokens,
) -> Stateful<Div> {
    div()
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
                d.rounded(tk.px(b.radius))
            }
        })
        .bg(hsla(chrome.fill))
        .border_1()
        .border_color(hsla(chrome.stroke))
        .when_some(chrome.glow, |d, glow| {
            d.child(glow_ring(glow, b.radius, tk))
        })
        .text_size(tk.text_px(PILL_TEXT))
        .text_color(tk.c(|t| t.text_primary))
}

/// `box-shadow: 0 0 0 2px <glow>` round a pill with a 1px border whose
/// corners are `radius` (KIT-A-R5). CSS paints an outer shadow only
/// outside the border box; GPUI paints its shadows under the whole box,
/// where the pill's translucent `:focus-within` fill let the accent
/// through and tinted it. So the glow is a 2px ring just outside the
/// border box, following its corners.
fn glow_ring(glow: Rgba, radius: f32, tk: &Tokens) -> Div {
    // Insets are from the padding box: past the 1px border, then 2px.
    let reach = -tk.px(3.);
    let ring = div()
        .absolute()
        .top(reach)
        .left(reach)
        .right(reach)
        .bottom(reach)
        .border(tk.px(2.))
        .border_color(hsla(glow));
    if radius >= 999. {
        ring.rounded_full()
    } else {
        ring.rounded(tk.px(radius + 2.))
    }
}

/// The address pill's inset top highlight (`.breadcrumbs-container`'s
/// `box-shadow: inset 0 1px 0 var(--address-bar-highlight)`,
/// `NavigationBar.svelte:565`): a layer filling the padding box of a
/// pill with a 1px border whose corners are `radius`, its top edge
/// `colour`, thinning round the inner corners as the shadow does. Drawn as
/// a quad edge rather than a GPUI inset shadow, which GPUI paints from the
/// border box under the border; the pill's first child, so it paints over
/// the fill and under the content, as CSS paints a shadow.
pub fn top_highlight(colour: Rgba, radius: f32, tk: &Tokens) -> Div {
    let layer = div()
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .bottom_0()
        .border_t(tk.px(1.))
        .border_color(hsla(colour));
    if radius >= 999. {
        layer.rounded_full()
    } else {
        layer.rounded(tk.px((radius - 1.).max(0.)))
    }
}

/// The transparent, borderless input inside a [`pill`] (`.filter-input`,
/// `.path-input`): the pill's full width, 13px on a CSS `normal` line, its
/// placeholder [`Prompt::Pill`]'s. The text line (the selection's and the
/// caret's height) is that `normal` line, not the page's 1.5, and the type
/// is the zoomed 13px unrounded (18.2px at 140%), as WebKit sets it
/// (`PX3-N6`).
pub fn pill_input(state: &Entity<InputState>, tk: &Tokens, cx: &mut App) -> Input {
    prompt_placeholder(state, Prompt::Pill, tk, cx);
    // The line and its box are one length: WebKit's `normal` line in whole
    // device pixels (17px at 110%, where 13 x 1.2109 x 1.1 is 17.32).
    let line = px(crate::domain::dialog::webkit_normal_line(PILL_TEXT, tk.scale) * tk.scale);
    Styled::h(
        Input::new(state)
            .appearance(false)
            .cleanable(false)
            .px(px(0.))
            .py(px(0.))
            .text_size(px(PILL_TEXT * tk.scale))
            .line_height(line),
        line,
    )
}

#[cfg(test)]
mod tests {
    use super::{dragged_height, Engine, Field, AREA_MAX_HEIGHT};
    use crate::domain::theme::Rgba;
    use gpui_kit::CursorStyle;

    /// AUD-6: every field shows the I-beam; a disabled one shows
    /// `not-allowed` only where its stylesheet declares it.
    #[test]
    fn fields_show_the_i_beam_and_disabled_ones_their_stylesheets_cursor() {
        for field in [
            Field::Modal,
            Field::Report,
            Field::Settings,
            Field::TabRename,
        ] {
            assert_eq!(field.cursor(false), CursorStyle::IBeam, "{field:?}");
        }
        assert_eq!(Field::Modal.cursor(true), CursorStyle::OperationNotAllowed);
        assert_eq!(Field::Report.cursor(true), CursorStyle::Arrow);
        assert_eq!(Field::PluginPrompt.cursor(true), CursorStyle::Arrow);
    }

    /// A grip drag follows the pointer between the field's own height and
    /// the cap; a broken travel (NaN, infinite) keeps where it began.
    #[test]
    fn a_grip_drag_stays_between_the_fields_height_and_the_cap() {
        assert_eq!(dragged_height(176., 40., 176.), 216.);
        assert_eq!(dragged_height(216., -300., 176.), 176.);
        assert_eq!(dragged_height(176., 1e9, 176.), AREA_MAX_HEIGHT);
        assert_eq!(dragged_height(200., f32::NAN, 176.), 200.);
        assert_eq!(dragged_height(200., f32::INFINITY, 176.), 200.);
        assert_eq!(dragged_height(200., f32::NEG_INFINITY, 176.), 200.);
    }

    /// TXT-R4: the user-agent defaults of the engine each platform's
    /// WebView runs, measured headless (WebKit 26.4 WPE, Chromium 148).
    /// WebKit's placeholder is `darkGray` and a dragged textarea never
    /// gets shorter than it was when first dragged, whatever its
    /// `min-height`; Chromium's placeholder is #757575 and the grip shrinks
    /// it to its `min-height`, else to 15px.
    #[test]
    fn each_engine_keeps_its_own_placeholder_and_grip_floor() {
        assert_eq!(Engine::WebKit.placeholder(), Rgba::hex(0xa9a9a9));
        assert_eq!(Engine::Chromium.placeholder(), Rgba::hex(0x757575));
        // The commit box: 48px (`rows="2"`) over a 44px `min-height`.
        assert_eq!(Engine::WebKit.grip_floor(48., 44.), 48.);
        assert_eq!(Engine::Chromium.grip_floor(48., 44.), 44.);
        // Report Issue: 8 rows over 130px; the PR description: no minimum.
        assert_eq!(Engine::WebKit.grip_floor(176., 130.), 176.);
        assert_eq!(Engine::Chromium.grip_floor(176., 130.), 130.);
        assert_eq!(Engine::Chromium.grip_floor(98., 0.), 15.);
        assert_eq!(Engine::WebKit.grip_floor(98., 0.), 98.);
        assert_eq!(
            Engine::HOST,
            if cfg!(windows) {
                Engine::Chromium
            } else {
                Engine::WebKit
            }
        );
    }
}
