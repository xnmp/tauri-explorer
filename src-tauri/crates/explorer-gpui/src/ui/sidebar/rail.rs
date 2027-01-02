//! The narrow sidebar styles (#2446): an entry as an icon, alone or with a
//! small name under it, and the card beside the sidebar that lists what one
//! icon stands for (the recent folders, a bookmark folder) or names a folder.
//! The rows are the full style's (`sections`, `render_row`).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::base::TestTextExt as _;
use gpui_kit::*;

use super::{BookmarkDrag, Row, RowDrag, RowLook, Section};
use crate::domain::address_anchor::drive_letter;
use crate::domain::sidebar_mode::{initials, SidebarMode};
use crate::domain::theme::Rgba;
use crate::ui::app_state::AppState;
use crate::ui::icons::{artwork_image, glyph};
use crate::ui::mutations;
use crate::ui::pane::EntryDrag;
use crate::ui::theme::{hsla, Tokens};
use crate::ui::workspace::WorkspaceView;

/// How long a drag rests on a folder's icon before its card opens.
const DRAG_OPENS: Duration = Duration::from_millis(500);

/// What a card is of.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Card {
    /// A whole section: [`CARDED`].
    Section(&'static str),
    Folder(String),
    /// The name field of an outermost folder, new or renamed.
    Naming(String),
}

impl Card {
    /// The card whose icon this one stands beside.
    fn icon(&self) -> Card {
        match self {
            Card::Naming(name) => Card::Folder(name.clone()),
            card => card.clone(),
        }
    }
}

/// The sections that are one icon, each with its glyph.
const CARDED: [(&str, &str); 2] = [("Recent", "recent"), ("Layouts", "layout")];

/// The sidebar's one open card.
pub struct Cards {
    open: Option<Card>,
    focus: FocusHandle,
    /// Where the last frames drew the icons that have a card.
    icons: Rc<RefCell<HashMap<Card, Bounds<Pixels>>>>,
    /// The icon a drag rests on, and the wait before its card opens.
    resting: Option<(Card, Task<()>)>,
}

impl Cards {
    pub fn new(cx: &mut Context<WorkspaceView>) -> Self {
        Cards {
            open: None,
            focus: cx.focus_handle(),
            icons: Rc::default(),
            resting: None,
        }
    }

    pub fn close(&mut self) {
        self.open = None;
        self.resting = None;
    }

    pub(super) fn is_open(&self, card: &Card) -> bool {
        self.open.as_ref() == Some(card)
    }

    /// Records where `el`, the icon of `card`, is drawn.
    fn record<E: gpui_kit::base::ElementExt>(&self, el: E, card: Card) -> E {
        let icons = self.icons.clone();
        el.on_prepaint(move |bounds, _, _| {
            icons.borrow_mut().insert(card, bounds);
        })
    }
}

/// The narrow styles' rows: a bookmark folder is one icon, whatever is in it,
/// and so are the recent folders and the saved layouts.
pub(super) fn condensed(sections: Vec<Section>) -> Vec<Section> {
    let condense = |mut section: Section| {
        section.rows.retain(|row| row.depth == 0);
        if let Some((title, glyph)) = CARDED.iter().find(|(t, _)| *t == section.title) {
            section.rows.truncate(1);
            for row in &mut section.rows {
                row.label = title.to_string();
                row.path = String::new();
                row.glyph = glyph;
                row.removable = None;
                row.drag = RowDrag::None;
                row.layout = None;
            }
        }
        section
    };
    sections.into_iter().map(condense).collect()
}

/// The card a condensed row opens.
pub(super) fn card_of(section: &'static str, row: &Row) -> Option<Card> {
    match row.fold {
        Some(_) => Some(Card::Folder(row.label.clone())),
        None => (CARDED.iter().any(|(t, _)| *t == section)).then_some(Card::Section(section)),
    }
}

