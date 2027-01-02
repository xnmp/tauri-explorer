//! The Images view (#2467): the folder's folders as tiles (`folder_tile`),
//! then its photos in rows that fill the width, under day headings while sorted by date. The layout is
//! `domain::photo_rows`'s and the order `model::photos`'s; both need every
//! photo's size and date, so this reads the headers first and keeps the
//! pane blank, briefly, until they are in.

use std::rc::Rc;
use std::time::Duration;

use explorer_platform::files::photo_info::get_photo_info;
use gpui_kit::assets::IconName;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::tiles::{GRID_TOP, GRID_X};
use super::{clipboard_badge, git_chip, link_badge, PaneView};
use crate::domain::file_view::Rect;
use crate::domain::folder_tile::RADIUS;
use crate::domain::navigation::{NavKey, NavModifiers};
use crate::domain::photo_rows::{self, Frame, Heading, Layout};
use crate::domain::selection::{ClickModifiers, VisibleRows as _};
use crate::domain::sort_prefs::SortKey;
use crate::domain::thumbnails;
use crate::ui::app_state::AppState;
use crate::ui::theme::Tokens;
use crate::ui::tooltip::TooltipExt as _;

/// How long a folder just opened stays blank for its headers: longer, and
/// the photos show, to settle as the rest come in.
const HOLD: Duration = Duration::from_millis(400);
/// Headers read at a time; the photos move to what they told after each
/// round, not after each file.
const READ_TOGETHER: usize = 512;
/// Drawn beyond the viewport, each way.
const OVERSCAN: f32 = 200.0;
/// A selected photo's outline, and the line that parts it from the photo.
pub(super) const OUTLINE: f32 = 3.0;
pub(super) const OUTLINE_GAP: f32 = 1.5;
/// The tick, and the corner that takes its press.
const TICK: f32 = 18.0;
const TICK_CORNER: f32 = 32.0;

#[derive(Default)]
pub(super) struct PhotosView {
    folder: String,
    /// The projection whose photos were all read.
    read: Option<u64>,
    reading: Option<Task<()>>,
    /// Blank until it ends, or every header is in.
    hold: Option<Task<()>>,
    laid_out: Option<(LayoutKey, Rc<Layout>)>,
    /// The cursor's photo is to be scrolled to once laid out.
    reveal: bool,
    /// The heading under the pointer.
    hovered_day: Option<usize>,
    /// Every folder is shown, not one row of them.
    all_folders: bool,
}

#[derive(Clone, Copy, PartialEq)]
struct LayoutKey {
    projection: u64,
    viewport: (f32, f32),
    gutter: f32,
    top: f32,
    row_height: f32,
    all_folders: bool,
}

/// `rect` in the window's pixels, each edge snapped on its own, so every
/// gap is as wide as the next.
pub(super) fn snapped(rect: Rect, tk: &Tokens) -> Bounds<Pixels> {
    let edge = |v: f32| px((v * tk.scale).round());
    Bounds::from_corners(
        point(edge(rect.x), edge(rect.y)),
        point(edge(rect.x + rect.width), edge(rect.y + rect.height)),
    )
}

/// The size of a [`snapped`] box in design pixels.
pub(super) fn design_size(at: Bounds<Pixels>, tk: &Tokens) -> (f32, f32) {
    let design = |v: Pixels| f32::from(v) / tk.scale;
    (design(at.size.width), design(at.size.height))
}

/// How far above its bottom a box with corners of `radius` is `inset` wide of
/// its sides.
fn corner_rise(radius: f32, inset: f32) -> f32 {
    let from_centre = (radius - inset).max(0.0);
    radius - (radius * radius - from_centre * from_centre).sqrt()
}

impl PaneView {
    // ── Headers ───────────────────────────────────────────────────────────

