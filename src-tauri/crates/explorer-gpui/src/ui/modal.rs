//! The one modal every dialog uses: `Modal.svelte` (backdrop, Escape,
//! backdrop click, initial focus, the Tab trap, focus restore) and
//! `modal.css` (`.modal-card`, `.dialog-actions`, `.btn` and its
//! `secondary` / `primary` / `danger` variants), with the dialogs whose own
//! CSS differs (`ConflictDialog.svelte`'s `.conflict-dialog`,
//! `ScmSidebarView.svelte`'s `.scm-confirm-dialog`) as presets of the same
//! component, so no dialog draws its own chrome. Measured values and their
//! sources: `docs/gpui-polish-spec.md` § 11.
//!
//! Two parts:
//! - [`backdrop`] and [`card`]: the dimmed layer and the card chrome for
//!   the workspace's overlay dialogs (Settings, About, Open with…), which
//!   lay out their own content.
//! - [`open`] / [`close`]: a confirmation built from a [`Dialog`] (data),
//!   kept per window on a stack above everything else and drawn by the
//!   workspace ([`top`]). Only the top one is drawn and owns input, as
//!   `Modal.svelte` suspends the ones under it. Conflict prompts
//!   ([`open_queued`]) wait their turn instead, first in, first out
//!   (`conflict-resolver.svelte.ts`).

use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

use gpui_kit::base::TestTextExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::dialog::Span;
use crate::domain::theme::{Rgba, ThemeTokens};
use crate::ui::theme::{hsla, modal_backdrop, Tokens};

/// `--radius-sm` / `--radius-lg` (`+page.svelte`).
pub(crate) const RADIUS_SM: f32 = 8.;
pub(crate) const RADIUS_LG: f32 = 16.;

/// A dialog card's look. Each preset is one stylesheet's card, named by
/// its source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Card {
    /// `modal.css` `.modal-card`: the flyout tint over the solid base, the
    /// flyout stroke, `--shadow-dialog` (About, File Recovery, Report
    /// Issue, and confirmations with no stylesheet of their own).
    Modal,
    /// `.modal-card.open-with-dialog`: `.modal-card` on the solid base.
    ModalSolid,
    /// `DeleteDialog.svelte`: `.modal-card` at most 420 wide, its content
    /// and actions centred under a warning icon.
    Delete,
    /// `ConflictDialog.svelte` `.conflict-dialog`.
    Conflict,
    /// `ScmSidebarView.svelte` `.scm-confirm-dialog`.
    ScmConfirm,
    /// `SettingsDialog.svelte` `.settings-dialog` and
    /// `ContentSearchDialog.svelte`: solid, surface stroke,
    /// `0 25px 50px -12px rgba(0,0,0,.25)`.
    Settings,
    /// `ProgressDialog.svelte` `.progress-dialog` (the corner progress
    /// panel, not a modal): solid, surface stroke,
    /// `0 8px 32px rgba(0,0,0,.15)`.
    Progress,
    /// `KeybindingsDialog.svelte` / `PluginsDialog.svelte`: solid, surface
    /// stroke, `--shadow-dialog` (also the shell's own panels with no
    /// WebView stylesheet: cheatsheet, background jobs, AI suggestions,
    /// image jobs).
    Panel,
}

/// A card's paint.
pub struct Chrome {
    pub fill: Hsla,
    pub stroke: Hsla,
    pub radius: f32,
    pub shadow: Vec<BoxShadow>,
}

fn shadow(tk: &Tokens, x: f32, y: f32, blur: f32, spread: f32, color: Rgba) -> BoxShadow {
    BoxShadow {
        color: hsla(color),
        offset: point(tk.px(x), tk.px(y)),
        blur_radius: tk.px(blur),
        spread_radius: tk.px(spread),
        inset: false,
    }
}

fn theme_shadow(tk: &Tokens) -> Vec<BoxShadow> {
    tk.t.shadow_dialog
        .layers()
        .filter(|l| !l.inset)
        .map(|l| {
            shadow(
                tk,
                l.x as f32,
                l.y as f32,
                l.blur as f32,
                l.spread as f32,
                l.color,
            )
        })
        .collect()
}