/// Whether `row`'s icon is no different from its neighbours'.
fn looks_alike(row: &Row) -> bool {
    let special = crate::domain::special_folders::special_folder_kind(&row.label).is_some();
    match row.glyph {
        "cloud" => true,
        "bookmark-folder" => !special,
        _ => row.fold.is_some(),
    }
}

/// `el`, the row's box, with what a narrow style shows in it.
pub(super) fn narrow_row<E>(
    el: E,
    icon: AnyElement,
    row: &Row,
    color: Rgba,
    look: RowLook,
    id: &str,
    tk: &Tokens,
) -> E
where
    E: Styled + ParentElement,
{
    let picture = match look.mode {
        SidebarMode::Icons if looks_alike(row) => monogram(row, color, tk),
        _ => icon,
    };
    // An icon that is not itself all there is to know.
    let badge = match row {
        Row { mount: Some(_), .. } => Some("not-mounted"),
        Row { fold: Some(_), .. } if look.mode == SidebarMode::Icons => Some("bookmark-group"),
        _ => None,
    };
    let letter = drive_badge(row, look.mode).map(|letter| {
        corner(id, tk)
            .px(tk.px(2.))
            .text_size(tk.text_px(8.))
            .line_height(tk.px(10.))
            .font_weight(FontWeight::BOLD)
            .text_color(tk.c(|t| t.text_secondary))
            .child(letter.clone().test_text(letter))
    });
    let picture = div()
        .relative()
        .flex_none()
        .size(tk.px(22.))
        .flex()
        .items_center()
        .justify_center()
        .child(picture)
        .children(badge.map(|name| {
            corner(id, tk).p(px(1.)).child(artwork_image(
                glyph(name, tk.t.text_secondary),
                f32::from(tk.px(9.)),
            ))
        }))
        .children(letter);
    let el = el
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .child(picture);
    if look.mode != SidebarMode::Names {
        return el.h(tk.px(look.height));
    }
    let name = SharedString::from(row.label.clone());
    el.h(tk.px(look.height + 12.)).gap(tk.px(2.)).child(
        div()
            .max_w_full()
            .px(tk.px(2.))
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .text_size(tk.text_px(10.))
            .line_height(tk.px(12.))
            .child(name.clone().test_text(name)),
    )
}

/// The badge at the bottom right of row `id`'s icon.
fn corner(id: &str, tk: &Tokens) -> impl Styled + ParentElement + IntoElement + use<> {
    div()
        .id(SharedString::from(format!("{id}-badge")))
        .test_support()
        .absolute()
        .right(-tk.px(5.))
        .bottom(-tk.px(4.))
        .rounded(tk.radius(3.))
        .bg(tk.c(|t| t.card.over(t.background)))
}

/// The letter of a Windows drive, whose icon is the same as the next one's
/// (#2597), unless the name under it is that letter.
fn drive_badge(row: &Row, mode: SidebarMode) -> Option<SharedString> {
    if !matches!(row.glyph, "drive" | "google-drive") {
        return None;
    }
    let letter = drive_letter(&row.path)?.to_ascii_uppercase();
    let named = mode == SidebarMode::Names && row.detail.is_none();
    (!named).then(|| letter.to_string().into())
}