    /// Before a frame: reads the headers of photos new to the view, and
    /// orders the photos once they are in.
    pub(super) fn sync_photos(&mut self, cx: &mut Context<Self>) {
        let folder = (self.state.shows_images())
            .then(|| self.state.drawn_folder().map(str::to_string))
            .flatten();
        let Some(folder) = folder else {
            self.photos = PhotosView::default();
            return;
        };
        if self.photos.folder != folder {
            self.set_tiles_scroll_top(0.0);
            let timer = cx.background_executor().timer(HOLD);
            let hold = cx.spawn(async move |this, cx| {
                timer.await;
                let _ = this.update(cx, |this, cx| {
                    this.photos.hold = None;
                    cx.notify();
                });
            });
            self.photos = PhotosView {
                folder,
                hold: Some(hold),
                reveal: self.photos.reveal,
                ..PhotosView::default()
            };
        }
        if self.photos.read == Some(self.state.projection()) || self.photos.reading.is_some() {
            return;
        }
        // The bin's rows are no readable files (`trash://<id>`).
        let unread = match self.in_bin() {
            true => Vec::new(),
            false => self.state.unread_photos(READ_TOGETHER),
        };
        if unread.is_empty() {
            self.photos.read = Some(self.state.projection());
            self.photos.hold = None;
            return;
        }
        let headers = futures::future::join_all(
            (unread.iter())
                .map(|key| crate::model::platform::spawn(get_photo_info(key.path.clone()))),
        );
        let headers = crate::ui::mutations::tracked(headers, cx);
        self.photos.reading = Some(cx.spawn(async move |this, cx| {
            let headers = headers.await;
            let _ = this.update(cx, |this, cx| {
                this.photos.reading = None;
                this.state.photos_read(unread.into_iter().zip(headers));
                cx.notify();
            });
        }));
    }

    // ── Layout ────────────────────────────────────────────────────────────

    /// The photos laid out for this frame. A folder behind "N more" is shown
    /// once it is selected or under the cursor: nothing acts on what cannot
    /// be seen.
    fn lay_out_photos(&mut self) -> Rc<Layout> {
        let layout = self.lay_out_folders_and_photos();
        let hidden = layout.more.as_ref().filter(|more| !more.shown);
        if !hidden.is_some_and(|more| self.any_in_use(&layout, &more.past)) {
            return layout;
        }
        self.show_all_folders(true);
        self.lay_out_folders_and_photos()
    }

    /// The first photo in view is kept where it is when they move.
    fn lay_out_folders_and_photos(&mut self) -> Rc<Layout> {
        let creating = self.is_creating();
        let tile = self.state.tile_layout;
        let key = LayoutKey {
            projection: self.state.projection(),
            viewport: (self.design_viewport().0, self.clear_height()),
            gutter: self.gutter,
            top: GRID_TOP + if creating { tile.row_pitch() } else { 0.0 },
            row_height: tile.tile.display as f32,
            all_folders: self.photos.all_folders,
        };
        let last = self.photos.laid_out.take();
        if let Some((_, layout)) = last.as_ref().filter(|(k, _)| *k == key) {
            let layout = Rc::clone(layout);
            self.photos.laid_out = last;
            return layout;
        }
        let (folders, photos) = (self.state.photo_folders(), self.state.photos());
        let build = |gutter: f32| {
            let width = key.viewport.0 - 2.0 * GRID_X - gutter;
            let frame = Frame {
                left: GRID_X,
                top: key.top,
                width,
                row_height: photo_rows::row_height(key.row_height, width),
                all_folders: key.all_folders,
                days: self.state.groups_photos_by_day(),
            };
            Layout::build(&folders, &photos, frame)
        };
        // The scrollbar's strip comes out of the rows only when they scroll.
        let wide = build(0.0);
        let layout = Rc::new(match wide.bottom + GRID_TOP > key.viewport.1 {
            true => build(key.gutter),
            false => wide,
        });
        let top = self.tiles_scroll_top(false);
        if let Some((_, last)) = last.filter(|_| top > 0.0) {
            let moved = last.spots.first_below(top).and_then(|(path, was)| {
                let rect = layout.spots.rect(&path)?;
                Some(rect.y - was)
            });
            self.set_tiles_scroll_top(top + moved.unwrap_or(0.0));
        }
        self.photos.laid_out = Some((key, Rc::clone(&layout)));
        layout
    }