impl Card {
    /// The card's fill, stroke, radius and shadow for the active theme.
    pub fn chrome(self, tk: &Tokens) -> Chrome {
        let t = &tk.t;
        let solid = t.background;
        match self {
            // `background: linear-gradient(var(--background-acrylic) ...),
            // var(--background-solid)`.
            Card::Modal | Card::Delete => Chrome {
                fill: hsla(t.acrylic.over(solid)),
                stroke: hsla(t.surface_stroke_flyout.over(t.acrylic.over(solid))),
                radius: RADIUS_LG,
                shadow: theme_shadow(tk),
            },
            Card::ModalSolid => Chrome {
                fill: hsla(solid),
                stroke: hsla(t.surface_stroke_flyout.over(solid)),
                radius: RADIUS_LG,
                shadow: theme_shadow(tk),
            },
            // `border: 1px solid var(--divider); border-radius: 8px;
            // box-shadow: 0 8px 32px rgba(0,0,0,.3)`.
            Card::Conflict => Chrome {
                fill: hsla(solid),
                stroke: hsla(t.divider.over(solid)),
                radius: 8.,
                shadow: vec![shadow(tk, 0., 8., 32., 0., Rgba::with_alpha(0, 0.3))],
            },
            // `box-shadow: 0 12px 40px rgba(0,0,0,.25)`.
            Card::ScmConfirm => Chrome {
                fill: hsla(solid),
                stroke: hsla(t.surface_stroke.over(solid)),
                radius: RADIUS_LG,
                shadow: vec![shadow(tk, 0., 12., 40., 0., Rgba::with_alpha(0, 0.25))],
            },
            Card::Settings => Chrome {
                fill: hsla(solid),
                stroke: hsla(t.surface_stroke.over(solid)),
                radius: RADIUS_LG,
                shadow: vec![shadow(tk, 0., 25., 50., -12., Rgba::with_alpha(0, 0.25))],
            },
            Card::Progress => Chrome {
                fill: hsla(solid),
                stroke: hsla(t.surface_stroke.over(solid)),
                radius: RADIUS_LG,
                shadow: vec![shadow(tk, 0., 8., 32., 0., Rgba::with_alpha(0, 0.15))],
            },
            Card::Panel => Chrome {
                fill: hsla(solid),
                stroke: hsla(t.surface_stroke.over(solid)),
                radius: RADIUS_LG,
                shadow: theme_shadow(tk),
            },
        }
    }

    fn fill_rgba(self, t: &ThemeTokens) -> Rgba {
        match self {
            Card::Modal | Card::Delete => t.acrylic.over(t.background),
            _ => t.background,
        }
    }
}

/// The dimmed full-window layer an overlay dialog sits on (`Modal.svelte`:
/// black at 30%, 50% when dark, centred); a click on it closes: press and
/// release both on the backdrop (`event.target === event.currentTarget`),
/// so a drag to or from the card keeps it. Its card must occlude
/// ([`card`]) so a release on the card is not on the backdrop.
pub(crate) fn backdrop<V: 'static>(
    id: &'static str,
    cx: &mut Context<V>,
    close: impl Fn(&mut V, &mut Context<V>) + 'static,
) -> Stateful<Div> {
    div()
        .id(id)
        .size_full()
        .flex()
        .justify_center()
        .items_center()
        .bg(modal_backdrop(Tokens::get(cx).t.dark))
        .occlude()
        .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
            if !e.is_keyboard() {
                close(this, cx)
            }
        }))
}

/// Paints `el` as a `look` card: radius, fill, 1px stroke and shadow.
/// Every dialog card takes its paint from here.
pub(crate) fn paint<E: Styled>(el: E, look: Card, tk: &Tokens) -> E {
    let chrome = look.chrome(tk);
    el.rounded(tk.px(chrome.radius))
        .bg(chrome.fill)
        .border_1()
        .border_color(chrome.stroke)
        .shadow(chrome.shadow)
}

/// An overlay dialog's card, `width` wide (at most 90% of the window and
/// 85% of its height), painted as `look`. Occludes the backdrop, so a
/// press or release on the card is not a click on it.
pub(crate) fn card(id: &'static str, width: f32, look: Card, tk: &Tokens) -> Stateful<Div> {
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

/// Wraps an `on_mouse_down_out` listener of a surface that a confirmation
/// can cover (a menu, a dropdown): `Modal.svelte`'s overlay covers the
/// window, so a press on it is not a press outside the menu under it.
/// GPUI runs every capture-phase listener from back to front, so the
/// backdrop's `occlude` cannot stop it.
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
// Confirmations
// ---------------------------------------------------------------------

/// Run when a button is pressed or the dialog is dismissed.
pub type Callback = Rc<dyn Fn(&mut Window, &mut App)>;

/// The icon over or beside the title.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    None,
    /// `DeleteDialog.svelte`'s `.dialog-icon`: a 32px warning circle in
    /// `--system-critical-text`, centred in a 48px box above the title.
    Critical,
    /// `ConflictDialog.svelte`'s 24px caution triangle, left of the title.
    Caution,
}

/// A part of a dialog's body, in order.
#[derive(Clone)]
pub enum Block {
    /// A paragraph (`.message`); strong spans are the WebView's `<strong>`.
    Message(Vec<Span>),
    /// `.info`: a tinted note.
    Note(String),
    /// `.entry-list`: names, one a line, cut with an ellipsis, then "and N
    /// more...".
    Entries { names: Vec<String>, more: usize },
    /// `.conflict-details`: a label and its facts per line.
    Facts(Vec<(String, Vec<String>)>),
}

