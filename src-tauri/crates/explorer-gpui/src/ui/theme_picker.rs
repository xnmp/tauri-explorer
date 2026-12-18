//! "Switch Theme...", "Switch Icon Theme..." and "Switch Layout..."
//! (`ThemePicker.svelte`, #251, #164, #585, layouts #1306): the colour
//! themes, icon packs or layouts with a filter; moving the selection previews the choice live,
//! Enter (or a click) commits it to `settings.json`, Escape (or a click
//! outside) restores the saved one.

use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::file_icons::{pack_for, IconPack};
use crate::domain::row_window::Rows;
use crate::domain::theme_picker::{row_height, Choice, ThemeList};
use crate::ui::app_state::AppState;
use crate::ui::field::{prompt_placeholder, Prompt, NORMAL_LINE};
use crate::ui::frac_rows;
use crate::ui::theme::{self, hsla, Tokens};

pub enum ThemePickerEvent {
    Closed,
}

/// `.search-prefix`: the palette emoji before the query (the layout picker
/// shares the component, so it shows it too).
pub const PREFIX: &str = "\u{1f3a8}";

/// `.themes-list { padding: 8px }`.
const LIST_PADDING: f32 = 8.;
/// `.themes-container { max-height: 400px }`.
const LIST_MAX: f32 = 400.;

/// What the picker chooses (`ThemePicker.svelte`'s `kind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Color,
    Icon,
    Layout,
}

/// `examples`: the files an icon row shows in its pack.
const ICON_EXAMPLES: [&str; 4] = ["main.ts", "script.py", "files.zip", "notes.txt"];
/// `.icon-samples`: four 16px icons 10px apart.
const ICON_SAMPLES_W: f32 = 4. * 16. + 3. * 10.;

impl EventEmitter<ThemePickerEvent> for ThemePicker {}

pub struct ThemePicker {
    pub input: Entity<InputState>,
    kind: Kind,
    list: ThemeList,
    /// The list's scroller. Rows sit at WebKit's fractional pitch
    /// (`ui::frac_rows`, `PX3-N4`), so it scrolls a plain column.
    scroll: ScrollHandle,
    /// Reveal the selection at the next frame (opening, a filter).
    scroll_pending: bool,
    /// How many lines each description wraps to, at `wrap_at` (its text
    /// width and type size in window px, and its family; a change clears it).
    wraps: std::collections::HashMap<String, usize>,
    wrap_at: (Pixels, Pixels, SharedString),
    /// Hover selects (and so previews) only once the pointer has moved
    /// since the picker opened or the keyboard last moved the selection
    /// (`mouseMoved`, `ThemePicker.svelte:41`, `:167`, `:203`; FRAC-R5), as
    /// `OptionPicker` does: a pointer resting where the picker opens, or a
    /// row arrowed under it, never takes the selection.
    pointer_moved: bool,
    closed: bool,
    /// The icon pack previewed in this window: it is drawn only while the
    /// picker holds it ([`theme::preview_icon_pack`]).
    icon_preview: Option<std::rc::Rc<IconPack>>,
    _sub: Subscription,
}