    /// Shows every folder, or one row of them.
    pub(super) fn show_all_folders(&mut self, all: bool) {
        self.photos.all_folders = all;
    }

    /// Whether an entry at `range` is selected or under the cursor.
    fn any_in_use(&self, layout: &Layout, range: &std::ops::Range<usize>) -> bool {
        let selection = &self.state.selection;
        (selection.iter().chain(selection.cursor()))
            .filter_map(|path| layout.spots.index_of(path))
            .any(|at| range.contains(&at))
    }

    /// Back to one row of folders: those of `past` that go are let go of,
    /// and the cursor stays on the last one left.
    pub(super) fn hide_folders(&mut self, past: &std::ops::Range<usize>) {
        let Some((_, layout)) = &self.photos.laid_out else {
            return;
        };
        if self.any_in_use(&Rc::clone(layout), past) {
            let last = self.state.path_at(past.start.saturating_sub(1));
            self.state.selection.clear();
            self.state.selection.set_cursor(last);
        }
        self.show_all_folders(false);
    }

    /// Scrolls to the cursor's photo in the next frame, which lays it out.
    pub(super) fn reveal_photo(&mut self) {
        self.photos.reveal = true;
    }

    fn scroll_to_photo(&mut self, layout: &Layout) {
        let max = (layout.bottom + GRID_TOP - self.clear_height()).max(0.0);
        let top = self.tiles_scroll_top(false);
        let mut target = top;
        if std::mem::take(&mut self.photos.reveal) {
            let cursor = self.state.selection.cursor();
            if let Some(at) = cursor.and_then(|path| layout.spots.index_of(path)) {
                let rect = layout.spots.rects()[at];
                // Its day's heading shows with a photo in the day's first row.
                let heading =
                    (layout.heading_of(at)).filter(|h| h.rect.y + h.rect.height + 1.0 >= rect.y);
                let y = heading.map_or(rect.y, |h| h.rect.y);
                let view = self.clear_height();
                target = super::file_view::reveal_top(top, view, y, rect.y + rect.height);
            }
        }
        if (target.clamp(0.0, max) - top).abs() > 0.01 {
            self.set_tiles_scroll_top(target.clamp(0.0, max));
        }
    }

    /// Moves among the photos: across a row, and up and down to the nearest.
    pub(super) fn photo_nav(
        &mut self,
        key: NavKey,
        mods: NavModifiers,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((_, layout)) = self.photos.laid_out.as_ref().filter(|_| !mods.alt) else {
            return false;
        };
        let layout = Rc::clone(layout);
        if let Some(at) = self.step_spots(&layout.spots, key, mods) {
            self.state.cursor_pos = Some(at);
            self.reveal_cursor_by_keyboard();
            cx.notify();
        }
        true
    }

    // ── Drawing ───────────────────────────────────────────────────────────