/// A button's variant within its card's family.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// `.btn.secondary` / `.btn` / `.scm-confirm-btn`.
    Secondary,
    /// `.btn.primary` / `.btn-primary`.
    Primary,
    /// `.btn.danger` / `.scm-confirm-btn.danger`.
    Danger,
    /// `ConflictDialog.svelte`'s `.btn-cancel`: secondary text.
    Quiet,
}

/// A button: its element id, label, variant and what it does (besides
/// closing the dialog, which every button does first).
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

/// A confirmation, as data.
#[derive(Clone)]
pub struct Dialog {
    /// The card's element id.
    pub id: &'static str,
    pub card: Card,
    pub icon: Icon,
    pub title: String,
    pub body: Vec<Block>,
    /// Button rows, top to bottom (the conflict prompt breaks its buttons
    /// into rows); buttons are numbered across rows in order.
    pub rows: Vec<Vec<Action>>,
    /// The button focused when the dialog opens; `None` focuses the dialog
    /// itself (`Modal.svelte`'s fallback, so Enter reaches its handler).
    pub initial: Option<usize>,
    /// The button Enter presses while no button has focus
    /// (`DeleteDialog.svelte`); a focused button always takes Enter and
    /// Space itself.
    pub enter: Option<usize>,
    /// A press on the backdrop dismisses (`closeOnBackdrop`).
    pub backdrop_closes: bool,
    /// Run on Escape or a backdrop press.
    pub on_dismiss: Option<Callback>,
}

impl Dialog {
    fn actions(&self) -> impl Iterator<Item = &Action> {
        self.rows.iter().flatten()
    }

    fn action(&self, i: usize) -> Option<&Action> {
        self.actions().nth(i)
    }
}

/// The button styles of one stylesheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Buttons {
    /// `modal.css` `.btn`.
    Modal,
    /// `ConflictDialog.svelte` `.btn`.
    Conflict,
    /// `ScmSidebarView.svelte` `.scm-confirm-btn`.
    Scm,
}

/// A confirmation card's layout and type, from its stylesheet.
struct Look {
    min_w: f32,
    max_w: f32,
    /// `width: min(420px, 90vw)`: a fixed width.
    fixed: bool,
    /// Top, right, bottom, left.
    pad: [f32; 4],
    centred: bool,
    title_size: f32,
    title_mb: f32,
    body_size: f32,
    /// `<strong>` takes `--text-primary` (else only the weight).
    strong_primary: bool,
    message_mb: f32,
    note_mt: f32,
    entries_mt: f32,
    facts_mb: f32,
    actions_mt: f32,
    buttons: Buttons,
}

impl Card {
    fn look(self) -> Look {
        let modal = Look {
            min_w: 360.,
            max_w: 480.,
            fixed: false,
            pad: [24.; 4],
            centred: false,
            // `.dialog-header { margin-bottom: 16px }`, `h2` 16px/600.
            title_size: 16.,
            title_mb: 16.,
            body_size: 14.,
            strong_primary: true,
            message_mb: 0.,
            note_mt: 8.,
            entries_mt: 8.,
            facts_mb: 16.,
            // `.dialog-actions { margin-top: var(--spacing-xl) }`.
            actions_mt: 24.,
            buttons: Buttons::Modal,
        };
        match self {
            // `.dialog { max-width: 420px }`, `.dialog-content
            // { text-align: center; margin-bottom: 24px }`, `h2 { margin:
            // 0 0 8px }`, `.dialog .dialog-actions { justify-content:
            // center; margin-top: 0 }`.
            Card::Delete => Look {
                max_w: 420.,
                centred: true,
                title_mb: 8.,
                ..modal
            },
            // `.conflict-dialog { padding: 24px; min-width: 380px;
            // max-width: 480px }`, header `margin-bottom: 16px`, `h3` 16px,
            // message 13px `margin: 0 0 20px`, details `margin-bottom: 16px`.
            Card::Conflict => Look {
                min_w: 380.,
                body_size: 13.,
                strong_primary: false,
                message_mb: 20.,
                actions_mt: 0.,
                buttons: Buttons::Conflict,
                ..modal
            },
            // `width: min(420px, 90vw); padding: 20px 22px 18px`, title
            // 15px `margin: 0 0 10px`, body 13px `margin: 0 0 16px`.
            Card::ScmConfirm => Look {
                min_w: 420.,
                max_w: 420.,
                fixed: true,
                pad: [20., 22., 18., 22.],
                title_size: 15.,
                title_mb: 10.,
                body_size: 13.,
                strong_primary: false,
                message_mb: 16.,
                actions_mt: 0.,
                buttons: Buttons::Scm,
                ..modal
            },
            _ => modal,
        }
    }
}

