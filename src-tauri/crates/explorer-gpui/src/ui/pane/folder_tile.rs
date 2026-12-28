//! A folder in the Images view (#2509): its pictures cut to a folder's
//! outline (`domain::folder_tile`), its name on the front, with an entry's
//! gestures. The bitmap is the thumbnail cache's, under the folder's path;
//! the outline's marks (selected, under the pointer, taking a drop) are
//! drawn over it here.

use std::sync::Arc;

use gpui_kit::base::TestTextExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::bin::TrashDrag;
use super::photos::{design_size, snapped, OUTLINE, OUTLINE_GAP};
use super::{clipboard_badge, git_chip, link_badge, EntryDrag, InlineEdit, PaneView, RowTexts};
use crate::domain::file_view::Rect;
use crate::domain::folder_preview::{tilt_density, FolderImages};
use crate::domain::folder_tile::{front_height, outline, Art, PLAIN_SHADE};
use crate::domain::photo_rows::More;
use crate::domain::theme::Rgba;
use crate::domain::thumbnails::{ThumbForm, ThumbKey};
use crate::ui::app_state::AppState;
use crate::ui::theme::{hsla, Tokens};

/// On a tile narrower than this the front is all its name's.
const COUNTED_FROM: f32 = 110.0;
const WHITE: Rgba = Rgba(255, 255, 255, 255);
const BLACK: Rgba = Rgba(0, 0, 0, 255);

/// What is drawn on a tile's outline.
#[derive(Clone, Copy)]
struct Marks {
    selected: bool,
    /// Under the keyboard cursor.
    ring: bool,
    hovered: bool,
}

impl PaneView {
    /// The folder at `pos` in its `rect`. Its name is edited in place.
    pub(super) fn folder_tile(
        &self,
        pos: usize,
        rect: Rect,
        now: i64,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.ask_empty(pos, cx);
        let texts = self.entry_texts(pos, now, cx)?;
        let selected = self.state.selection.is_selected(&texts.path);
        let editing = matches!(&self.state.edit, Some(InlineEdit::Rename { path, .. }) if *path == texts.path);
        let hovered =
            !self.marquee_active() && self.peek.hovered.as_deref() == Some(texts.path.as_str());
        let images = self.folder_images(pos, &texts, cx);
        let at = snapped(rect, tk);
        let count = match images.as_deref() {
            _ if rect.width < COUNTED_FROM => String::new(),
            _ if texts.empty_dir => "Empty".into(),
            Some(FolderImages { count: Some(n), .. }) if *n > 0 => n.to_string(),
            _ => String::new(),
        };
        let label = if editing {
            let error = (self.state.edit.as_ref()).and_then(|e| Some(e.error()?.to_string()));
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(tk.px(8.))
                .child(self.editor_anchor(tk))
                .children(error.map(|e| div().text_size(tk.text_px(11.)).child(e)))
                .into_any_element()
        } else {
            self.folder_label(&texts, &texts.name, &count, tk, cx)
        };
        let marks = Marks {
            selected,
            ring: self.ring_row == Some(pos),
            hovered,
        };
        let tick = (!self.single_select() && (selected || hovered))
            .then(|| self.photo_tick(pos, &texts.path, selected, tk, cx));
        let face = self.folder_face(&texts, images.as_deref(), at, label, marks, tk, cx);
        Some(
            place(at)
                .child(
                    self.row_shell(pos, &texts, selected, tk, cx)
                        .size_full()
                        .cursor_pointer()
                        .child(face)
                        .children(tick),
                )
                .into_any_element(),
        )
    }

    /// The tile the folders past the row wait behind. A press shows them.
    pub(super) fn more_folders(
        &self,
        more: &More,
        now: i64,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let first = more.past.start;
        let texts = self.entry_texts(first, now, cx)?;
        let images = self.folder_images(first, &texts, cx);
        let at = snapped(more.rect, tk);
        let label = name_and_count(
            format!("{} more", more.past.len()),
            0,
            if more.rect.width < COUNTED_FROM {
                ""
            } else {
                "Show all"
            },
            tk,
        );
        let marks = Marks {
            selected: false,
            ring: false,
            hovered: false,
        };
        let face = self.folder_face(&texts, images.as_deref(), at, label, marks, tk, cx);
        let tile = div()
            .id("folders-more")
            .test_support()
            .size_full()
            .relative()
            .cursor_pointer()
            .child(face);
        let tile = Self::own_press(tile, cx, |this, cx| {
            this.show_all_folders(true);
            cx.notify();
        });
        Some(place(at).child(tile).into_any_element())
    }

