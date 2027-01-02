//! A folder in a Miller column: what it draws, and what a click, a drag or a
//! right click on it does.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::miller_tree::INDENT;
use super::{EntryDrag, PaneEvent, PaneView};
use crate::domain::miller::{self, ColumnEntry};
use crate::domain::wire::native;
use crate::ui::app_state::AppState;
use crate::ui::icons::{entry_icon, open_folder_icon};
use crate::ui::keyed;
use crate::ui::theme::Tokens;

/// Where a folder is drawn.
pub(super) enum Place {
    /// In a plain column, which goes on to the right.
    Column,
    /// `depth` levels into the tree.
    Tree {
        depth: usize,
        open: bool,
        /// The pane is in a folder this closed one hides.
        holds_current: bool,
    },
}

impl PaneView {
    pub(super) fn render_miller_entry(
        &self,
        entry: ColumnEntry,
        active: bool,
        place: Place,
        tk: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // The layout's solid bar (Terminal), or an accent wash.
        let wash = tk.c(|t| t.accent.mix_transparent(14.0));
        let bar = self
            .layout
            .as_ref()
            .filter(|lt| lt.cutout.is_none())
            .and_then(|lt| lt.row_style.other_selected.fg)
            .filter(|_| active)
            .map(|ink| (tk.c(|t| t.accent), tk.on_accent(ink)));
        let tk = &bar.map_or(*tk, |(_, on)| on);
        let fill = bar.map_or(wash, |(fill, _)| fill);
        let radius = tk.px(if bar.is_some() { 0. } else { 8. });
        // Ghosted as in the file list: hidden, known empty, or cut.
        let look = super::Ghost::of(
            miller::is_hidden(&entry.name),
            self.miller
                .listings
                .is_empty(&entry.path, self.state.show_hidden())
                == Some(true),
            AppState::get(cx).clipboard.is_cut(&entry.path),
        );
        let hover = tk.c(|t| t.hover);
        let ghost = entry.name.clone();
        // `.col-icon`: the folder glyph, 16px (drawn below as the column
        // draws it).
        let picture = super::drag_ghost::GhostPicture {
            name: entry.name.clone(),
            is_dir: true,
            is_git: false,
            is_symlink: false,
            box_size: 16.,
            glyph: 16.,
            thumb: None,
            folder: None,
        };
        let target = entry.path.clone();
        // `:focus-visible`'s 2px focus-stroke outline, 2px inset.
        let ring = self.miller_ring.as_deref() == Some(entry.path.as_str());
        let row = div()
            .id(SharedString::from(format!("miller-entry-{}", entry.path)))
            .test_support()
            .relative()
            .children(ring.then(|| {
                div()
                    .id("miller-focus-ring")
                    .test_support()
                    .absolute()
                    .inset_0()
                    .rounded(tk.radius(8.))
                    .border(tk.px(2.))
                    .border_color(tk.c(|t| t.focus_stroke))
            }))
            .flex()
            .flex_none()
            .items_center()
            .gap(tk.px(8.))
            .w_full()
            .px(tk.px(8.))
            .when_some(
                match place {
                    Place::Tree { depth, .. } => Some(depth),
                    Place::Column => None,
                },
                |d, depth| d.pl(tk.px(8. + depth as f32 * INDENT)),
            )
            .py(tk.px(4.))
            .border_1()
            .border_color(match place {
                Place::Tree {
                    holds_current: true,
                    ..
                } => tk.c(|t| t.accent.mix_transparent(60.0)),
                _ => transparent_black(),
            })
            .rounded(radius)
            .text_size(tk.text_px(13.))
            // `.col-entry` is a `<button>`.
            .letter_spacing(crate::ui::theme::FORM_CONTROL_TRACKING)
            .line_height(relative(1.2))
            .text_color(tk.c(|t| t.text_primary))
            .cursor_pointer()
            .map(|d| {
                if active {
                    d.bg(fill).font_weight(FontWeight::MEDIUM)
                } else {
                    d.hover(move |s| s.bg(hover))
                }
            })
            .child(
                super::ghost_icon(&entry.path, look, active)
                    .test_support()
                    .flex_none()
                    .size(tk.px(16.))
                    .flex()
                    .items_center()
                    .child(match place {
                        Place::Tree { open: true, .. } => open_folder_icon(
                            tk,
                            &entry.name,
                            entry.is_git_repo,
                            entry.is_symlink,
                            16.,
                            cx,
                        ),
                        _ => entry_icon(
                            tk,
                            &entry.name,
                            true,
                            entry.is_git_repo,
                            entry.is_symlink,
                            16.,
                            cx,
                        ),
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .when(look.quiet_name, |d| {
                        d.text_color(tk.c(|t| t.text_secondary))
                    })
                    .child(super::distinct_text::name(&entry.name, entry.diff_at)),
            )
            // `.col-chevron`: the WebView's thin 7px chevron, tertiary at
            // half strength, the accent at full on the path.
            .children(matches!(place, Place::Column).then(|| {
                div()
                    .id(SharedString::from(format!("miller-chevron-{}", entry.path)))
                    .test_support()
                    .flex_none()
                    .opacity(if active { 1.0 } else { 0.5 })
                    .child(crate::ui::icons::artwork_image(
                        crate::ui::icons::glyph(
                            "miller-chevron",
                            if active {
                                tk.t.accent
                            } else {
                                tk.t.text_tertiary
                            },
                        ),
                        f32::from(tk.px(7.)),
                    ))
            }))
            // `handleContextMenu`: the folder alone is selected (unless it
            // already is) and the pane's file menu opens on it.
            .on_mouse_down(
                MouseButton::Right,
                cx.listener({
                    let target = target.clone();
                    move |this, e: &MouseDownEvent, w, cx| {
                        cx.stop_propagation();
                        this.focus.focus(w, cx);
                        cx.emit(PaneEvent::Activated);
                        this.state.select_context_folder(&target);
                        let root = this.state.miller_tree.then(|| target.clone());
                        this.open_file_menu_on(e.position, false, root, w, cx);
                        w.prevent_default();
                    }
                }),
            )
            .on_drag(
                EntryDrag::new(
                    true,
                    self.client,
                    super::DragSource {
                        pane: cx.entity_id(),
                        miller: true,
                    },
                ),
                {
                    let (ghost, picture) = (ghost.clone(), picture.clone());
                    let dragged = native(&entry.path);
                    move |d: &EntryDrag, pointer, _, cx| {
                        d.begin(vec![dragged.clone()], cx);
                        let picture = Some(picture.clone());
                        cx.new(|_| {
                            super::drag_ghost::DragGhost::new(
                                d.paths().len(),
                                &ghost,
                                picture,
                                pointer,
                            )
                        })
                    }
                },
            )
            .external_drag_payload::<EntryDrag>(move |d, w, cx| {
                let viewer = d.source.pane;
                let payload =
                    super::drag_ghost::os_payload(d.paths(), &ghost, Some(&picture), viewer, w, cx);
                Some(payload)
            });
        if let Place::Tree { .. } = place {
            // A double click's second press is no second click.
            let row = row.on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                if e.click_count() < 2 {
                    this.press_miller_row(&target, cx);
                }
            }));
            return self.drop_into(row, entry.path, cx).into_any_element();
        }
        let focus = self.miller.entry_focus(&entry.path, cx);
        // Pressed, it goes into its folder. The pane's Enter (Open) and
        // Space (Preview) leave a keyed control its keys.
        let press = keyed::press(cx, move |this, _, cx| this.navigate(&target, cx));
        let stop = keyed::Stop {
            id: format!("miller-entry-{}-{}", self.id, entry.path).into(),
            radius: tk.px(8.),
            keys: keyed::Keys::Button,
            click: true,
        };
        let unringed = super::unringed(tk);
        let row = keyed::control_on(row, Some(&focus), stop, press, &unringed, window, cx);
        self.drop_into(row, entry.path, cx).into_any_element()
    }
}