impl Look {
    /// The card's least and greatest width in a window `avail` design
    /// pixels wide: the stylesheet's, never wider than the window (the
    /// WebView's 360px floor would run off a narrower window).
    fn widths(&self, avail: f32) -> (f32, f32) {
        let avail = avail.max(0.);
        if self.fixed {
            let w = self.max_w.min(avail * 0.9);
            (w, w)
        } else {
            (self.min_w.min(avail), self.max_w.min(avail))
        }
    }
}

/// A button's paint in its family.
struct ButtonPaint {
    fill: Hsla,
    stroke: Hsla,
    text: Hsla,
    hover: Option<Hsla>,
    active: Option<Hsla>,
    /// `.btn-primary:hover { opacity: .9 }`.
    hover_opacity: Option<f32>,
}

fn button_paint(family: Buttons, kind: Kind, base: Rgba, t: &ThemeTokens) -> ButtonPaint {
    let c = |v: Rgba| hsla(v.over(base));
    let white = Rgba::hex(0xffffff);
    let clear = hsla(Rgba::with_alpha(0, 0.));
    match (family, kind) {
        (Buttons::Modal, Kind::Primary) => ButtonPaint {
            fill: c(t.accent),
            stroke: clear,
            text: hsla(t.text_on_accent),
            hover: Some(c(t.accent_dark)),
            active: Some(c(t.accent_dark)),
            hover_opacity: None,
        },
        // `.btn.danger`: `--system-critical`, white; hover `#a61b0f`,
        // pressed `#8a1610`; in a dark scheme `#dc3545`, hover `#c82333`.
        (Buttons::Modal, Kind::Danger) => ButtonPaint {
            fill: hsla(if t.dark {
                Rgba::hex(0xdc3545)
            } else {
                t.critical.over(base)
            }),
            stroke: clear,
            text: hsla(white),
            hover: Some(hsla(Rgba::hex(if t.dark { 0xc82333 } else { 0xa61b0f }))),
            active: Some(hsla(Rgba::hex(0x8a1610))),
            hover_opacity: None,
        },
        (Buttons::Modal, _) => ButtonPaint {
            fill: c(t.control_fill),
            stroke: c(t.control_stroke),
            text: hsla(t.text_primary),
            hover: Some(c(t.control_fill_secondary)),
            active: Some(c(t.control_fill_tertiary)),
            hover_opacity: None,
        },
        (Buttons::Conflict, Kind::Primary) => ButtonPaint {
            fill: c(t.accent),
            stroke: c(t.accent),
            text: hsla(white),
            hover: None,
            active: None,
            hover_opacity: Some(0.9),
        },
        (Buttons::Conflict, kind) => ButtonPaint {
            fill: c(t.control_fill),
            stroke: c(t.divider),
            text: hsla(if kind == Kind::Quiet {
                t.text_secondary
            } else {
                t.text_primary
            }),
            hover: Some(c(t.hover)),
            active: None,
            hover_opacity: None,
        },
        // `.scm-confirm-btn.danger { background: var(--system-critical,
        // #dc2626); color: #fff; border-color: transparent }`.
        (Buttons::Scm, Kind::Danger) => ButtonPaint {
            fill: c(t.critical),
            stroke: clear,
            text: hsla(white),
            hover: None,
            active: None,
            hover_opacity: None,
        },
        (Buttons::Scm, _) => ButtonPaint {
            fill: c(t.card),
            stroke: c(t.divider),
            text: hsla(t.text_primary),
            hover: None,
            active: None,
            hover_opacity: None,
        },
    }
}

/// A button family's box: padding (y, x), radius, text size and weight,
/// least width and the focus outline's offset.
struct ButtonBox {
    py: f32,
    px: f32,
    radius: f32,
    size: f32,
    weight: FontWeight,
    min_w: f32,
    ring_offset: f32,
}

fn button_box(family: Buttons) -> ButtonBox {
    match family {
        // `min-width: 100px; padding: 8px 16px; border-radius: 8px;
        // font: 14px/500`; `:focus-visible` 2px outline, offset 1px.
        Buttons::Modal => ButtonBox {
            py: 8.,
            px: 16.,
            radius: RADIUS_SM,
            size: 14.,
            weight: FontWeight::MEDIUM,
            min_w: 100.,
            ring_offset: 1.,
        },
        // `padding: 6px 16px; border-radius: 4px; font-size: 13px`.
        Buttons::Conflict => ButtonBox {
            py: 6.,
            px: 16.,
            radius: 4.,
            size: 13.,
            weight: FontWeight::NORMAL,
            min_w: 0.,
            ring_offset: 1.,
        },
        // `padding: 6px 14px; border-radius: var(--radius-sm); 12px`;
        // outline offset 2px.
        Buttons::Scm => ButtonBox {
            py: 6.,
            px: 14.,
            radius: RADIUS_SM,
            size: 12.,
            weight: FontWeight::NORMAL,
            min_w: 0.,
            ring_offset: 2.,
        },
    }
}

