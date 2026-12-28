//! Shared modal chrome, overlay dialog framing, and confirmation dialog stack.
//!
//! Three parts:
//! - [`backdrop`], [`card`], [`inset_card`], [`paint`], and [`DialogFrame`]:
//!   two unified card styles ([`Card::Modal`] translucent acrylic vs.
//!   [`Card::Panel`] solid surface) and a reusable dialog shell for overlay
//!   dialogs.
//! - [`open`] / [`open_for`] / [`open_queued`] / [`close`]: data-driven
//!   confirmation dialogs kept on a per-window stack above every surface,
//!   with tab-scoped ownership and a FIFO queue for conflict prompts.

use std::cell::Cell;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

use gpui_kit::base::TestTextExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::dialog::Span;
use crate::domain::theme::{Rgba, ThemeTokens};
use crate::ui::bevel;
use crate::ui::button::{self, Family as Buttons};
use crate::ui::layout::FrameText;
use crate::ui::theme::{hsla, modal_backdrop, Tokens};

pub(crate) const RADIUS_SM: f32 = 8.;
pub(crate) const RADIUS_LG: f32 = 16.;

/// Dialog card preset. All variants map onto two native visual styles:
/// translucent acrylic (`Modal`, `Delete`) and solid panel (everything else).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Card {
    Modal,
    ModalSolid,
    Delete,
    Conflict,
    ScmConfirm,
    Settings,
    Progress,
    Workspace,
    Panel,
}

/// Resolved paint for a [`Card`].
pub struct Chrome {
    pub fill: Hsla,
    pub stroke: Hsla,
    pub radius: f32,
    pub shadow: Vec<BoxShadow>,
}

fn theme_shadow(tk: &Tokens) -> Vec<BoxShadow> {
    tk.t.shadow_dialog
        .layers()
        .filter(|l| !l.inset)
        .map(|l| BoxShadow {
            color: hsla(l.color),
            offset: point(tk.px(l.x as f32), tk.px(l.y as f32)),
            blur_radius: tk.px(l.blur as f32),
            spread_radius: tk.px(l.spread as f32),
            inset: false,
        })
        .collect()
}

impl Card {
    const fn is_acrylic(self) -> bool {
        matches!(self, Card::Modal | Card::Delete)
    }

    fn fill_rgba(self, t: &ThemeTokens) -> Rgba {
        if self.is_acrylic() {
            t.acrylic.over(t.background)
        } else {
            t.background
        }
    }

    /// Fill, stroke, radius, and shadow for this card under the active theme.
    pub fn chrome(self, tk: &Tokens) -> Chrome {
        if let Some(b) = &tk.bevel {
            return Chrome {
                fill: hsla(b.face),
                stroke: transparent_black(),
                radius: 0.,
                shadow: bevel::edge(bevel::Edge::Raised, b, tk),
            };
        }
        let t = &tk.t;
        let fill = self.fill_rgba(t);
        let stroke = if self.is_acrylic() {
            t.surface_stroke_flyout.over(fill)
        } else {
            t.surface_stroke.over(fill)
        };
        Chrome {
            fill: hsla(fill),
            stroke: hsla(stroke),
            radius: RADIUS_LG,
            shadow: theme_shadow(tk),
        }
    }
}

/// Blurs window content beneath a modal overlay (`backdrop-filter: blur(4px)`).
pub(crate) fn backdrop_blur(tk: &Tokens) -> impl IntoElement {
    let sigma = px(4. * tk.scale);
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| window.paint_backdrop_blur(bounds, sigma, Corners::default()),
    )
    .absolute()
    .inset_0()
}

/// Full-window dimmed backdrop that calls `close` on pointer clicks outside
/// the occluding dialog card.
pub(crate) fn backdrop<V: 'static>(
    id: impl Into<ElementId>,
    cx: &mut Context<V>,
    close: impl Fn(&mut V, &mut Context<V>) + 'static,
) -> Stateful<Div> {
    let tk = Tokens::get(cx);
    div()
        .id(id)
        .size_full()
        .flex()
        .justify_center()
        .items_center()
        .bg(modal_backdrop(tk.t.dark))
        .occlude()
        .child(backdrop_blur(&tk))
        .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
            if !e.is_keyboard() {
                close(this, cx)
            }
        }))
}

/// Applies [`Card`] radius, fill, 1px stroke, and shadow to `el`.
pub(crate) fn paint<E: Styled>(el: E, look: Card, tk: &Tokens) -> E {
    let chrome = look.chrome(tk);
    el.rounded(tk.radius(chrome.radius))
        .bg(chrome.fill)
        .border(tk.bevel.map_or(px(1.), |_| tk.px(bevel::EDGE)))
        .border_color(chrome.stroke)
        .shadow(chrome.shadow)
}