/// Two initials on the entry's colour, where its icon would not tell it from
/// others.
fn monogram(row: &Row, color: Rgba, tk: &Tokens) -> AnyElement {
    let two = SharedString::from(initials(&row.label));
    div()
        .size(tk.px(22.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(tk.radius(5.))
        .bg(hsla(color.mix_transparent(22.0)))
        .text_size(tk.text_px(10.))
        .line_height(tk.px(12.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(tk.c(|t| t.text_primary))
        .child(two.clone().test_text(two))
        .into_any_element()
}

/// Makes `el`, the icon of `card`, know its place and open for a drag that
/// rests on it, to reach the folders inside.
pub(super) fn card_icon<E>(el: E, card: Card, cards: &Cards, cx: &mut Context<WorkspaceView>) -> E
where
    E: InteractiveElement + gpui_kit::base::ElementExt,
{
    let el = cards.record(el, card.clone());
    let Card::Folder(_) = card else {
        return el;
    };
    let (own, other) = (card.clone(), card.clone());
    el.on_drag_move::<BookmarkDrag>(cx.listener(
        move |ws, e: &DragMoveEvent<BookmarkDrag>, _, cx| {
            let takes = matches!(
                e.drag(cx).row,
                RowDrag::Bookmark | RowDrag::Recent | RowDrag::Folder
            );
            ws.rest_on_icon(&own, takes && e.bounds.contains(&e.event.position), cx);
        },
    ))
    .on_drag_move::<EntryDrag>(cx.listener(move |ws, e: &DragMoveEvent<EntryDrag>, _, cx| {
        let takes = e.drag(cx).folder;
        ws.rest_on_icon(&other, takes && e.bounds.contains(&e.event.position), cx);
    }))
    .on_drag_move::<ExternalPaths>(cx.listener(
        move |ws, e: &DragMoveEvent<ExternalPaths>, _, cx| {
            let over = e.bounds.contains(&e.event.position);
            let folders = over && {
                let paths = e.drag(cx).paths().to_vec();
                mutations::os_drag_kind(&paths, cx) == crate::domain::bookmark_drop::Source::Folders
            };
            ws.rest_on_icon(&card, folders, cx);
        },
    ))
}

impl WorkspaceView {
    /// The open card, if what it is of is still there.
    pub fn sidebar_card(&self, cx: &App) -> Option<Card> {
        if self.sidebar_mode(cx) == SidebarMode::Full {
            return None;
        }
        let card = self.sidebar_card.open.clone()?;
        let store = &AppState::get(cx).store;
        let shows = match &card {
            Card::Section("Layouts") => !store.workspaces.is_empty(),
            Card::Section(_) => true,
            Card::Folder(name) => store.bookmark_folders.iter().any(|f| f.name == *name),
            Card::Naming(_) => self.sidebar_rename.is_some(),
        };
        shows.then_some(card)
    }

    /// Opens `card`, in the place of any other.
    pub(super) fn open_card(&mut self, card: Card, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_card.resting = None;
        self.sidebar_card.open = Some(card);
        self.sidebar_card.focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn close_card(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focused = self.sidebar_card.focus.contains_focused(window, cx);
        self.sidebar_card.close();
        if focused {
            self.focus_active(window, cx);
        }
        cx.notify();
    }

    pub(super) fn toggle_card(&mut self, card: Card, window: &mut Window, cx: &mut Context<Self>) {
        match self.sidebar_card(cx).as_ref() == Some(&card) {
            true => self.close_card(window, cx),
            false => self.open_card(card, window, cx),
        }
    }

    /// Makes room for the name field of folder `name`, which a narrow sidebar
    /// has none for: a card of its own, or the card of the outermost folder it
    /// is in.
    pub(super) fn open_naming_card(&mut self, name: &str, cx: &App) {
        if self.sidebar_mode(cx) == SidebarMode::Full {
            return;
        }
        let store = &AppState::get(cx).store;
        let parent = |name: &str| {
            let mut folders = store.bookmark_folders.iter();
            folders.find(|f| f.name == name)?.parent.clone()
        };
        let mut outermost = name.to_string();
        while let Some(up) = parent(&outermost) {
            outermost = up;
        }
        self.sidebar_card.open = Some(match outermost == name {
            true => Card::Naming(outermost),
            false => Card::Folder(outermost),
        });
    }

    /// A drag is over the icon of `card`, or no longer is.
    fn rest_on_icon(&mut self, card: &Card, over: bool, cx: &mut Context<Self>) {
        let resting = self.sidebar_card.resting.as_ref().map(|(c, _)| c) == Some(card);
        if !over {
            if resting {
                self.sidebar_card.resting = None;
            }
            return;
        }
        if resting || self.sidebar_card.is_open(card) {
            return;
        }
        let (executor, open) = (cx.background_executor().clone(), card.clone());
        let wait = cx.spawn(async move |this, cx| {
            executor.timer(DRAG_OPENS).await;
            let opened = this.update(cx, |ws, cx| {
                // The drag keeps the keyboard where it was.
                if cx.has_active_drag() {
                    ws.sidebar_card.open = Some(open);
                    cx.notify();
                }
            });
            opened.ok();
        });
        self.sidebar_card.resting = Some((card.clone(), wait));
    }

    /// Where the open card stands beside its icon, once that is drawn.
    pub(super) fn card_place(&self, card: &Card, window: &Window) -> Option<Bounds<Pixels>> {
        let place = self.sidebar_card.icons.borrow().get(&card.icon()).copied();
        if place.is_none() {
            window.request_animation_frame();
        }
        place
    }
}

/// `rows` in the card of `title`, beside `icon`.
#[allow(clippy::too_many_arguments)]
pub(super) fn card(
    ws: &WorkspaceView,
    title: String,
    rows: Vec<AnyElement>,
    icon: Bounds<Pixels>,
    menu: &Entity<crate::ui::menus::MenuHost>,
    tk: &Tokens,
    window: &mut Window,
    cx: &mut Context<WorkspaceView>,
) -> AnyElement {
    let viewport = window.viewport_size();
    let menu = menu.clone();
    let empty = rows.is_empty();
    let title = SharedString::from(title);
    let list = div()
        .id("sidebar-card-list")
        .test_support()
        .flex()
        .flex_col()
        .gap(px(1.))
        .min_h_0()
        .p(tk.px(4.))
        .overflow_y_scroll()
        .children(rows)
        .children(empty.then(|| {
            div()
                .px(tk.px(8.))
                .pb(tk.px(6.))
                .text_size(tk.text_px(12.))
                .text_color(tk.c(|t| t.text_tertiary))
                .child("Empty".test_text("Empty"))
        }));
    let card = div()
        .id("sidebar-card")
        .test_support()
        .aria_label(title.clone())
        .track_focus(&ws.sidebar_card.focus)
        .occlude()
        .w(tk.px(240.).min(viewport.width - px(16.)))
        .max_h(viewport.height - px(16.))
        .flex()
        .flex_col()
        .overflow_hidden()
        .rounded(tk.radius(8.))
        .bg(tk.c(|t| t.background))
        .border_1()
        .border_color(tk.c(|t| t.surface_stroke.over(t.background)))
        .shadow(crate::ui::menus::flyout_shadow(tk))
        .on_key_down(cx.listener(|ws, e: &KeyDownEvent, window, cx| {
            if e.keystroke.key == "escape" {
                cx.stop_propagation();
                ws.close_card(window, cx);
            }
        }))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down_out(crate::ui::modal::outside_press(cx.listener(
            move |ws, e: &MouseDownEvent, window, cx| {
                // Its icon closes it itself, and a menu over it is its own.
                if !icon.contains(&e.position) && menu.read(cx).menu().is_none() {
                    ws.close_card(window, cx);
                }
            },
        )))
        // A drag dropped anywhere past the card is done with it.
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(|ws, _, window, cx| {
                if cx.has_active_drag() {
                    ws.close_card(window, cx);
                }
            }),
        )
        .child(
            div()
                .flex_none()
                .px(tk.px(12.))
                .pt(tk.px(9.))
                .pb(tk.px(3.))
                .text_size(tk.text_px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(tk.c(|t| t.text_secondary))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(title.clone().test_text(title)),
        )
        .child(list);
    deferred(
        anchored()
            .position(point(icon.right() + tk.px(6.), icon.top()))
            .snap_to_window_with_margin(px(8.))
            .child(card),
    )
    .with_priority(1)
    .into_any_element()
}