/// `line-height: normal` of a `<button>` in Inter (ascent + descent over
/// the em: 1.21).
const BUTTON_LINE: f32 = 1.21;

/// One open confirmation.
pub struct ModalView {
    id: ModalId,
    spec: Dialog,
    /// The dialog itself (`Modal.svelte`'s overlay, `tabindex="-1"`).
    focus: FocusHandle,
    /// One per button, Tab stops.
    buttons: Vec<FocusHandle>,
    /// Take focus back when other code moves it out, or moved it while
    /// the window was inactive ([`ModalView::reclaim`]).
    _reclaim: Vec<Subscription>,
}

/// Names an open confirmation for [`close`].
pub type ModalId = u64;

struct Entry {
    id: ModalId,
    view: Entity<ModalView>,
    /// Where focus was when it opened; it returns there on close.
    previous: Option<WeakFocusHandle>,
    /// A conflict prompt: those after it wait in [`Stack::waiting`].
    queued: bool,
}

/// One window's confirmations.
#[derive(Default)]
struct Stack {
    /// Bottom to top; the top one is drawn.
    shown: Vec<Entry>,
    /// Conflict prompts waiting for the one shown to be answered, oldest
    /// first (`conflict-resolver.svelte.ts`'s queue).
    waiting: VecDeque<(ModalId, Entity<ModalView>)>,
}

/// Every window's open confirmations.
#[derive(Default)]
struct Stacks {
    next: ModalId,
    by_window: HashMap<u64, Stack>,
    /// Per window, how focus goes back to where the window puts it by
    /// default (the active pane) when the surface a dialog opened from is
    /// gone. `Modal.svelte` blurs to the document there, where the window's
    /// key handler still runs; GPUI's window bindings need a focused
    /// element in the workspace.
    default_focus: HashMap<u64, Callback>,
}

impl Global for Stacks {}

fn client(window: &Window) -> u64 {
    window.window_handle().window_id().as_u64()
}

/// Sets how `window` gets its default focus back ([`Stacks::default_focus`]).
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
            .actions()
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
            // Focus moved while the window was inactive reports no focus
            // out (GPUI's paths are empty then).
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

/// Opens `spec` over `window`, above every other surface, and gives it
/// the keyboard. Returns its id for [`close`].
pub fn open(spec: Dialog, window: &mut Window, cx: &mut App) -> ModalId {
    let (id, view) = new_view(spec, window, cx);
    show(id, view, false, window, cx);
    id
}

/// Opens a conflict prompt: shown at once unless another is, else after
/// the ones before it are answered, in order (`conflict-resolver`'s
/// first-in, first-out queue). Returns its id for [`close`].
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
        show(id, view, true, window, cx);
    }
    id
}

/// Puts a dialog on top of the window's stack and focuses it.
fn show(id: ModalId, view: Entity<ModalView>, queued: bool, window: &mut Window, cx: &mut App) {
    let previous = window.focused(cx).map(|h| h.downgrade());
    let target = view.read(cx).initial_target();
    // On the stack first, so a focus change sees a modal open.
    cx.default_global::<Stacks>()
        .by_window
        .entry(client(window))
        .or_default()
        .shown
        .push(Entry {
            id,
            view,
            previous,
            queued,
        });
    window.focus(&target, cx);
    window.refresh();
}