/// Overlay dialog card, `width` wide (capped at 90% × 85% of the window).
pub(crate) fn card(id: impl Into<ElementId>, width: f32, look: Card, tk: &Tokens) -> Stateful<Div> {
    paint(
        div()
            .id(id)
            .w(tk.px(width))
            .max_w(relative(0.9))
            .max_h(relative(0.85))
            .flex()
            .flex_col(),
        look,
        tk,
    )
    .overflow_hidden()
    .occlude()
    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

/// Overlay dialog card inset 16px from the window edges on every side.
pub(crate) fn inset_card(
    id: impl Into<ElementId>,
    width: f32,
    look: Card,
    tk: &Tokens,
    window: &Window,
) -> Stateful<Div> {
    let viewport = window.viewport_size();
    let cap = |len: Pixels| (len - px(32.)).max(px(0.));
    card(id, width, look, tk)
        .max_w(cap(viewport.width))
        .max_h(cap(viewport.height))
}

/// Guards an `on_mouse_down_out` handler so clicks on a covering confirmation
/// modal do not dismiss underlying menus or dropdowns.
pub(crate) fn outside_press(
    listener: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
    move |e, window, cx| {
        if !is_open(window, cx) {
            listener(e, window, cx)
        }
    }
}

// ---------------------------------------------------------------------
// Reusable overlay dialog frame
// ---------------------------------------------------------------------

/// Builder for standard overlay dialogs: dimmed backdrop, card chrome,
/// optional header (title, subtitle, extra actions, close button), body, and
/// optional footer.
pub struct DialogFrame {
    id: &'static str,
    width: f32,
    card: Card,
    title: Option<SharedString>,
    subtitle: Option<SharedString>,
    show_close: bool,
    max_height: Option<f32>,
    inset: bool,
    focus: Option<FocusHandle>,
    scrollable_body: bool,
    animate: bool,
    header_extra: Vec<AnyElement>,
    body: Vec<AnyElement>,
    footer: Option<AnyElement>,
}

impl DialogFrame {
    pub fn new(id: &'static str, width: f32) -> Self {
        DialogFrame {
            id,
            width,
            card: Card::Panel,
            title: None,
            subtitle: None,
            show_close: true,
            max_height: None,
            inset: false,
            focus: None,
            scrollable_body: true,
            animate: true,
            header_extra: Vec::new(),
            body: Vec::new(),
            footer: None,
        }
    }

    pub fn card(mut self, card: Card) -> Self {
        self.card = card;
        self
    }

    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn subtitle(mut self, subtitle: impl Into<SharedString>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    pub fn close_button(mut self, show: bool) -> Self {
        self.show_close = show;
        self
    }

    pub fn max_height(mut self, max_height: f32) -> Self {
        self.max_height = Some(max_height);
        self
    }

    pub fn inset(mut self, inset: bool) -> Self {
        self.inset = inset;
        self
    }

    pub fn focus(mut self, focus: FocusHandle) -> Self {
        self.focus = Some(focus);
        self
    }

    pub fn scrollable_body(mut self, scrollable: bool) -> Self {
        self.scrollable_body = scrollable;
        self
    }

    pub fn animate(mut self, animate: bool) -> Self {
        self.animate = animate;
        self
    }

    pub fn header_extra(mut self, el: impl IntoElement) -> Self {
        self.header_extra.push(el.into_any_element());
        self
    }

    pub fn body(mut self, el: impl IntoElement) -> Self {
        self.body.push(el.into_any_element());
        self
    }

    pub fn body_children(mut self, els: impl IntoIterator<Item = impl IntoElement>) -> Self {
        self.body
            .extend(els.into_iter().map(IntoElement::into_any_element));
        self
    }

    pub fn footer(mut self, el: impl IntoElement) -> Self {
        self.footer = Some(el.into_any_element());
        self
    }

    /// Builds the overlay backdrop and dialog card.
    pub fn build<V: 'static>(
        self,
        window: &Window,
        cx: &mut Context<V>,
        on_close: impl Fn(&mut V, &mut Context<V>) + 'static,
    ) -> Stateful<Div> {
        self.build_with(window, cx, on_close, |card, _| card)
    }

    /// Builds the overlay backdrop and dialog card, allowing `configure_card`
    /// to attach key handlers, actions, or extra styling to the card element.
    pub fn build_with<V: 'static>(
        self,
        window: &Window,
        cx: &mut Context<V>,
        on_close: impl Fn(&mut V, &mut Context<V>) + 'static,
        configure_card: impl FnOnce(Stateful<Div>, &mut Context<V>) -> Stateful<Div>,
    ) -> Stateful<Div> {
        let tk = Tokens::get(cx);
        let on_close = Rc::new(on_close);
        let close_backdrop = on_close.clone();

        let mut el = if self.inset {
            inset_card(self.id, self.width, self.card, &tk, window)
        } else {
            card(self.id, self.width, self.card, &tk)
        }
        .when_some(self.max_height, |d, h| d.max_h(tk.px(h)))
        .when_some(self.focus, |d, f| d.track_focus(&f));

        if let Some(title) = self.title {
            let hover = tk.c(|t| t.hover);
            let primary = tk.c(|t| t.text_primary);
            let close_btn = self.show_close.then(|| {
                let close = on_close.clone();
                div()
                    .id(SharedString::from(format!("{}-close", self.id)))
                    .test_support()
                    .px(tk.px(8.))
                    .py(tk.px(4.))
                    .rounded(tk.radius(RADIUS_SM))
                    .text_size(tk.text_px(18.))
                    .line_height(relative(1.0))
                    .text_color(tk.c(|t| t.text_tertiary))
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover).text_color(primary))
                    .on_click(cx.listener(move |this, _, _, cx| close(this, cx)))
                    .child("\u{d7}".test_text("\u{d7}"))
            });
            let title_text = title.to_string();
            // A dialog in a layout with title bars has one too.
            let sunk = tk.bevel;
            let ink = sunk.map(|b| hsla(b.caption_ink));
            let close_btn = close_btn.map(|btn| match &sunk {
                Some(b) => bevel::caption_button(btn, b, &tk),
                None => btn,
            });
            el = el.child(
                div()
                    .id(SharedString::from(format!("{}-header", self.id)))
                    .test_support()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(tk.px(12.))
                    .px(tk.px(20.))
                    .py(tk.px(14.))
                    .border_b_1()
                    .border_color(tk.c(|t| t.divider))
                    .map(|d| bevel::header(d, &tk))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(tk.px(2.))
                            .child(
                                div()
                                    .id(SharedString::from(format!("{}-title", self.id)))
                                    .test_support()
                                    .text_size(tk.text_px(if sunk.is_some() { 13. } else { 16. }))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(ink.unwrap_or(primary))
                                    .child(title.test_text(title_text)),
                            )
                            .children(self.subtitle.map(|sub| {
                                let sub_text = sub.to_string();
                                div()
                                    .text_size(tk.text_px(12.))
                                    .text_color(ink.unwrap_or(tk.c(|t| t.text_secondary)))
                                    .child(sub.test_text(sub_text))
                            })),
                    )
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(tk.px(8.))
                            .children(self.header_extra)
                            .children(close_btn),
                    ),
            );
        }

        if !self.body.is_empty() {
            let mut body = div()
                .id(SharedString::from(format!("{}-body", self.id)))
                .test_support()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col();
            if self.scrollable_body {
                body = body
                    .overflow_y_scroll()
                    .px(tk.px(20.))
                    .py(tk.px(16.))
                    .gap(tk.px(12.));
            }
            el = el.child(body.children(self.body));
        }

        if let Some(footer) = self.footer {
            el = el.child(
                div()
                    .id(SharedString::from(format!("{}-footer", self.id)))
                    .test_support()
                    .flex_none()
                    .px(tk.px(20.))
                    .py(tk.px(12.))
                    .border_t_1()
                    .border_color(tk.c(|t| t.divider))
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(tk.px(8.))
                    .child(footer),
            );
        }

        let card_el = configure_card(el, cx).test_support();
        let child = if self.animate {
            crate::ui::motion::reveal(
                card_el,
                SharedString::from(format!("{}-reveal", self.id)),
                tk.px(1.),
                crate::ui::motion::MODAL_CARD_IN,
            )
        } else {
            card_el.into_any_element()
        };
        backdrop(
            SharedString::from(format!("{}-backdrop", self.id)),
            cx,
            move |this, cx| close_backdrop(this, cx),
        )
        .child(child)
    }
}

