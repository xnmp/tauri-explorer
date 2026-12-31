//! The large card Ctrl+Enter shows a file in (#2435): as large as what it
//! shows and no larger (#2479), so a note or a small picture is not lost in
//! a box the size of the window.

use super::*;

/// The text font size of a folder listing's names.
const FOLDER_FONT: f32 = 13.0;

/// How long the spinner of a card not yet shown takes to stand out; it is
/// not seen for the first half.
const WAIT: std::time::Duration = std::time::Duration::from_millis(800);

/// The large card's close button's column, unzoomed as the button is.
pub(super) const CARD_EXIT: f32 = 44.;

/// The height of [`PreviewView::render_info`]'s rows side by side with the
/// header: `rows` lines of 11px text, 2px apart, in 8px of padding.
pub(super) fn info_height(rows: usize, tk: &Tokens) -> f32 {
    let line = f32::from(tk.text_px(11. * 1.5)).ceil();
    let rows = rows.max(2) as f32;
    rows * line + (rows - 1.) * f32::from(tk.px(2.)) + 2. * f32::from(tk.px(8.)) + 2.
}

/// `overlay`, over the whole window, as the dimmed ground of a large card
/// that holds the fullscreen `preview`. A press beside it closes it.
pub(in crate::ui) fn large_card<E>(
    overlay: E,
    preview: Entity<PreviewView>,
    tk: &Tokens,
    window: &Window,
    cx: &App,
) -> AnyElement
where
    E: StatefulInteractiveElement + ParentElement + Styled + IntoElement,
{
    let chrome = modal::Card::ScmConfirm.chrome(tk);
    let shown = preview.clone();
    // The content is square: it stands inside the card's round corners.
    let inset = tk.radius(chrome.radius);
    let frame = 2. * (f32::from(inset) + tk.bevel.map_or(1., |_| tk.scale * bevel::EDGE));
    let window_size = window.viewport_size();
    let (w, h) = (f32::from(window_size.width), f32::from(window_size.height));
    let room = (w * 0.88 - frame, h - w * 0.08 - frame);
    // The info row stands over the content, and leaves the rest of the room
    // to it.
    let info = match AppState::get(cx).settings.show_preview_info {
        true => info_height(preview.read(cx).info().len(), tk),
        false => 0.,
    };
    let room = (room.0, (room.1 - info).max(0.));
    let content = preview.read(cx).card_content(room, tk, window, cx);
    let (w, h) = preview::card_size(content, room);
    preview.read(cx).card_width.set(px(w));
    let h = h + info;
    // Until its picture or text is there the card is laid out, which starts
    // the decode and keeps the keyboard, but not seen: it would open small
    // and empty, then full size and empty (#2504).
    let shows = preview.read(cx).reveals_card(cx);
    let wait = (!shows).then(|| {
        div()
            .id("preview-card-wait")
            .test_support()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .child(spinner(tk))
            .with_animation("preview-card-wait", Animation::new(WAIT), |el, t| {
                el.opacity((2. * t - 1.).max(0.))
            })
    });
    let card = modal::paint(div(), modal::Card::ScmConfirm, tk)
        .id("preview-card")
        .test_support()
        .flex_none()
        .w(px((w + frame).max(0.)))
        .h(px((h + frame).max(0.)))
        .bg(solid_background(tk))
        .p(inset)
        .when(!shows, |d| d.opacity(0.))
        .occlude()
        .on_click(|_, _, cx| cx.stop_propagation())
        .child(shown);
    overlay
        .bg(crate::ui::theme::modal_backdrop(tk.t.dark))
        .child(modal::backdrop_blur(tk))
        .flex()
        .items_center()
        .justify_center()
        .child(card)
        .children(wait)
        .on_click(move |e, window, cx| {
            if !e.is_keyboard() {
                preview.update(cx, |p, cx| p.set_fullscreen(false, window, cx));
            }
        })
        .into_any_element()
}

/// Whether `key` is a shortcut of Open Large Preview, which acts elsewhere:
/// in the file list.
pub(super) fn opens_large_preview(key: &Keystroke, cx: &App) -> bool {
    let open = Run::keys(CommandId::OpenLargePreview);
    let (keymap, key) = (cx.key_bindings(), std::slice::from_ref(key));
    let keymap = keymap.borrow();
    let mut bindings = keymap.bindings_for_action(&open);
    bindings.any(|binding| binding.match_keystrokes(key) == Some(false))
}

/// `.spinner`: 20px, in the accent (`PreviewPane.svelte`).
pub(super) fn spinner(tk: &Tokens) -> impl IntoElement {
    crate::ui::spinner::spinner("preview-loading", crate::ui::spinner::Size::Preview, tk)
}

impl PreviewView {
    /// Whether the preview is a large card over the window.
    pub fn is_modal(&self) -> bool {
        self.modal
    }

    pub(in crate::ui) fn set_modal(&mut self, on: bool) {
        self.modal = on;
        self.expanded = false;
        self.revealed.set(false);
    }

    /// Whether the large card is seen: once what it opened on is there, and
    /// from then on, whichever files are stepped through.
    fn reveals_card(&self, cx: &App) -> bool {
        let ready = match self.content() {
            PreviewContent::Loading { .. } => false,
            PreviewContent::Image { path, .. } => {
                let decoded = &AppState::get(cx).decoded;
                decoded.lock_or_recover().pixels(path).is_some()
            }
            _ => true,
        };
        self.revealed.set(self.revealed.get() || ready);
        self.revealed.get()
    }