/// Closes confirmation `id` if it is open or waiting. Closing the top one
/// gives focus back to where it was when that one opened, or, if that is
/// gone, to the window's default focus; a lower one hands where it came
/// from to the one opened from it. A conflict prompt's successor takes its
/// place. No callback runs.
pub fn close(id: ModalId, window: &mut Window, cx: &mut App) {
    if !cx.has_global::<Stacks>() {
        return;
    }
    let Some(stack) = cx.global_mut::<Stacks>().by_window.get_mut(&client(window)) else {
        return;
    };
    if let Some(i) = stack.waiting.iter().position(|(w, _)| *w == id) {
        stack.waiting.remove(i);
        return;
    }
    let Some(pos) = stack.shown.iter().position(|e| e.id == id) else {
        return;
    };
    let top = pos + 1 == stack.shown.len();
    let removed = stack.shown.remove(pos);
    let next = if removed.queued {
        stack.waiting.pop_front()
    } else {
        None
    };
    let target = if let Some((next_id, view)) = next {
        // The same prompt with its next question, where the last one was
        // (`ConflictDialog` stays mounted while the queue drains).
        let target = top.then(|| view.read(cx).initial_target());
        let stack = cx.global_mut::<Stacks>().by_window.get_mut(&client(window));
        if let Some(stack) = stack {
            stack.shown.insert(
                pos,
                Entry {
                    id: next_id,
                    view,
                    previous: removed.previous,
                    queued: true,
                },
            );
        }
        target
    } else if top {
        removed.previous.and_then(|h| h.upgrade()).or_else(|| {
            // The opener is gone: the dialog now on top, else the window's
            // default focus.
            self::top(client(window), cx).map(|v| v.read(cx).initial_target())
        })
    } else {
        // Whatever was opened from this one returns to where it came from.
        let owned = removed.view.read(cx).handles();
        if let Some(stack) = cx.global_mut::<Stacks>().by_window.get_mut(&client(window)) {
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
            let fallback = cx
                .try_global::<Stacks>()
                .and_then(|s| s.default_focus.get(&client(window)))
                .cloned();
            if let Some(fallback) = fallback {
                // After the caller's update: the workspace may be the one
                // closing this dialog.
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

/// Whether a confirmation is open over the window with session id `client`.
pub fn is_open_in(client: u64, cx: &App) -> bool {
    cx.try_global::<Stacks>()
        .and_then(|s| s.by_window.get(&client))
        .is_some_and(|s| !s.shown.is_empty())
}

/// The confirmation drawn over window `client`: the top of its stack.
pub fn top(client: u64, cx: &App) -> Option<Entity<ModalView>> {
    cx.try_global::<Stacks>()
        .and_then(|s| s.by_window.get(&client))
        .and_then(|s| s.shown.last())
        .map(|e| e.view.clone())
}

/// The window closed: its confirmations go (a conflict prompt's dropped
/// answer channel reads as Cancel).
pub fn retire(client: u64, cx: &mut App) {
    if cx.has_global::<Stacks>() {
        let stacks = cx.global_mut::<Stacks>();
        stacks.by_window.remove(&client);
        stacks.default_focus.remove(&client);
    }
}

impl ModalView {
    /// The button focused at open, else the dialog itself.
    fn initial_target(&self) -> FocusHandle {
        self.spec
            .initial
            .and_then(|i| self.buttons.get(i))
            .unwrap_or(&self.focus)
            .clone()
    }

    /// Every focus handle inside this dialog.
    fn handles(&self) -> Vec<FocusHandle> {
        std::iter::once(&self.focus)
            .chain(&self.buttons)
            .cloned()
            .collect()
    }

    /// `focusOwnedSurface`: focus is outside this dialog while it is the
    /// top one (async code focused something else, or blurred): give it to
    /// `target` (the element that had it, else the initial one). Closing or
    /// covering the dialog moves focus out too, but then it is not the top
    /// one.
    fn reclaim(&mut self, target: FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
        let me = cx.entity();
        window.defer(cx, move |window, cx| {
            let still_top = top(client(window), cx).is_some_and(|t| t == me);
            if still_top && !me.read(cx).focus.contains_focused(window, cx) {
                window.focus(&target, cx);
            }
        });
    }

    /// Closes this dialog, then runs button `i`'s action
    /// (`DeleteDialog.svelte` closes before it confirms).
    fn press(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let run = self.spec.action(i).and_then(|a| a.run.clone());
        close(self.id, window, cx);
        if let Some(run) = run {
            run(window, cx);
        }
    }

    /// Escape or a backdrop press.
    fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let run = self.spec.on_dismiss.clone();
        close(self.id, window, cx);
        if let Some(run) = run {
            run(window, cx);
        }
    }

    /// `Modal.svelte`'s keys, plus the dialog's own Enter: Escape
    /// dismisses; Enter or Space on a focused button presses it; Enter
    /// elsewhere presses [`Dialog::enter`].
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
        let focused = self.buttons.iter().position(|h| h.is_focused(window));
        let target = match focused {
            Some(i) => Some(i),
            None if key == "enter" => self.spec.enter,
            None => None,
        };
        if let Some(i) = target {
            cx.stop_propagation();
            self.press(i, window, cx);
        }
    }

    fn title(&self, look: &Look, tk: &Tokens) -> Div {
        let text = self.spec.title.clone();
        div()
            .text_size(tk.px(look.title_size))
            .line_height(tk.px(look.title_size * 1.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(tk.c(|t| t.text_primary))
            .when(look.centred, |d| d.text_center())
            .child(text.clone().test_text(text))
    }

    fn header(&self, look: &Look, tk: &Tokens) -> AnyElement {
        let title = div()
            .id("modal-title")
            .test_support()
            .min_w_0()
            .child(self.title(look, tk));
        match self.spec.icon {
            Icon::Critical => div()
                .flex()
                .flex_col()
                .items_center()
                .mb(tk.px(look.title_mb))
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
            // `.conflict-header { display: flex; align-items: center;
            // gap: 12px; margin-bottom: 16px }`.
            Icon::Caution => div()
                .flex()
                .items_center()
                .gap(tk.px(12.))
                .mb(tk.px(look.title_mb))
                .child(div().id("modal-icon").test_support().flex_none().child(
                    crate::ui::icons::artwork_image(
                        crate::ui::icons::glyph("dialog-caution", tk.t.caution),
                        f32::from(tk.px(24.)),
                    ),
                ))
                .child(title.flex_1())
                .into_any_element(),
            Icon::None => title.mb(tk.px(look.title_mb)).into_any_element(),
        }
    }

    fn block(&self, ix: usize, block: &Block, look: &Look, base: Rgba, tk: &Tokens) -> AnyElement {
        let t = &tk.t;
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
                                color: look.strong_primary.then(|| tk.c(|t| t.text_primary)),
                                font_weight: Some(FontWeight::BOLD),
                                ..Default::default()
                            },
                        ));
                    }
                }
                div()
                    .id(("modal-message", ix))
                    .test_support()
                    .mb(tk.px(look.message_mb))
                    .text_size(tk.px(look.body_size))
                    .line_height(relative(1.5))
                    .text_color(secondary)
                    .when(look.centred, |d| d.text_center())
                    .child(
                        StyledText::new(SharedString::from(text.clone()))
                            .with_highlights(runs)
                            .test_text(text),
                    )
                    .into_any_element()
            }
            // `.info`: `margin-top: 8px; padding: 8px 12px;` a faint blue
            // gradient (`rgba(0,120,212,.08)` to `.04`, drawn as its mean)
            // with a `rgba(0,120,212,.15)` border, radius 8, 11px.
            Block::Note(note) => div()
                .id(("modal-note", ix))
                .test_support()
                .mt(tk.px(look.note_mt))
                .py(tk.px(8.))
                .px(tk.px(12.))
                .rounded(tk.px(RADIUS_SM))
                .bg(hsla(Rgba(0, 120, 212, 15).over(base)))
                .border_1()
                .border_color(hsla(Rgba(0, 120, 212, 38).over(base)))
                .text_size(tk.px(11.))
                .line_height(relative(1.5))
                .text_color(secondary)
                .when(look.centred, |d| d.text_center())
                .child(note.clone().test_text(note.clone()))
                .into_any_element(),
            // `.entry-list`: column, gap 2, `margin-top: 8px; padding: 8px
            // 12px; background: var(--subtle-fill-secondary); radius 8;
            // max-height: 120px; overflow-y: auto; text-align: left`.
            Block::Entries { names, more } => div()
                .id(("modal-entries", ix))
                .test_support()
                .mt(tk.px(look.entries_mt))
                .py(tk.px(8.))
                .px(tk.px(12.))
                .rounded(tk.px(RADIUS_SM))
                .bg(hsla(t.hover.over(base)))
                .max_h(tk.px(120.))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap(tk.px(2.))
                .text_size(tk.px(11.))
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
            // `.conflict-details`: column, gap 8, `margin-bottom: 16px;
            // padding: 12px; background: var(--subtle-fill-secondary);
            // radius 6; 12px`; a line is the label (600, primary, at least
            // 80 wide) and its facts (secondary), gap 12.
            Block::Facts(lines) => div()
                .id(("modal-facts", ix))
                .test_support()
                .mb(tk.px(look.facts_mb))
                .p(tk.px(12.))
                .rounded(tk.px(6.))
                .bg(hsla(t.hover.over(base)))
                .flex()
                .flex_col()
                .gap(tk.px(8.))
                .text_size(tk.px(12.))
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
        let family = self.spec.card.look().buttons;
        let base = self.spec.card.fill_rgba(&tk.t);
        let b = button_box(family);
        let handle = &self.buttons[i];
        let edge = b.ring_offset + 2.;
        let ring = crate::ui::pane::FocusRing::focus_visible(handle, window, cx).then(|| {
            div()
                .absolute()
                .top(-tk.px(edge))
                .left(-tk.px(edge))
                .right(-tk.px(edge))
                .bottom(-tk.px(edge))
                .rounded(tk.px(b.radius + edge))
                .border(tk.px(2.))
                .border_color(tk.c(|t| t.focus_stroke))
        });
        let label = action.label.clone();
        shell(
            action.id,
            family,
            action.kind,
            ButtonSize::Regular,
            base,
            tk,
        )
        .test_support()
        .track_focus(handle)
        .on_click(cx.listener(move |this, _, window, cx| this.press(i, window, cx)))
        .child(label.clone().test_text(label))
        .children(ring)
        .into_any_element()
    }
}