// ---------------------------------------------------------------------
// Confirmations
// ---------------------------------------------------------------------

/// Run when a button is pressed or the dialog is dismissed.
pub type Callback = Rc<dyn Fn(&mut Window, &mut App)>;

/// Header icon for a confirmation dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    None,
    Critical,
    Caution,
}

/// A body block in a confirmation dialog.
#[derive(Clone)]
pub enum Block {
    Message(Vec<Span>),
    Note(String),
    Entries {
        names: Vec<String>,
        more: usize,
    },
    Facts(Vec<(String, Vec<String>)>),
    /// A checkbox the buttons' callbacks read.
    Check {
        id: &'static str,
        text: String,
        on: Rc<Cell<bool>>,
    },
}

pub use crate::ui::button::Kind;
pub(crate) use crate::ui::button::Size as ButtonSize;

/// A confirmation dialog action button.
#[derive(Clone)]
pub struct Action {
    pub id: &'static str,
    pub label: String,
    pub kind: Kind,
    pub run: Option<Callback>,
}

impl Action {
    pub fn new(
        id: &'static str,
        label: impl Into<String>,
        kind: Kind,
        run: Option<Callback>,
    ) -> Self {
        Action {
            id,
            label: label.into(),
            kind,
            run,
        }
    }
}

/// Data specification for a confirmation dialog.
#[derive(Clone)]
pub struct Dialog {
    pub id: &'static str,
    pub card: Card,
    pub icon: Icon,
    pub title: String,
    pub body: Vec<Block>,
    pub actions: Vec<Action>,
    pub initial: Option<usize>,
    pub enter: Option<usize>,
    pub backdrop_closes: bool,
    pub on_dismiss: Option<Callback>,
}