impl ThemePicker {
    /// The field the user types the query in (tests read its placeholder).
    pub fn prompt_input(&self) -> &Entity<InputState> {
        &self.input
    }

    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::with_kind(Kind::Color, window, cx)
    }

    pub fn with_kind(kind: Kind, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let state = AppState::get(cx);
        let (choices, saved, title): (Vec<Choice>, String, &str) = match kind {
            Kind::Color => (
                state
                    .themes
                    .themes()
                    .iter()
                    .map(|t| Choice {
                        id: t.id.clone(),
                        name: t.name.clone(),
                        description: t.description.clone(),
                    })
                    .collect(),
                state
                    .themes
                    .resolve(&state.settings.theme, theme::system_dark(window))
                    .id
                    .clone(),
                "Select Color Theme",
            ),
            Kind::Icon => (
                crate::domain::file_icons::ICON_THEMES
                    .iter()
                    .map(|(id, name, description)| Choice {
                        id: id.to_string(),
                        name: name.to_string(),
                        description: description.to_string(),
                    })
                    .collect(),
                state.settings.icon_theme.clone(),
                "Select Icon Theme",
            ),
            Kind::Layout => (
                state
                    .layouts
                    .layouts()
                    .iter()
                    .map(|l| Choice {
                        id: l.id.clone(),
                        name: l.name.clone(),
                        description: l.description.clone(),
                    })
                    .collect(),
                state
                    .layouts
                    .resolve(&state.settings.layout_theme)
                    .id
                    .clone(),
                "Select Layout",
            ),
        };
        let placeholder =
            format!("{title} (\u{2191}\u{2193} preview, Enter to apply, Esc to revert)");
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        input.update(cx, |st, cx| st.focus(window, cx));
        let sub = cx.subscribe_in(
            &input,
            window,
            |this, input, ev: &InputEvent, window, cx| match ev {
                InputEvent::Change => {
                    let q = input.read(cx).value().to_string();
                    this.list.set_query(&q);
                    this.preview(window, cx);
                }
                InputEvent::PressEnter { .. } => this.commit(window, cx),
                _ => {}
            },
        );
        let list = ThemeList::new(choices, &saved);
        let scroll = ScrollHandle::new();
        Self {
            input,
            kind,
            list,
            scroll,
            scroll_pending: true,
            wraps: Default::default(),
            wrap_at: Default::default(),
            pointer_moved: false,
            closed: false,
            icon_preview: None,
            _sub: sub,
        }
    }

    /// The rows shown, in order (tests).
    pub fn names(&self) -> Vec<String> {
        self.list.visible().iter().map(|c| c.name.clone()).collect()
    }

    pub fn selected_id(&self) -> Option<String> {
        self.list.selected().map(|c| c.id.clone())
    }

    /// Previews the selection and scrolls it into view (the keyboard, a
    /// filter).
    fn preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.preview_selected(window, cx);
        self.reveal_selected(window, cx);
    }

    /// The live preview of the selection (`ThemePicker.svelte:88-92`).
    fn preview_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.selected_id() {
            match self.kind {
                Kind::Color => theme::preview(&id, window, cx),
                Kind::Icon => {
                    let pack = pack_for(&id, Tokens::get(cx).t.icons.suggestion);
                    self.icon_preview = Some(theme::preview_icon_pack(pack, window, cx));
                }
                Kind::Layout => crate::ui::layout::preview(Some(id), cx),
            }
            window.refresh();
        }
        cx.notify();
    }

    /// The pointer entered visible row `index`: once it has moved, the row
    /// becomes the selection and previews (`onmouseenter`,
    /// `ThemePicker.svelte:203`). It is under the pointer, so nothing
    /// scrolls.
    fn hover_row(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.pointer_moved && !self.closed && self.list.selected_index() != Some(index) {
            self.list.hover(index);
            self.preview_selected(window, cx);
        }
    }

    /// The card's width: 600px, at most `90vw` as WebKit zooms viewport
    /// units (`domain::dialog::webkit_vh`, `PX2-N17`).
    fn card_width(window: &Window, tk: &Tokens) -> Pixels {
        let vw = crate::domain::dialog::webkit_vh(
            f32::from(window.viewport_size().width),
            90.,
            0.,
            tk.scale,
            false,
        );
        tk.px(600.).min(px(vw))
    }

    /// The lines `text` wraps to at `width` in 12px type (`.theme-description`),
    /// as the row draws it: an `<li>`, so in the body's letter spacing.
    fn wrapped_lines(
        text: &str,
        family: &SharedString,
        width: Pixels,
        size: Pixels,
        spacing: Pixels,
        window: &Window,
    ) -> usize {
        let run = TextRun {
            len: text.len(),
            font: font(family.clone()),
            color: black(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        window
            .text_system()
            .shape_text_with_spacing(
                SharedString::from(text.to_string()),
                size,
                &[run],
                Some(width),
                None,
                spacing,
                gpui_kit::WordBreak::Normal,
            )
            .map_or(1, |lines| {
                lines.iter().map(|l| l.wrap_boundaries().len() + 1).sum()
            })
    }

    /// The rows in design px: each `.theme-item` as tall as its content
    /// (`domain::theme_picker::row_height`), its description wrapped at
    /// the width the row gives it (the card less the list's padding, the
    /// scrollbar's gutter when the rows overflow, the row's padding and
    /// the swatch).
    fn rows(&mut self, window: &Window, cx: &App) -> Rows {
        let tk = Tokens::get(cx);
        let size = tk.text_px(12.);
        let spacing = tk.body_tracking();
        let swatch = match self.kind {
            Kind::Color => tk.px(20.) + tk.px(12.),
            Kind::Icon => tk.px(ICON_SAMPLES_W) + tk.px(12.),
            Kind::Layout => px(0.),
        };
        // The card's 1px border each side, as `theme-picker` draws it.
        let inner = Self::card_width(window, &tk) - px(2.);
        let family = crate::ui::theme::ui_font_family(cx);
        let mut measure = |gutter: f32| -> Vec<f32> {
            let width = inner
                - tk.px(LIST_PADDING)
                - tk.px(LIST_PADDING + gutter)
                - tk.px(12.) * 2.
                - swatch;
            if self.wrap_at != (width, size, family.clone()) {
                self.wrap_at = (width, size, family.clone());
                self.wraps.clear();
            }
            let wraps = &mut self.wraps;
            self.list
                .visible()
                .iter()
                .map(|c| {
                    let lines = if c.description.trim().is_empty() {
                        0
                    } else {
                        *wraps.entry(c.description.clone()).or_insert_with(|| {
                            Self::wrapped_lines(
                                &c.description,
                                &family,
                                width,
                                size,
                                spacing,
                                window,
                            )
                        })
                    };
                    row_height(lines)
                })
                .collect()
        };
        let mut heights = measure(0.);
        if heights.iter().sum::<f32>() + 2. * LIST_PADDING > LIST_MAX {
            heights = measure(tk.t.scrollbar().gutter);
        }
        Rows::new(&heights)
    }

    /// `selected?.scrollIntoView({ block: "nearest" })`
    /// (`ThemePicker.svelte:113-117`): the least scroll that shows the
    /// highlighted row, measured from the list's padding box.
    fn reveal_selected(&mut self, window: &Window, cx: &App) {
        let Some(i) = self.list.selected_index() else {
            return;
        };
        let z = Tokens::get(cx).scale;
        let rows = self.rows(window, cx);
        let content = rows.total() + 2. * LIST_PADDING;
        let view = content.min(LIST_MAX);
        let current = frac_rows::scroll_top(&self.scroll, content, view, z);
        let top = LIST_PADDING + rows.top(i);
        let bottom = LIST_PADDING + rows.bottom(i);
        frac_rows::reveal(&self.scroll, current, view, top, bottom, z);
    }

    /// Enter or a click: saves the highlighted theme.
    pub fn commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.selected_id() {
            match self.kind {
                Kind::Color => AppState::update_settings(cx, |s| s.theme = id.clone()),
                Kind::Icon => AppState::update_settings(cx, |s| s.icon_theme = id.clone()),
                Kind::Layout => AppState::update_settings(cx, |s| s.layout_theme = id.clone()),
            }
            self.close(window, cx);
        }
    }

    /// Escape or a click outside: the saved theme draws again.
    pub fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close(window, cx);
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closed {
            return;
        }
        self.closed = true;
        // Every close path re-applies the saved theme: after a commit that
        // is the new one, so a commit is never reverted (#251, #164).
        match self.kind {
            Kind::Color => {
                let settings = AppState::get(cx).settings.clone();
                theme::apply_settings(&settings, window, cx);
            }
            Kind::Icon => self.icon_preview = None,
            Kind::Layout => crate::ui::layout::preview(None, cx),
        }
        window.refresh();
        cx.emit(ThemePickerEvent::Closed);
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match e.keystroke.key.as_str() {
            "escape" => self.cancel(window, cx),
            "down" => self.list.step(true),
            "up" => self.list.step(false),
            "pagedown" => self.list.page(true),
            "pageup" => self.list.page(false),
            _ => return,
        }
        // The keyboard moved the selection: a row under the still pointer
        // must not take it back (`mouseMoved = false`).
        self.pointer_moved = false;
        cx.stop_propagation();
        if !self.closed {
            self.preview(window, cx);
        }
    }
}