/// Which `.btn` box a button takes: `modal.css` `.btn`, or the dialog's
/// own `.compact` (`padding: 6px 10px; font-size: 12px`, which wins over
/// `.btn`'s on `UserReportDialog.svelte`'s buttons).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ButtonSize {
    Regular,
    Compact,
}

/// A button's box and paint in `family`, without a label or handlers.
fn shell(
    id: impl Into<ElementId>,
    family: Buttons,
    kind: Kind,
    size: ButtonSize,
    base: Rgba,
    tk: &Tokens,
) -> Stateful<Div> {
    let paint = button_paint(family, kind, base, &tk.t);
    let mut b = button_box(family);
    if size == ButtonSize::Compact {
        b.py = 6.;
        b.px = 10.;
        b.size = 12.;
    }
    div()
        .id(id)
        .relative()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .min_w(tk.px(b.min_w))
        .py(tk.px(b.py))
        .px(tk.px(b.px))
        .rounded(tk.px(b.radius))
        .border_1()
        .border_color(paint.stroke)
        .bg(paint.fill)
        .text_size(tk.px(b.size))
        .line_height(tk.px(b.size * BUTTON_LINE))
        .font_weight(b.weight)
        .text_color(paint.text)
        .whitespace_nowrap()
        .cursor_pointer()
        .when_some(paint.hover, |d, h| d.hover(move |s| s.bg(h)))
        .when_some(paint.hover_opacity, |d, o| d.hover(move |s| s.opacity(o)))
        .when_some(paint.active, |d, a| d.active(move |s| s.bg(a)))
}