    /// The window pixels the content takes in the large card, `room` at
    /// most; `None` for content that takes all there is (a PDF, a video, a
    /// web page, a diff, anything of unknown size).
    fn card_content(
        &self,
        room: (f32, f32),
        tk: &Tokens,
        window: &Window,
        cx: &App,
    ) -> Option<(f32, f32)> {
        if self.diff.target().is_some() || self.target().is_some() {
            return None;
        }
        let settings = &AppState::get(cx).settings;
        // Text zooms about its corner, a picture about its centre.
        let zoom = self.zoom.zoom;
        let picture = |pixels: Option<(u32, u32)>| {
            let (w, h) = pixels?;
            Some(preview::card_picture((w as f32, h as f32), zoom, room))
        };
        let char_width = |family: SharedString, size: f32| {
            let ts = window.text_system();
            let id = ts.resolve_font(&gpui_kit::font(family));
            ts.ch_width(id, px(size))
                .map_or(size * 0.6, f32::from)
                .max(1.)
        };
        // The text's padding, then the close button beside its first line
        // and the zoom readout under its last.
        let scale = tk.scale * zoom;
        let (pad, exit, pill) = (32. * scale, 40., 32.);
        let font = settings.preview_font_size * scale;
        match self.content() {
            PreviewContent::Image { pixels, .. } => picture(*pixels),
            PreviewContent::Loading {
                held: Some((_, pixels)),
            } => picture(*pixels),
            PreviewContent::Empty
            | PreviewContent::Loading { held: None }
            | PreviewContent::Unsupported
            | PreviewContent::Error(_) => Some((0., 0.)),
            PreviewContent::Text { text, .. } | PreviewContent::Code { text, .. } => {
                let family = crate::ui::theme::mono_stack(crate::ui::theme::MonoStack::Preview, cx);
                let char = char_width(family, font);
                let max = ((room.0 - pad - exit) / char).floor().max(1.) as usize;
                // Code is not wrapped: it scrolls sideways.
                let wrap = match self.content() {
                    PreviewContent::Code { .. } => usize::MAX,
                    _ => max,
                };
                let (columns, rows) = preview::text_extent(text, wrap);
                Some((
                    (columns as f32 + 0.5) * char + pad + exit,
                    rows as f32 * font * TEXT_LINE_HEIGHT + pad + pill,
                ))
            }
            PreviewContent::Markdown {
                math: None,
                properties,
                source,
                ..
            } => {
                let char = char_width(crate::ui::theme::ui_font_family(cx), font);
                let max = ((room.0 - pad - exit) / char).floor().max(1.) as usize;
                let (columns, _) =
                    preview::text_extent(source, max.min(preview::CARD_PAGE_COLUMNS));
                let lines = preview::markdown_lines(source, columns)?;
                // The properties panel: its rows, padding and margin.
                let panel = match properties.len() {
                    0 => 0.,
                    n => n as f32 * (font * markdown::LINE_HEIGHT + 9. * scale) + 32. * scale,
                };
                let text = lines * font * markdown::LINE_HEIGHT;
                Some((
                    columns as f32 * char + pad + exit,
                    text + panel + pad + pill,
                ))
            }
            PreviewContent::Folder {
                children,
                collapsed_root,
                ..
            } => {
                let rows = visible_children(children, settings.show_hidden);
                let longest = rows.iter().map(|c| wire::display(&c.name).chars().count());
                let char = char_width(crate::ui::theme::ui_font_family(cx), FOLDER_FONT * tk.scale);
                let root = collapsed_root.as_ref().map_or(0., |_| 40.);
                Some((
                    longest.max().unwrap_or(0) as f32 * char + 56. * tk.scale + exit,
                    (rows.len() as f32 * FOLDER_ROW + 8. + root) * tk.scale,
                ))
            }
            PreviewContent::Csv { table } => {
                let rows = std::iter::once(&table.header).chain(&table.rows);
                let bar = tk.scrollbar().gutter;
                let width: f32 = table.column_widths().iter().sum();
                let height: f32 = rows.map(|r| preview::csv_row_height(r)).sum();
                Some(((width + bar) * tk.scale + exit, (height + bar) * tk.scale))
            }
            PreviewContent::Markdown { math: Some(_), .. }
            | PreviewContent::Html { .. }
            | PreviewContent::Pdf { .. }
            | PreviewContent::Video { .. } => None,
        }
    }
}

impl PreviewView {
    /// Whether it is drawn as a card, and has not been made to fill the window.
    pub fn is_card(&self) -> bool {
        self.modal && !self.expanded
    }

    /// Fills the window with what is previewed, from the pane or the large
    /// card.
    pub(super) fn fill_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.modal {
            return self.set_fullscreen(true, window, cx);
        }
        self.expanded = true;
        self.zoom = ZoomView::default();
        self.drag = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Goes back to where [`Self::fill_window`] was asked for; from the card
    /// itself, closes it.
    pub(in crate::ui) fn step_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.expanded {
            return self.set_fullscreen(false, window, cx);
        }
        self.expanded = false;
        self.zoom = ZoomView::default();
        self.drag = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// What a viewer's own full screen button or double click does.
    pub(super) fn toggle_fill(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.fullscreen && !self.is_card() {
            self.step_back(window, cx);
        } else {
            self.fill_window(window, cx);
        }
    }
}