impl Render for ThemePicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.scroll_pending {
            self.scroll_pending = false;
            self.reveal_selected(window, cx);
        }
        let tk = Tokens::get(cx);
        prompt_placeholder(&self.input, Prompt::ThemePicker, &tk, cx);
        let catalog = AppState::get(cx).themes.clone();
        // `.theme-picker-overlay { padding-top: 15vh }` and the card's
        // `max-width: 90vw`: viewport units the WebView's zoom scales too
        // (`domain::dialog::webkit_vh`, `PX2-N17`: y210 of 1000 at 140%).
        let viewport = window.viewport_size();
        let webkit = |len: Pixels, share: f32| {
            px(crate::domain::dialog::webkit_vh(
                f32::from(len),
                share,
                0.,
                tk.scale,
                false,
            ))
        };
        let top = webkit(viewport.height, 15.);
        let card_w = Self::card_width(window, &tk);
        let original = self.list.original().to_string();
        let selected = self.list.selected_index();
        // `.themes-container { max-height: 400px; overflow-y: auto }` over
        // `.themes-list { padding: 8px }`: rows as tall as their content
        // at WebKit's fractional pitch, only those in view (and the
        // overscan) built (`PX3-N4`). An overflowing list reserves the
        // scrollbar's gutter (`PX3-N5`).
        let rows = self.rows(window, cx);
        let content = rows.total() + 2. * LIST_PADDING;
        let list_h = content.min(LIST_MAX);
        let gutter = if content > LIST_MAX {
            tk.t.scrollbar().gutter
        } else {
            0.
        };
        let shown = rows.window(
            frac_rows::scroll_top(&self.scroll, content, list_h, tk.scale) - LIST_PADDING,
            list_h,
            frac_rows::OVERSCAN,
        );
        let visible = self.list.visible();
        let column = frac_rows::column(&rows, shown, &tk, |i, height| {
            let choice = &visible[i];
            let is_selected = Some(i) == selected;
            let swatch = (self.kind == Kind::Color).then(|| {
                let def = catalog.resolve(&choice.id, false);
                catalog.tokens(&def.id, false)
            });
            let id = choice.id.clone();
            let name = choice.name.clone();
            let row_id = if is_selected {
                ElementId::Name("theme-option-selected".into())
            } else {
                ElementId::NamedInteger("theme-option".into(), i as u64)
            };
            let on_accent = tk.c(|t| t.text_on_accent);
            let desc_color = if is_selected {
                on_accent.opacity(0.8)
            } else {
                tk.c(|t| t.text_tertiary)
            };
            div()
                .id(row_id)
                .test_support()
                .w_full()
                .flex_none()
                .h(height)
                .flex()
                .items_center()
                .gap(tk.px(12.))
                .px(tk.px(12.))
                .py(tk.px(10.))
                .rounded(tk.px(8.))
                .cursor_pointer()
                .when(is_selected, |d| {
                    d.bg(tk.c(|t| t.accent)).text_color(on_accent)
                })
                .when(!is_selected, |d| {
                    d.text_color(tk.c(|t| t.text_primary))
                        .hover(|s| s.bg(tk.c(|t| t.hover)))
                })
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Some(i) = this.list.visible().iter().position(|c| c.id == id) {
                        this.list.hover(i);
                    }
                    this.commit(window, cx);
                }))
                .on_hover(cx.listener(move |this, hovered: &bool, window, cx| {
                    if *hovered {
                        this.hover_row(i, window, cx);
                    }
                }))
                // `.swatch` (`ThemePicker.svelte:212`, `:302-308`): the
                // theme's accent ringed 1px in its divider, the border
                // laid over the swatch's own fill as CSS
                // `background-clip: border-box` does, which a GPUI quad
                // does too (`PX3-N3`). Layouts have none.
                // `.icon-samples` (`ThemePicker.svelte:208-211`): the
                // examples in the row's pack (Follow Color Theme: the
                // theme's suggestion).
                .when(self.kind == Kind::Icon, |d| {
                    let mut sample = tk;
                    sample.icon_pack = pack_for(&choice.id, tk.t.icons.suggestion);
                    d.child(
                        div()
                            .id(("icon-samples", i))
                            .test_support()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(tk.px(10.))
                            .children(ICON_EXAMPLES.iter().enumerate().map(|(k, name)| {
                                div()
                                    .id(("icon-sample", k))
                                    .child(crate::ui::icons::entry_icon(
                                        &sample, name, false, false, false, 16., cx,
                                    ))
                            })),
                    )
                })
                .children(swatch.map(|t| {
                    div()
                        .id(("theme-swatch", i))
                        .test_support()
                        .flex_none()
                        .size(tk.px(20.))
                        .rounded_full()
                        .bg(hsla(t.accent))
                        .border_1()
                        .border_color(hsla(t.divider))
                }))
                // `.theme-info { gap: 2px }`.
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .gap(tk.px(2.))
                        .min_w_0()
                        .child(
                            // `.theme-name`: 14px on the page's 1.5
                            // line, 21px.
                            div()
                                .flex()
                                .items_center()
                                .gap(tk.px(6.))
                                .text_size(tk.text_px(14.))
                                .line_height(relative(1.5))
                                .font_weight(FontWeight::MEDIUM)
                                .child(name.clone().test_text(name))
                                .when(choice.id == original, |d| {
                                    // `.current-tag` (`ThemePicker.svelte:332-341`): an inline
                                    // span, so its fill is the 10px face's
                                    // content area (the `normal` line) and
                                    // its 2px padding, not the name's 1.5
                                    // line (PX6-N5); `letter-spacing:
                                    // 0.05em` (`PS-2`).
                                    d.child(
                                        div()
                                            .id(("theme-current", i))
                                            .test_support()
                                            .flex_none()
                                            .px(tk.px(6.))
                                            .py(tk.px(2.))
                                            .rounded(tk.px(4.))
                                            .text_size(tk.text_px(10.))
                                            .letter_spacing(tk.tracking(0.05, 10.))
                                            .line_height(tk.px(10. * NORMAL_LINE))
                                            .bg(if is_selected {
                                                white().opacity(0.2)
                                            } else {
                                                tk.c(|t| t.hover)
                                            })
                                            .text_color(if is_selected {
                                                on_accent
                                            } else {
                                                tk.c(|t| t.text_tertiary)
                                            })
                                            .child("CURRENT".test_text("current")),
                                    )
                                }),
                        )
                        .child(
                            // `.theme-description`: 12px, an 18px line.
                            div()
                                .text_size(tk.text_px(12.))
                                .line_height(relative(1.5))
                                .text_color(desc_color)
                                .child(
                                    choice
                                        .description
                                        .clone()
                                        .test_text(choice.description.clone()),
                                ),
                        ),
                )
                .into_any_element()
        });
        let empty = rows.is_empty();
        div()
            .id("theme-picker-backdrop")
            .test_support()
            .size_full()
            .flex()
            .justify_center()
            .items_start()
            .pt(top)
            .bg(black().opacity(0.4))
            .occlude()
            // The overlay's `onmousemove={() => { mouseMoved = true; }}`.
            .on_mouse_move(cx.listener(|this, _: &MouseMoveEvent, _, _| {
                this.pointer_moved = true;
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.cancel(window, cx)),
            )
            .child(
                div()
                    .id("theme-picker")
                    .test_support()
                    .w(card_w)
                    .flex()
                    .flex_col()
                    .rounded(tk.px(16.))
                    .bg(tk.c(|t| t.background))
                    .border_1()
                    .border_color(tk.c(|t| t.surface_stroke.over(t.background)))
                    .overflow_hidden()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .capture_key_down(cx.listener(Self::key))
                    // `.search-container` (`ThemePicker.svelte:169-187`,
                    // `:251-272`): the palette emoji (`.search-prefix`,
                    // 18px on the page's 1.5 line), 8px, then the 14px
                    // input on a CSS `normal` line (`PX2-N17`).
                    .child(
                        div()
                            .id("theme-picker-header")
                            .test_support()
                            .flex()
                            .items_center()
                            .gap(tk.px(8.))
                            // 16px padding round the emoji's 27px line: one
                            // authored height and the divider, as the
                            // palette's header, so the rounded padding and
                            // line do not come out 2px short at 140%
                            // (PX6-N5).
                            .h(tk.px(2. * 16. + 18. * 1.5) + px(1.))
                            .px(tk.px(16.))
                            .border_b_1()
                            .border_color(tk.c(|t| t.divider.over(t.background)))
                            .child(
                                div()
                                    .id("theme-picker-prefix")
                                    .test_support()
                                    .flex_none()
                                    .text_size(tk.text_px(18.))
                                    .child(PREFIX.test_text(PREFIX)),
                            )
                            .child(
                                div()
                                    .id("theme-picker-input")
                                    .test_support()
                                    .flex_1()
                                    .min_w_0()
                                    .child(Styled::h(
                                        Input::new(&self.input)
                                            .appearance(false)
                                            .text_size(tk.text_px(14.))
                                            .px(px(0.))
                                            .py(px(0.)),
                                        tk.px(14. * NORMAL_LINE),
                                    )),
                            ),
                    )
                    .when(!empty, |d| {
                        d.child(
                            div()
                                .relative()
                                .w_full()
                                .h(tk.px(list_h))
                                .child(
                                    div()
                                        .id("theme-picker-list")
                                        .test_support()
                                        .size_full()
                                        .overflow_y_scroll()
                                        .track_scroll(&self.scroll)
                                        .child(
                                            div()
                                                .w_full()
                                                .p(tk.px(LIST_PADDING))
                                                .pr(tk.px(LIST_PADDING + gutter))
                                                .child(column),
                                        ),
                                )
                                .child(crate::ui::scrollbar::vertical(
                                    "theme-picker-vbar",
                                    &self.scroll,
                                    &tk,
                                )),
                        )
                    })
                    .child(div().when(empty, |d| {
                        d.p(tk.px(LIST_PADDING)).child(
                            div()
                                .id("theme-picker-empty")
                                .test_support()
                                .p(tk.px(16.))
                                .text_color(tk.c(|t| t.text_tertiary))
                                .child(
                                    "No themes match your filter"
                                        .test_text("No themes match your filter"),
                                ),
                        )
                    })),
            )
    }
}