    pub(super) fn render_photos(&mut self, tk: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        if self.photos.hold.is_some() {
            return div().size_full().into_any_element();
        }
        let layout = self.lay_out_photos();
        self.scroll_to_photo(&layout);
        let top = self.tiles_scroll_top(false);
        let (y0, y1) = (top - OVERSCAN, top + self.design_viewport().1 + OVERSCAN);
        let now = AppState::now_ms();
        let rects = layout.spots.rects();
        let from = rects.partition_point(|r| r.y + r.height < y0);
        let hidden = match &layout.more {
            Some(more) if !more.shown => more.past.clone(),
            _ => 0..0,
        };
        let entries: Vec<AnyElement> = (from..rects.len())
            .take_while(|&pos| rects[pos].y <= y1)
            .filter(|pos| !hidden.contains(pos))
            .filter_map(|pos| match self.state.is_photo(pos) {
                true => self.photo(pos, rects[pos], now, tk, cx),
                false => self.folder_tile(pos, rects[pos], now, tk, cx),
            })
            .collect();
        let more = (layout.more.as_ref())
            .filter(|more| more.rect.y <= y1 && more.rect.y + more.rect.height >= y0)
            .and_then(|more| match more.shown {
                true => Some(self.fewer_folders(more, tk, cx)),
                false => self.more_folders(more, now, tk, cx),
            });
        let today = chrono::Local::now().date_naive();
        let headings: Vec<AnyElement> = (layout.headings_between(y0, y1))
            .map(|i| self.day_heading(i, &layout.headings[i], today, tk, cx))
            .collect();
        let create = self.is_creating().then(|| {
            let tile = self.state.tile_layout;
            div()
                .absolute()
                .left(tk.px(GRID_X))
                .top(tk.px(GRID_TOP))
                .w(tk.px(tile.min_width))
                .h(tk.px(tile.row_pitch()))
                .child(self.render_tile_create(tk, cx))
        });
        let content = div()
            .id("photos")
            .test_support()
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.peek.tiles_scroll)
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(tk.px(layout.bottom + GRID_TOP + self.clipboard_room))
                    .child(self.scroller_probe())
                    .children(create)
                    .children(headings)
                    .children(entries)
                    .children(more),
            );
        let content =
            crate::ui::scrollbar::with_vertical(content, "tiles-vbar", &self.peek.tiles_scroll, tk);
        // GPUI clips to a rectangle, so a photo at the edge would cross the
        // pane's round corners: it stops where they have curved clear of it
        // (#2674).
        let radius = self.layout.as_ref().map_or(0.0, |lt| lt.split_pane.radius);
        let clear = tk.px(corner_rise(radius, GRID_X)).ceil();
        div()
            .size_full()
            .py(clear)
            .child(content)
            .into_any_element()
    }

    /// One photo in its `rect`, with an entry's gestures. Selected, it is
    /// outlined and keeps its tick; under the pointer it offers one, which
    /// adds it to the selection.
    fn photo(
        &self,
        pos: usize,
        rect: Rect,
        now: i64,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let texts = self.entry_texts(pos, now, cx)?;
        let selected = self.state.selection.is_selected(&texts.path);
        let hovered =
            !self.marquee_active() && self.peek.hovered.as_deref() == Some(texts.path.as_str());
        let at = snapped(rect, tk);
        let size = design_size(at, tk);
        let picture = self.photo_picture(pos, &texts, size, tk, cx);
        let ghost = super::ghost_icon(&texts.path, texts.ghost(), selected)
            .absolute()
            .top_0()
            .left_0()
            .gtk_tooltip(SharedString::from(texts.name.clone()))
            .test_support()
            .child(picture);
        let tick = (!self.single_select() && (selected || hovered))
            .then(|| self.photo_tick(pos, &texts.path, selected, tk, cx));
        let round = tk.radius(RADIUS);
        let outline = selected.then(|| {
            let line = |width: f32, radius: f32, color: Hsla| {
                div()
                    .size_full()
                    .border(tk.px(width).max(px(1.)))
                    .rounded(tk.radius(radius))
                    .border_color(color)
            };
            line(OUTLINE, RADIUS, tk.c(|t| t.accent))
                .absolute()
                .top_0()
                .left_0()
                .child(line(OUTLINE_GAP, RADIUS - OUTLINE, tk.c(|t| t.background)))
        });
        let clipboard = &AppState::get(cx).clipboard;
        let cut = clipboard.is_cut(&texts.path);
        let on_clipboard = (cut || clipboard.is_copied(&texts.path)).then(|| {
            div()
                .absolute()
                .bottom(tk.px(8.))
                .right(tk.px(8.))
                .child(clipboard_badge(&texts.path, cut, tk))
        });
        Some(
            div()
                .absolute()
                .left(at.left())
                .top(at.top())
                .w(at.size.width)
                .h(at.size.height)
                .child(
                    self.row_shell(pos, &texts, selected, tk, cx)
                        .size_full()
                        .cursor_pointer()
                        .rounded(round)
                        .bg(tk.c(|t| t.hover.over(t.card)))
                        .child(ghost)
                        .when(hovered && !selected, |d| {
                            // For the tick to show on a bright photo.
                            let shade = linear_gradient(
                                180.,
                                linear_color_stop(black().opacity(0.35), 0.),
                                linear_color_stop(black().opacity(0.), 1.),
                            );
                            let shade = div().h(tk.px(46.)).rounded_t(round).bg(shade);
                            d.child(shade.absolute().top_0().left_0().w_full())
                        })
                        .children(outline)
                        .children(git_chip(&texts, selected, None, tk).map(|chip| {
                            div()
                                .absolute()
                                .top(tk.px(8.))
                                .right(tk.px(8.))
                                .px(tk.px(4.))
                                .rounded(tk.radius(4.))
                                .bg(tk.c(|t| t.card))
                                .child(chip)
                        }))
                        .when(texts.is_symlink, |d| {
                            d.child(
                                div()
                                    .absolute()
                                    .bottom(tk.px(8.))
                                    .left(tk.px(8.))
                                    .child(link_badge(&texts, tk)),
                            )
                        })
                        .children(on_clipboard)
                        .children(self.focus_mark(pos, &texts.path, selected, tk))
                        .children(tick),
                )
                .into_any_element(),
        )
    }

    /// The photo's thumbnail over a `width` by `height` box, or in its middle
    /// where the picture is smaller than that: a plain ground while it loads,
    /// and a glyph where there is no picture to make.
    fn photo_picture(
        &self,
        pos: usize,
        texts: &super::RowTexts,
        (width, height): (f32, f32),
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let photo = self.state.photo(pos);
        let drawn = (photo.as_ref()).map_or((width, height), |p| p.picture((width, height)));
        let longer = photo.map_or(0.0, |p| p.longer_side(drawn));
        let tile = self.state.tile_layout.tile.sharp_at(longer);
        let key = (thumbnails::wants_thumbnail(&texts.name, texts.is_dir))
            .then(|| self.thumb_key(pos, texts, tile))
            .flatten();
        let none = (key.as_ref())
            .is_none_or(|key| matches!(crate::ui::thumbnails::settled(key, cx), Some(None)));
        let round = tk.radius(RADIUS);
        let picture =
            key.and_then(|key| self.covering_thumbnail(key, &texts.name, drawn, round, tk, cx));
        div()
            .w(tk.px(width))
            .h(tk.px(height))
            .flex()
            .items_center()
            .justify_center()
            .map(|d| match picture {
                Some(picture) => d.child(picture),
                None if none => d.child(
                    Icon::new(IconName::GalleryVerticalEnd)
                        .with_size(tk.px(28.))
                        .text_color(tk.c(|t| t.text_tertiary)),
                ),
                None => d,
            })
            .into_any_element()
    }

    /// The round tick in its `ring`: filled when `on`, else empty.
    fn tick(&self, on: bool, ring: Hsla, tk: &Tokens) -> Div {
        div()
            .size(tk.px(TICK))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .border(px(1.5 * tk.scale))
            .border_color(ring)
            .when(on, |d| {
                d.bg(tk.c(|t| t.accent))
                    .text_color(tk.c(|t| t.text_on_accent))
                    .child(Icon::new(IconName::Check).with_size(tk.px(12.)))
            })
    }

    pub(super) fn photo_tick(
        &self,
        pos: usize,
        path: &str,
        selected: bool,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ring = white().opacity(0.95);
        let el = div()
            .id(SharedString::from(format!("photo-tick-{path}")))
            .test_support()
            .absolute()
            .top_0()
            .left_0()
            .size(tk.px(TICK_CORNER))
            .flex()
            .items_center()
            .justify_center()
            .child(
                self.tick(selected, ring, tk)
                    .when(!selected, |d| d.bg(black().opacity(0.25))),
            );
        let mods = ClickModifiers {
            toggle: true,
            range: false,
        };
        let path = path.to_string();
        Self::own_press(el, cx, move |this, cx| {
            this.drop_default(std::slice::from_ref(&path));
            (this.state).change_selection(|sel, rows| sel.click(rows, pos, mods));
            this.user_selected(&path, cx);
            cx.notify();
        })
        .into_any_element()
    }

    /// A day's name over its photos. A press selects them all, or none when
    /// they all are.
    fn day_heading(
        &self,
        index: usize,
        heading: &Heading,
        today: chrono::NaiveDate,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let label = SharedString::from(photo_rows::day_label(heading.day, today));
        let photos = heading.photos.clone();
        let all =
            (photos.clone()).all(|pos| self.state.selection.is_selected(&self.state.path_at(pos)));
        let pickable = !self.single_select();
        let ticked = pickable && (all || self.photos.hovered_day == Some(index));
        let ring = tk.c(|t| if all { t.accent } else { t.text_secondary });
        let place = div()
            .absolute()
            .left(tk.px(heading.rect.x))
            .top(tk.px(heading.rect.y))
            .w(tk.px(heading.rect.width))
            .h(tk.px(heading.rect.height))
            .flex();
        let name = div()
            .id(SharedString::from(format!("photo-day-{index}")))
            .test_support()
            .max_w_full()
            .h_full()
            .flex()
            .items_center()
            .gap(tk.px(8.))
            .overflow_hidden()
            .whitespace_nowrap()
            .text_size(tk.text_px(13.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(tk.c(|t| t.text_primary))
            .when(ticked, |d| d.child(self.tick(all, ring, tk)))
            .child(
                div()
                    .min_w_0()
                    .text_ellipsis()
                    .child(label.clone().test_text(label)),
            );
        if !pickable {
            return place.child(name).into_any_element();
        }
        let name = name
            .cursor_pointer()
            .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                let was = this.photos.hovered_day;
                if *over {
                    this.photos.hovered_day = Some(index);
                } else if was == Some(index) {
                    this.photos.hovered_day = None;
                }
                if was != this.photos.hovered_day {
                    cx.notify();
                }
            }));
        let name = Self::own_press(name, cx, move |this, cx| {
            this.toggle_photos(photos.clone());
            cx.notify();
        });
        place.child(name).into_any_element()
    }

    /// Before `picked` are ticked: the first entry, selected by nobody, is
    /// not one of the user's, unless it is what they tick.
    fn drop_default(&mut self, picked: &[String]) {
        let selection = &mut self.state.selection;
        if selection.is_default() && !picked.iter().any(|path| selection.is_selected(path)) {
            selection.clear();
        }
    }

    /// Selects the photos at `range` too, or drops them when all are.
    fn toggle_photos(&mut self, range: std::ops::Range<usize>) {
        let paths: Vec<String> = range.map(|pos| self.state.path_at(pos)).collect();
        self.drop_default(&paths);
        let selection = &mut self.state.selection;
        if !paths.iter().all(|path| selection.is_selected(path)) {
            return selection.add_paths(paths);
        }
        for path in paths {
            selection.toggle(path);
        }
    }

    /// "Sort Images by …" and "Group by Day": the view's own sort, which
    /// the folder remembers.
    pub(super) fn sort_photos(&mut self, key: SortKey, cx: &mut Context<Self>) {
        let (folder, pref) = self.state.click_photo_sort(key);
        AppState::update_store_soon(cx, |s| s.photo_sort_prefs.set(&folder, pref));
    }
}