impl Dialog {
    fn checks(&self) -> impl Iterator<Item = &Rc<Cell<bool>>> {
        self.body.iter().filter_map(|block| match block {
            Block::Check { on, .. } => Some(on),
            _ => None,
        })
    }

    fn action(&self, i: usize) -> Option<&Action> {
        self.actions.get(i)
    }
}

/// Clamped `(min_w, max_w)` for a confirmation card in `avail` design px.
fn confirm_widths(avail: f32, centred: bool) -> (f32, f32) {
    let avail = avail.max(0.);
    let max_w: f32 = if centred { 420. } else { 480. };
    (360_f32.min(avail), max_w.min(avail))
}

/// One open confirmation dialog.
pub struct ModalView {
    id: ModalId,
    spec: Dialog,
    focus: FocusHandle,
    buttons: Vec<FocusHandle>,
    /// One for each [`Block::Check`].
    checks: Vec<FocusHandle>,
    _reclaim: Vec<Subscription>,
}

/// Identifier of an open confirmation for [`close`].
pub type ModalId = u64;

struct Entry {
    id: ModalId,
    view: Entity<ModalView>,
    previous: Option<WeakFocusHandle>,
    queued: bool,
    owner: Option<AnyWeakEntity>,
}

#[derive(Default)]
struct Stack {
    shown: Vec<Entry>,
    waiting: VecDeque<(ModalId, Entity<ModalView>)>,
    visible: Option<Vec<EntityId>>,
}

impl Stack {
    fn shows(&self, e: &Entry) -> bool {
        e.owner.as_ref().is_none_or(|o| self.shows_owner(o))
    }

    fn shows_owner(&self, owner: &AnyWeakEntity) -> bool {
        owner.upgrade().is_some()
            && self
                .visible
                .as_ref()
                .is_none_or(|v| v.contains(&owner.entity_id()))
    }

    fn top(&self) -> Option<&Entry> {
        self.shown.iter().rev().find(|e| self.shows(e))
    }
}

#[derive(Default)]
struct Stacks {
    next: ModalId,
    by_window: HashMap<u64, Stack>,
    default_focus: HashMap<u64, Callback>,
}

impl Global for Stacks {}

fn client(window: &Window) -> u64 {
    window.window_handle().window_id().as_u64()
}

/// Sets the fallback focus callback when a closed modal's opener is gone.
pub fn set_default_focus(window: &Window, focus: Callback, cx: &mut App) {
    cx.default_global::<Stacks>()
        .default_focus
        .insert(client(window), focus);
}

fn new_view(spec: Dialog, window: &mut Window, cx: &mut App) -> (ModalId, Entity<ModalView>) {
    let stacks = cx.default_global::<Stacks>();
    stacks.next += 1;
    let id = stacks.next;
    let view = cx.new(|cx| ModalView {
        id,
        buttons: spec
            .actions
            .iter()
            .map(|_| cx.focus_handle().tab_stop(true))
            .collect(),
        checks: spec
            .checks()
            .map(|_| cx.focus_handle().tab_stop(true))
            .collect(),
        focus: cx.focus_handle(),
        spec,
        _reclaim: Vec::new(),
    });
    view.update(cx, |v, cx| {
        let focus = v.focus.clone();
        v._reclaim = vec![
            cx.on_focus_out(&focus, window, |this, e, window, cx| {
                let target = e
                    .blurred
                    .upgrade()
                    .filter(|h| this.handles().contains(h))
                    .unwrap_or_else(|| this.initial_target());
                this.reclaim(target, window, cx);
            }),
            cx.observe_window_activation(window, |this, window, cx| {
                if window.is_window_active() {
                    let target = this.initial_target();
                    this.reclaim(target, window, cx);
                }
            }),
        ];
    });
    (id, view)
}