/// A `modal.css` `.btn` in a `Card::Modal` dialog (Report Issue): `kind`
/// is `.secondary` or `.primary`. The caller adds the label and handlers.
pub(crate) fn dialog_button(
    id: impl Into<ElementId>,
    kind: Kind,
    size: ButtonSize,
    tk: &Tokens,
) -> Stateful<Div> {
    shell(
        id,
        Buttons::Modal,
        kind,
        size,
        Card::Modal.fill_rgba(&tk.t),
        tk,
    )
}

impl Render for ModalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = Tokens::get(cx);
        let card = self.spec.card;
        let look = card.look();
        let chrome = card.chrome(&tk);
        let base = card.fill_rgba(&tk.t);
        let viewport = window.viewport_size();
        let scale = tk.scale.max(0.01);
        let (min_w, max_w) = look.widths(f32::from(viewport.width) / scale);
        let max_h = f32::from(viewport.height) / scale;
        let [pt, pr, pb, pl] = look.pad;
        let blocks: Vec<AnyElement> = self
            .spec
            .body
            .iter()
            .enumerate()
            .map(|(ix, b)| self.block(ix, b, &look, base, &tk))
            .collect();
        let mut n = 0;
        let rows: Vec<AnyElement> = self
            .spec
            .rows
            .clone()
            .iter()
            .map(|row| {
                let buttons: Vec<AnyElement> = row
                    .iter()
                    .map(|a| {
                        let el = self.button(n, a, &tk, window, cx);
                        n += 1;
                        el
                    })
                    .collect();
                div()
                    .flex()
                    .flex_wrap()
                    .gap(tk.px(8.))
                    .map(|d| {
                        if look.centred {
                            d.justify_center()
                        } else {
                            d.justify_end()
                        }
                    })
                    .children(buttons)
                    .into_any_element()
            })
            .collect();
        let header = self.header(&look, &tk);
        let card_el = div()
            .id(self.spec.id)
            .test_support()
            .flex()
            .flex_col()
            .min_w(tk.px(min_w))
            .max_w(tk.px(max_w))
            .when(look.fixed, |d| d.w(tk.px(max_w)))
            .max_h(tk.px(max_h))
            .pt(tk.px(pt))
            .pr(tk.px(pr))
            .pb(tk.px(pb))
            .pl(tk.px(pl))
            .rounded(tk.px(chrome.radius))
            .bg(chrome.fill)
            .border_1()
            .border_color(chrome.stroke)
            .shadow(chrome.shadow)
            // A press or release on the card is not on the backdrop.
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(header)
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
                    .mt(tk.px(look.actions_mt))
                    .flex()
                    .flex_col()
                    .gap(tk.px(8.))
                    .children(rows),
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
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            // `handleBackdropClick`: a click, press and release both on
            // the backdrop (the card occludes it). Not the keyboard's
            // click: Enter on the focused dialog is its own key.
            .on_click(cx.listener(|this, e: &ClickEvent, window, cx| {
                if this.spec.backdrop_closes && !e.is_keyboard() {
                    this.dismiss(window, cx);
                }
            }))
            .child(card_el)
    }
}

#[cfg(test)]
mod tests {
    use super::Card;

    /// A card is never wider than the window, and a fixed card is 90% of
    /// a narrow one (`min(420px, 90vw)`).
    #[test]
    fn cards_fit_narrow_windows() {
        assert_eq!(Card::Delete.look().widths(1200.), (360., 420.));
        assert_eq!(Card::Delete.look().widths(300.), (300., 300.));
        assert_eq!(Card::ScmConfirm.look().widths(1200.), (420., 420.));
        assert_eq!(Card::ScmConfirm.look().widths(300.), (270., 270.));
        assert_eq!(Card::Conflict.look().widths(-5.), (0., 0.));
    }
}
