//! The large card Ctrl+Enter shows a file in (#2435): as large as what it
//! shows and no larger (#2479), so a note or a small picture is not lost in
//! a box the size of the window.

use super::*;

/// The text font size of a folder listing's names.
const FOLDER_FONT: f32 = 13.0;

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
    let content = preview.read(cx).card_content(room, tk, window, cx);
    let (w, h) = preview::card_size(content, room);
    let card = modal::paint(div(), modal::Card::ScmConfirm, tk)
        .id("preview-card")
        .test_support()
        .flex_none()
        .w(px((w + frame).max(0.)))
        .h(px((h + frame).max(0.)))
        .bg(solid_background(tk))
        .p(inset)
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
        .on_click(move |e, window, cx| {
            if !e.is_keyboard() {
                preview.update(cx, |p, cx| p.set_fullscreen(false, window, cx));
            }
        })
        .into_any_element()
}

impl PreviewView {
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
                let (columns, rows) = preview::text_extent(text, max);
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