/// Opens `spec` on top of `window` and focuses it.
pub fn open(spec: Dialog, window: &mut Window, cx: &mut App) -> ModalId {
    let (id, view) = new_view(spec, window, cx);
    show(id, view, false, None, window, cx);
    id
}

/// Opens `spec` scoped to pane `owner` (shown only while that pane's tab is visible).
pub fn open_for(owner: AnyWeakEntity, spec: Dialog, window: &mut Window, cx: &mut App) -> ModalId {
    let (id, view) = new_view(spec, window, cx);
    show(id, view, false, Some(owner), window, cx);
    id
}

/// Updates the visible pane set for `window`, focusing any newly exposed modal.
pub fn show_owners(visible: Vec<EntityId>, window: &mut Window, cx: &mut App) {
    let stack = cx
        .default_global::<Stacks>()
        .by_window
        .entry(client(window))
        .or_default();
    let before = stack.top().map(|e| e.id);
    stack.visible = Some(visible);
    stack
        .shown
        .retain(|e| e.owner.as_ref().is_none_or(|o| o.upgrade().is_some()));
    if let Some(view) = stack
        .top()
        .filter(|e| Some(e.id) != before)
        .map(|e| e.view.clone())
    {
        let target = view.read(cx).initial_target();
        window.focus(&target, cx);
    }
}

/// Whether `owner` is alive and currently shown in `window`.
pub fn owner_shown(owner: &AnyWeakEntity, window: &Window, cx: &App) -> bool {
    cx.try_global::<Stacks>()
        .and_then(|s| s.by_window.get(&client(window)))
        .map_or(owner.upgrade().is_some(), |s| s.shows_owner(owner))
}

/// Opens a FIFO-queued confirmation (conflict prompts wait their turn in order).
pub fn open_queued(spec: Dialog, window: &mut Window, cx: &mut App) -> ModalId {
    let (id, view) = new_view(spec, window, cx);
    let stack = cx
        .default_global::<Stacks>()
        .by_window
        .entry(client(window))
        .or_default();
    if stack.shown.iter().any(|e| e.queued) {
        stack.waiting.push_back((id, view));
    } else {
        show(id, view, true, None, window, cx);
    }
    id
}

fn show(
    id: ModalId,
    view: Entity<ModalView>,
    queued: bool,
    owner: Option<AnyWeakEntity>,
    window: &mut Window,
    cx: &mut App,
) {
    let previous = window.focused(cx).map(|h| h.downgrade());
    let target = view.read(cx).initial_target();
    let stack = cx
        .default_global::<Stacks>()
        .by_window
        .entry(client(window))
        .or_default();
    stack.shown.push(Entry {
        id,
        view,
        previous,
        queued,
        owner,
    });
    if stack.top().is_some_and(|e| e.id == id) {
        window.focus(&target, cx);
    }
    window.refresh();
}

/// Closes confirmation `id` if open or queued, restoring focus and advancing
/// any queued conflict prompt.
pub fn close(id: ModalId, window: &mut Window, cx: &mut App) {
    if !cx.has_global::<Stacks>() {
        return;
    }
    let cid = client(window);
    let Some(stack) = cx.global_mut::<Stacks>().by_window.get_mut(&cid) else {
        return;
    };
    if let Some(i) = stack.waiting.iter().position(|(w, _)| *w == id) {
        stack.waiting.remove(i);
        return;
    }
    let Some(pos) = stack.shown.iter().position(|e| e.id == id) else {
        return;
    };
    let top = stack.top().is_some_and(|e| e.id == id);
    let removed = stack.shown.remove(pos);
    let next = removed.queued.then(|| stack.waiting.pop_front()).flatten();

    let target = if let Some((next_id, view)) = next {
        let target = top.then(|| view.read(cx).initial_target());
        if let Some(stack) = cx.global_mut::<Stacks>().by_window.get_mut(&cid) {
            stack.shown.insert(
                pos,
                Entry {
                    id: next_id,
                    view,
                    previous: removed.previous,
                    queued: true,
                    owner: None,
                },
            );
        }
        target
    } else if top {
        removed
            .previous
            .and_then(|h| h.upgrade())
            .or_else(|| self::top(cid, cx).map(|v| v.read(cx).initial_target()))
    } else {
        let owned = removed.view.read(cx).handles();
        if let Some(stack) = cx.global_mut::<Stacks>().by_window.get_mut(&cid) {
            for above in &mut stack.shown[pos..] {
                if above
                    .previous
                    .as_ref()
                    .is_some_and(|p| owned.iter().any(|h| p == h))
                {
                    above.previous = removed.previous.clone();
                }
            }
        }
        None
    };

    match target {
        Some(target) => window.focus(&target, cx),
        None if top => {
            if let Some(fallback) = cx
                .try_global::<Stacks>()
                .and_then(|s| s.default_focus.get(&cid))
                .cloned()
            {
                window.defer(cx, move |window, cx| fallback(window, cx));
            }
        }
        None => {}
    }
    window.refresh();
}