    /// The button under every folder that shows one row of them again.
    pub(super) fn fewer_folders(
        &self,
        more: &More,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let hover = tk.c(|t| t.hover);
        let button = div()
            .id("folders-fewer")
            .test_support()
            .h_full()
            .flex()
            .items_center()
            .px(tk.px(8.))
            .rounded(tk.radius(6.))
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .text_size(tk.text_px(13.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(tk.c(|t| t.text_secondary))
            .child("Show fewer folders".test_text("Show fewer folders"));
        let past = more.past.clone();
        let button = Self::own_press(button, cx, move |this, cx| {
            this.hide_folders(&past);
            cx.notify();
        });
        place(snapped(more.rect, tk))
            .flex()
            .child(button)
            .into_any_element()
    }

    /// The folder's name, its marks and its `count`, for the front.
    fn folder_label(
        &self,
        texts: &RowTexts,
        name: &str,
        count: &str,
        tk: &Tokens,
        cx: &App,
    ) -> AnyElement {
        let clipboard = &AppState::get(cx).clipboard;
        let cut = clipboard.is_cut(&texts.path);
        let badge = (cut || clipboard.is_copied(&texts.path))
            .then(|| clipboard_badge(&texts.path, cut, tk));
        let ink = tk.on_accent(WHITE);
        let chip = git_chip(texts, false, None, tk).map(|chip| {
            div()
                .flex_none()
                .rounded(tk.radius(4.))
                .bg(tk.c(|t| t.card))
                .child(chip)
        });
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(tk.px(6.))
            .child(name_and_count(name.to_string(), texts.diff_at, count, tk))
            .children(texts.is_symlink.then(|| link_badge(texts, &ink)))
            .children(chip)
            .children(badge)
            .into_any_element()
    }

    /// The tile's picture with `label` on its front, filling `at`: plain
    /// where the folder has no pictures, or none yet.
    #[allow(clippy::too_many_arguments)]
    fn folder_face(
        &self,
        texts: &RowTexts,
        images: Option<&FolderImages>,
        at: Bounds<Pixels>,
        label: AnyElement,
        marks: Marks,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let size @ (width, height) = design_size(at, tk);
        let picture = (images.filter(|images| !images.shown.is_empty()))
            .and_then(|images| self.folder_picture(&texts.path, images, size, tk, cx));
        // The theme's folder colour, quiet enough to stand among photos and
        // for the white name on its shaded front (#2559).
        let ground = tk.t.folder.mix(tk.t.background, 45.0);
        let pictured = picture.is_some();
        let front = front_height(height);
        let layer = || div().absolute().top_0().left_0().size_full();
        let base = match picture {
            Some(picture) => img(ImageSource::Render(picture))
                .w(at.size.width)
                .h(at.size.height)
                .object_fit(ObjectFit::Fill)
                .id(SharedString::from(format!("folder-art-{}", texts.path)))
                .test_support()
                .into_any_element(),
            None => shape(size, tk, move |shape, window, _| {
                shape.fill(hsla(ground), window);
            })
            .into_any_element(),
        };
        let faded = texts.ghost();
        let (accent, ground_line) = (tk.c(|t| t.accent), tk.c(|t| t.background));
        let ring = tk.t.entry_focus_edge();
        // For the shape to show where a photo is as light as the pane.
        let edge = tk.c(|t| t.text_primary).opacity(0.14);
        let path = crate::domain::wire::native(&texts.path);
        let over = shape((width, height), tk, move |shape, window, cx| {
            if marks.hovered && !marks.selected {
                shape.fill(white().opacity(0.08), window);
            }
            if shape.takes_drop(&path, window, cx) {
                shape.fill(accent.opacity(0.35), window);
                shape.line(OUTLINE, 0., accent, window);
            } else if marks.selected {
                shape.line(OUTLINE_GAP, OUTLINE, ground_line, window);
                shape.line(OUTLINE, 0., accent, window);
            } else if marks.ring {
                shape.line(OUTLINE_GAP, 0., hsla(ring), window);
            } else {
                shape.line(1., 0., edge, window);
            }
        });
        // White text needs the front as dark as it is, faded or not.
        let shade = match (pictured, faded.quiet_name) {
            (true, false) => 0.,
            (true, true) => 0.4,
            (false, _) => PLAIN_SHADE,
        };
        div()
            .size_full()
            .relative()
            .child(
                super::ghost_icon(&texts.path, faded, marks.selected)
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .test_support()
                    .child(base),
            )
            .child(
                div()
                    .absolute()
                    .left_0()
                    .bottom_0()
                    .w_full()
                    .h(tk.px(front))
                    .px(tk.px(12.))
                    .rounded_b(px(5. * tk.scale))
                    .bg(hsla(BLACK).opacity(shade))
                    .flex()
                    .items_center()
                    .child(label),
            )
            .child(layer().child(over))
            .into_any_element()
    }

    /// The tile's bitmap. While one for a new size or changed pictures is
    /// made, the folder keeps the one it has.
    fn folder_picture(
        &self,
        path: &str,
        images: &FolderImages,
        (width, height): (f32, f32),
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> Option<Arc<RenderImage>> {
        let density = tilt_density(self.device_scale * tk.scale);
        let key = ThumbKey {
            path: path.to_string(),
            version: (None, 0, images.version()),
            size: self.state.tile_layout.tile,
            form: ThumbForm::Folder(Art::near(width, height, density)),
        };
        crate::ui::thumbnails::request(&key, cx.entity_id(), cx)
            .or_else(|| crate::ui::thumbnails::ready_for_path(path, cx).pop())
    }
}

/// The box a tile fills.
fn place(at: Bounds<Pixels>) -> Div {
    div()
        .absolute()
        .left(at.left())
        .top(at.top())
        .w(at.size.width)
        .h(at.size.height)
}

fn name_and_count(name: String, diff_at: usize, count: &str, tk: &Tokens) -> AnyElement {
    let count = SharedString::from(count.to_string());
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .gap(tk.px(8.))
        .whitespace_nowrap()
        .text_color(white())
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis()
                .text_size(tk.text_px(13.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(super::distinct_text::name(&name, diff_at)),
        )
        .when(!count.is_empty(), |d| {
            d.child(
                div()
                    .flex_none()
                    .text_size(tk.text_px(12.))
                    .child(count.clone().test_text(count)),
            )
        })
        .into_any_element()
}

/// The tile's outline where it is painted.
struct Shape {
    bounds: Bounds<Pixels>,
    size: (f32, f32),
    scale: f32,
}

/// An element that paints the outline of a tile of `size`.
fn shape(
    size: (f32, f32),
    tk: &Tokens,
    paint: impl Fn(Shape, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let scale = tk.scale;
    canvas(
        |_, _, _| {},
        move |bounds, _, window, cx| {
            let shape = Shape {
                bounds,
                size,
                scale,
            };
            paint(shape, window, cx);
        },
    )
    .size_full()
}

impl Shape {
    fn paint(&self, mut path: PathBuilder, inset: f32, color: Hsla, window: &mut Window) {
        let (width, height) = self.size;
        let at =
            |(x, y): (f32, f32)| self.bounds.origin + point(px(x * self.scale), px(y * self.scale));
        super::tiles::trace(&mut path, &outline(width, height, inset), at, self.scale);
        if let Ok(path) = path.build() {
            window.paint_path(path, color);
        }
    }

    fn fill(&self, color: Hsla, window: &mut Window) {
        self.paint(PathBuilder::fill(), 0., color, window);
    }

    /// A line `width` wide, its outer edge `within` the outline.
    fn line(&self, width: f32, within: f32, color: Hsla, window: &mut Window) {
        let path = PathBuilder::stroke(px((width * self.scale).max(1.)));
        self.paint(path, within + width / 2., color, window);
    }

    /// Whether what is dragged is over the folder `path` and may drop there.
    fn takes_drop(&self, path: &std::path::Path, window: &Window, cx: &App) -> bool {
        let entries = cx.active_drag_value::<EntryDrag>();
        let takes = match entries {
            Some(drag) => !drag.paths().iter().any(|p| p == path),
            None => {
                cx.active_drag_value::<ExternalPaths>().is_some()
                    || cx.active_drag_value::<TrashDrag>().is_some()
            }
        };
        takes && self.bounds.contains(&window.mouse_position())
    }
}