/// Whether a confirmation is open over `window`.
pub fn is_open(window: &Window, cx: &App) -> bool {
    is_open_in(client(window), cx)
}

/// Whether a confirmation is open over window session `client`.
pub fn is_open_in(client: u64, cx: &App) -> bool {
    top(client, cx).is_some()
}

/// The topmost visible confirmation for window session `client`.
pub fn top(client: u64, cx: &App) -> Option<Entity<ModalView>> {
    cx.try_global::<Stacks>()
        .and_then(|s| s.by_window.get(&client))
        .and_then(|s| s.top())
        .map(|e| e.view.clone())
}

/// Drops all confirmations and default focus hooks for a closed window.
pub fn retire(client: u64, cx: &mut App) {
    if cx.has_global::<Stacks>() {
        let stacks = cx.global_mut::<Stacks>();
        stacks.by_window.remove(&client);
        stacks.default_focus.remove(&client);
    }
}

impl ModalView {
    fn initial_target(&self) -> FocusHandle {
        self.spec
            .initial
            .and_then(|i| self.buttons.get(i))
            .unwrap_or(&self.focus)
            .clone()
    }

    fn handles(&self) -> Vec<FocusHandle> {
        std::iter::once(&self.focus)
            .chain(&self.buttons)
            .chain(&self.checks)
            .cloned()
            .collect()
    }

    fn reclaim(&mut self, target: FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
        let me = cx.entity();
        window.defer(cx, move |window, cx| {
            let still_top = top(client(window), cx).is_some_and(|t| t == me);
            if still_top && !me.read(cx).focus.contains_focused(window, cx) {
                window.focus(&target, cx);
            }
        });
    }

    fn press(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let run = self.spec.action(i).and_then(|a| a.run.clone());
        close(self.id, window, cx);
        if let Some(run) = run {
            run(window, cx);
        }
    }

    fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let run = self.spec.on_dismiss.clone();
        close(self.id, window, cx);
        if let Some(run) = run {
            run(window, cx);
        }
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = e.keystroke.key.as_str();
        if key == "escape" {
            cx.stop_propagation();
            self.dismiss(window, cx);
            return;
        }
        if key != "enter" && key != "space" {
            return;
        }
        if let Some(i) = self.checks.iter().position(|h| h.is_focused(window)) {
            cx.stop_propagation();
            self.toggle(i, cx);
            return;
        }
        let target = match self.buttons.iter().position(|h| h.is_focused(window)) {
            Some(i) => Some(i),
            None if key == "enter" => self.spec.enter,
            None => None,
        };
        if let Some(i) = target {
            cx.stop_propagation();
            self.press(i, window, cx);
        }
    }

    fn toggle(&mut self, i: usize, cx: &mut Context<Self>) {
        if let Some(on) = self.spec.checks().nth(i) {
            on.set(!on.get());
            cx.notify();
        }
    }

    fn header(&self, centred: bool, tk: &Tokens) -> AnyElement {
        let text = self.spec.title.clone();
        // A title bar has said it already.
        let title =
            div()
                .id("modal-title")
                .test_support()
                .min_w_0()
                .when(tk.bevel.is_none(), |d| {
                    d.child(
                        div()
                            .text_size(tk.text_px(16.))
                            .line_height(tk.px(24.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(tk.c(|t| t.text_primary))
                            .when(centred, |d| d.text_center())
                            .child(text.clone().test_text(text)),
                    )
                });
        let mb = if centred { 8. } else { 14. };
        match self.spec.icon {
            Icon::Critical => div()
                .flex()
                .flex_col()
                .items_center()
                .mb(tk.px(mb))
                .child(
                    div()
                        .id("modal-icon")
                        .test_support()
                        .size(tk.px(48.))
                        .mb(tk.px(16.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(crate::ui::icons::artwork_image(
                            crate::ui::icons::glyph("dialog-critical", tk.t.status_text.critical),
                            f32::from(tk.px(32.)),
                        )),
                )
                .child(title.w_full())
                .into_any_element(),
            Icon::Caution => div()
                .flex()
                .items_center()
                .gap(tk.px(12.))
                .mb(tk.px(mb))
                .child(div().id("modal-icon").test_support().flex_none().child(
                    crate::ui::icons::artwork_image(
                        crate::ui::icons::glyph("dialog-caution", tk.t.caution),
                        f32::from(tk.px(24.)),
                    ),
                ))
                .child(title.flex_1())
                .into_any_element(),
            Icon::None => title.mb(tk.px(mb)).into_any_element(),
        }
    }

    fn block(
        &self,
        ix: usize,
        block: &Block,
        tk: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (card, t) = (self.spec.card, &tk.t);
        let (centred, base) = (card == Card::Delete, card.fill_rgba(t));
        let secondary = tk.c(|t| t.text_secondary);
        match block {
            Block::Message(spans) => {
                let mut text = String::new();
                let mut runs = Vec::new();
                for s in spans {
                    let start = text.len();
                    text.push_str(&s.text);
                    if s.strong {
                        runs.push((
                            start..text.len(),
                            HighlightStyle {
                                color: Some(tk.c(|t| t.text_primary)),
                                font_weight: Some(FontWeight::BOLD),
                                ..Default::default()
                            },
                        ));
                    }
                }
                div()
                    .id(("modal-message", ix))
                    .test_support()
                    .text_size(tk.text_px(14.))
                    .line_height(relative(1.5))
                    .text_color(secondary)
                    .when(centred, |d| d.text_center())
                    .child(
                        StyledText::new(SharedString::from(text.clone()))
                            .with_highlights(runs)
                            .test_text(text),
                    )
                    .into_any_element()
            }
            Block::Note(note) => div()
                .id(("modal-note", ix))
                .test_support()
                .mt(tk.px(8.))
                .py(tk.px(8.))
                .px(tk.px(12.))
                .rounded(tk.radius(RADIUS_SM))
                .bg(hsla(Rgba(0, 120, 212, 15).over(base)))
                .border_1()
                .border_color(hsla(Rgba(0, 120, 212, 38).over(base)))
                .text_size(tk.text_px(11.))
                .line_height(relative(1.5))
                .text_color(secondary)
                .when(centred, |d| d.text_center())
                .child(note.clone().test_text(note.clone()))
                .into_any_element(),
            Block::Entries { names, more } => div()
                .id(("modal-entries", ix))
                .test_support()
                .mt(tk.px(8.))
                .py(tk.px(8.))
                .px(tk.px(12.))
                .rounded(tk.radius(RADIUS_SM))
                .bg(hsla(t.hover.over(base)))
                .max_h(tk.px(120.))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap(tk.px(2.))
                .text_size(tk.text_px(11.))
                .line_height(relative(1.5))
                .children(names.iter().enumerate().map(|(i, name)| {
                    div()
                        .id(("modal-entry", i))
                        .test_support()
                        .flex_none()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_color(tk.c(|t| t.text_primary))
                        .child(name.clone().test_text(name.clone()))
                }))
                .children((*more > 0).then(|| {
                    let text = format!("and {more} more...");
                    div()
                        .id("modal-more")
                        .test_support()
                        .flex_none()
                        .italic()
                        .text_color(tk.c(|t| t.text_tertiary))
                        .child(text.clone().test_text(text))
                }))
                .into_any_element(),
            Block::Facts(lines) => div()
                .id(("modal-facts", ix))
                .test_support()
                .mt(tk.px(12.))
                .p(tk.px(12.))
                .rounded(tk.radius(RADIUS_SM))
                .bg(hsla(t.hover.over(base)))
                .flex()
                .flex_col()
                .gap(tk.px(8.))
                .text_size(tk.text_px(12.))
                .line_height(relative(1.5))
                .children(lines.iter().enumerate().map(|(i, (label, facts))| {
                    div()
                        .id(("modal-fact", i))
                        .test_support()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(tk.px(12.))
                        .child(
                            div()
                                .flex_none()
                                .min_w(tk.px(80.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(tk.c(|t| t.text_primary))
                                .child(label.clone().test_text(label.clone())),
                        )
                        .children(facts.iter().map(|f| {
                            div()
                                .text_color(secondary)
                                .child(f.clone().test_text(f.clone()))
                        }))
                }))
                .into_any_element(),
            Block::Check { id, text, on } => {
                let checks = |b: &&Block| matches!(b, Block::Check { .. });
                let nth = self.spec.body[..ix].iter().filter(checks).count();
                let handle = &self.checks[nth];
                let ring = crate::ui::pane::FocusRing::focus_visible(handle, window, cx)
                    .then(|| button::focus_ring(Buttons::Modal, tk));
                button::checkbox(*id, on.get(), text, tk)
                    .test_support()
                    .relative()
                    .flex_none()
                    .self_start()
                    .max_w_full()
                    .mt(tk.px(12.))
                    .text_color(secondary)
                    .track_focus(handle)
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle(nth, cx)))
                    .children(ring)
                    .into_any_element()
            }
        }
    }

    fn button(
        &self,
        i: usize,
        action: &Action,
        tk: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let base = self.spec.card.fill_rgba(&tk.t);
        let handle = &self.buttons[i];
        let ring = crate::ui::pane::FocusRing::focus_visible(handle, window, cx)
            .then(|| button::focus_ring(Buttons::Modal, tk));
        let label = action.label.clone();
        button::frame(action.id, Buttons::Modal, action.kind, base, tk)
            .test_support()
            .track_focus(handle)
            .on_click(cx.listener(move |this, _, window, cx| this.press(i, window, cx)))
            .child(label.clone().test_text(label))
            .children(ring)
            .into_any_element()
    }
}

/// The surface behind a `Card::Modal` dialog's buttons.
pub(crate) fn dialog_pane(t: &ThemeTokens) -> Rgba {
    Card::Modal.fill_rgba(t)
}

/// A button inside a `Card::Modal` dialog.
pub(crate) fn dialog_button(
    id: impl Into<ElementId>,
    kind: Kind,
    size: ButtonSize,
    tk: &Tokens,
) -> Stateful<Div> {
    button::sized_frame(id, Buttons::Modal, kind, size, dialog_pane(&tk.t), tk)
}

impl Render for ModalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = Tokens::get(cx);
        let card = self.spec.card;
        let centred = card == Card::Delete;
        let chrome = card.chrome(&tk);
        let viewport = window.viewport_size();
        let scale = tk.scale.max(0.01);
        let (min_w, max_w) = confirm_widths(f32::from(viewport.width) / scale, centred);
        let max_h = f32::from(viewport.height) / scale;

        let blocks: Vec<AnyElement> = self
            .spec
            .body
            .iter()
            .enumerate()
            .map(|(ix, b)| self.block(ix, b, &tk, window, cx))
            .collect();

        let actions = self.spec.actions.clone();
        let buttons: Vec<AnyElement> = actions
            .iter()
            .enumerate()
            .map(|(n, a)| self.button(n, a, &tk, window, cx))
            .collect();

        let card_el = div()
            .id(self.spec.id)
            .test_support()
            .flex()
            .flex_col()
            .min_w(tk.px(min_w))
            .max_w(tk.px(max_w))
            .max_h(tk.px(max_h))
            .p(tk.px(24.))
            .rounded(tk.radius(chrome.radius))
            .bg(chrome.fill)
            .border_1()
            .border_color(chrome.stroke)
            .shadow(chrome.shadow)
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .children(tk.bevel.map(|b| {
                let text = FrameText {
                    title: self.spec.title.clone().into(),
                    active: true,
                    ..Default::default()
                };
                let out = -tk.px(23.);
                bevel::caption(text, &b, &tk).mt(out).mx(out).mb(tk.px(16.))
            }))
            // Under a title bar only an icon still needs the row.
            .when(tk.bevel.is_none() || self.spec.icon != Icon::None, |d| {
                d.child(self.header(centred, &tk))
            })
            .child(
                div()
                    .id("modal-body")
                    .test_support()
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(blocks),
            )
            .child(
                div()
                    .id("modal-actions")
                    .test_support()
                    .flex_none()
                    .mt(tk.px(20.))
                    .flex()
                    .flex_wrap()
                    .gap(tk.px(8.))
                    .map(|d| {
                        if centred {
                            d.justify_center()
                        } else {
                            d.justify_end()
                        }
                    })
                    .children(buttons),
            );

        div()
            .id("modal-overlay")
            .test_support()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(modal_backdrop(tk.t.dark))
            .occlude()
            .child(backdrop_blur(&tk))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_click(cx.listener(|this, e: &ClickEvent, window, cx| {
                if this.spec.backdrop_closes && !e.is_keyboard() {
                    this.dismiss(window, cx);
                }
            }))
            .child(match card {
                Card::Modal | Card::ModalSolid | Card::Delete => crate::ui::motion::reveal(
                    card_el,
                    "modal-reveal",
                    tk.px(1.),
                    crate::ui::motion::MODAL_CARD_IN,
                ),
                _ => card_el.into_any_element(),
            })
    }
}

#[cfg(test)]
mod tests {
    use super::confirm_widths;

    #[test]
    fn confirmation_cards_clamp_to_narrow_windows() {
        assert_eq!(confirm_widths(1200., true), (360., 420.));
        assert_eq!(confirm_widths(1200., false), (360., 480.));
        assert_eq!(confirm_widths(300., true), (300., 300.));
        assert_eq!(confirm_widths(-5., false), (0., 0.));
    }
}
