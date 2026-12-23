//! A range input as the WebView draws it (backlog `KIT-8`): Settings'
//! `.range-input` is a native `<input type=range>` with `accent-color:
//! var(--accent)` (`SettingsDialog.svelte:764-768`), which WebKitGTK paints
//! with its Adwaita theme: a 6px track, filled in the accent up to a 20px
//! thumb ringed in translucent black (`domain::video_player::range_look`,
//! measured from the video seek bar, `PV-b-P2`, and headless WebKit). The kit's `Slider` (a 6px bar at
//! 20% of its colour, a kit thumb and focus ring) appears nowhere.
//!
//! Behaviour follows WebKit's `RangeInputType`: a press jumps the thumb to
//! the pointer and drags it; Left/Down and Right/Up step by `step`,
//! PageDown/PageUp by a tenth of the range (at least a step), Home/End go
//! to the ends; every value is clamped and aligned to the step. Keyboard
//! focus shows the page's `:focus-visible` outline (2px
//! `--focus-stroke-outer`, inset 2px, `+page.svelte`).

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::base::ElementExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::theme::Rgba;
use crate::domain::video_player::{range_look, RANGE_THUMB};
use crate::ui::theme::{hsla, Tokens};

/// The range's box height: the thumb's side.
pub const HEIGHT: f32 = RANGE_THUMB;

/// A value change, from the pointer or the keyboard.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SliderEvent {
    Change(f32),
}

/// What a range's value range allows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Range {
    pub min: f32,
    pub max: f32,
    pub step: f32,
}

impl Range {
    pub fn new(min: f32, max: f32, step: f32) -> Self {
        let (min, max) = if min.is_finite() && max.is_finite() {
            (min.min(max), max.max(min))
        } else {
            (0.0, 100.0)
        };
        Range { min, max, step }
    }

    /// `StepRange::clampValue`: inside the range, on a step from `min`
    /// (no step, or an unusable one, keeps the value).
    pub fn clamp(&self, v: f32) -> f32 {
        if !v.is_finite() {
            return self.min;
        }
        let v = v.clamp(self.min, self.max);
        if !(self.step.is_finite() && self.step > 0.0) {
            return v;
        }
        let snapped = self.min + ((v - self.min) / self.step).round() * self.step;
        // The last step may overshoot `max` when the span is no multiple
        // of the step; the browser keeps the largest step inside.
        let snapped = if snapped > self.max + f32::EPSILON {
            snapped - self.step
        } else {
            snapped
        };
        snapped.clamp(self.min, self.max)
    }

    /// Where `v` sits along the range, 0..1.
    pub fn fraction(&self, v: f32) -> f32 {
        let span = self.max - self.min;
        if span <= 0.0 {
            return 0.0;
        }
        ((self.clamp(v) - self.min) / span).clamp(0.0, 1.0)
    }

    /// The value under a pointer `x` (design px) along a range `width`
    /// wide: the thumb's centre travels the width less half a thumb at
    /// each end.
    pub fn value_at(&self, x: f32, width: f32) -> f32 {
        let travel = (width - RANGE_THUMB).max(1.0);
        let f = ((x - RANGE_THUMB / 2.0) / travel).clamp(0.0, 1.0);
        self.clamp(self.min + f * (self.max - self.min))
    }

    /// The value a key moves `v` to (`RangeInputType::handleKeydownEvent`,
    /// left to right), or `None` for a key the range does not take.
    pub fn key(&self, key: &str, v: f32) -> Option<f32> {
        let step = if self.step.is_finite() && self.step > 0.0 {
            self.step
        } else {
            (self.max - self.min) / 100.0
        };
        let big = ((self.max - self.min) / 10.0).max(step);
        let to = match key {
            "left" | "down" => v - step,
            "right" | "up" => v + step,
            "pagedown" => v - big,
            "pageup" => v + big,
            "home" => self.min,
            "end" => self.max,
            _ => return None,
        };
        Some(self.clamp(to))
    }
}

/// The paint of a range in a theme (light or dark `color-scheme`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Paint {
    pub track: Rgba,
    pub fill: Rgba,
    pub thumb: Rgba,
    pub thumb_stroke: Rgba,
    pub focus: Rgba,
}

pub fn paint(t: &crate::domain::theme::ThemeTokens) -> Paint {
    let look = range_look(t.dark);
    let rgba = |[r, g, b, a]: [u8; 4]| Rgba(r, g, b, a);
    Paint {
        track: rgba(look.track_fill),
        fill: t.accent,
        thumb: rgba(look.thumb_fill),
        thumb_stroke: rgba(look.thumb_stroke),
        focus: t.focus_stroke,
    }
}

/// A range's rail, its accent fill to the thumb's centre, and the thumb,
/// as WebKitGTK paints `<input type=range>` (`range_look`): the rail spans
/// the whole range (PIX-2 q) and the thumb travels a box one thumb
/// shorter, so it sits whole inside at both ends. `upright` is the video
/// volume's range turned -90° (`rotate(-90deg)`): it runs bottom to top.
/// `fraction` is 0..1 along it, `unit` the zoom (lengths in whole device
/// pixels); `thumb_id` names the thumb.
pub fn range_parts(
    fraction: f32,
    upright: bool,
    unit: f32,
    t: &crate::domain::theme::ThemeTokens,
    thumb_id: &'static str,
) -> [AnyElement; 2] {
    let fraction = if fraction.is_finite() {
        fraction.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let look = range_look(t.dark);
    let p = paint(t);
    let (rail, fill) = (hsla(p.track), hsla(p.fill));
    // Whole device pixels, as the native painter draws them; page zoom
    // scales the thumb, not the track.
    let u = |v: f32| px((v * unit).round());
    let (thumb, thick) = (u(RANGE_THUMB), px(look.track));
    let track = canvas(
        |_, _, _| {},
        move |b, _, window, _| {
            // The fill runs to the thumb's centre, which travels a range
            // one thumb shorter.
            let (rail_box, fill_box) = if upright {
                let x = b.origin.x + (b.size.width - thick) / 2.0;
                let filled = thumb / 2.0 + (b.size.height - thumb).max(px(0.)) * fraction;
                (
                    Bounds::new(point(x, b.origin.y), size(thick, b.size.height)),
                    Bounds::new(point(x, b.bottom() - filled), size(thick, filled)),
                )
            } else {
                let y = b.origin.y + (b.size.height - thick) / 2.0;
                let filled = thumb / 2.0 + (b.size.width - thumb).max(px(0.)) * fraction;
                (
                    Bounds::new(point(b.origin.x, y), size(b.size.width, thick)),
                    Bounds::new(point(b.origin.x, y), size(filled, thick)),
                )
            };
            window.paint_quad(gpui_kit::fill(rail_box, rail).corner_radii(thick / 2.0));
            window.paint_quad(gpui_kit::fill(fill_box, fill).corner_radii(thick / 2.0));
        },
    )
    .absolute()
    .size_full()
    .into_any_element();
    // The ring lies over the page around the disc, not over the disc (a
    // GPUI border blends over its own fill): a ring-coloured circle with
    // the disc inset in it.
    let ring = u(look.thumb_border);
    let knob = div()
        .id(thumb_id)
        .test_support()
        .absolute()
        .size(thumb)
        .rounded_full()
        .bg(hsla(p.thumb_stroke))
        .p(ring)
        .child(div().size_full().rounded_full().bg(hsla(p.thumb)))
        .map(|d| {
            if upright {
                d.left_0().top(relative(1.0 - fraction))
            } else {
                d.top_0().left(relative(fraction))
            }
        });
    let travel = div()
        .absolute()
        .map(|d| {
            if upright {
                d.left_0().right_0().top_0().bottom(thumb)
            } else {
                d.top_0().bottom_0().left_0().right(thumb)
            }
        })
        .child(knob)
        .into_any_element();
    [track, travel]
}

/// One range input: its value and the focus it takes.
pub struct SliderState {
    range: Range,
    value: f32,
    focus: FocusHandle,
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    dragging: bool,
}

impl EventEmitter<SliderEvent> for SliderState {}

impl Focusable for SliderState {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl SliderState {
    pub fn new(range: Range, value: f32, cx: &mut Context<Self>) -> Self {
        SliderState {
            range,
            value: range.clamp(value),
            focus: cx.focus_handle().tab_stop(true),
            bounds: Default::default(),
            dragging: false,
        }
    }

    pub fn value(&self) -> f32 {
        self.value
    }

    /// Shows `v` (a value stored elsewhere), without a change event.
    pub fn set_value(&mut self, v: f32, cx: &mut Context<Self>) {
        let v = self.range.clamp(v);
        if v != self.value {
            self.value = v;
            cx.notify();
        }
    }

    /// The user moved it to `v`: shown and announced when it changed.
    fn commit(&mut self, v: f32, cx: &mut Context<Self>) {
        let v = self.range.clamp(v);
        if v != self.value {
            self.value = v;
            cx.emit(SliderEvent::Change(v));
            cx.notify();
        }
    }

    fn slide_to(&mut self, at: Point<Pixels>, scale: f32, cx: &mut Context<Self>) {
        let Some(b) = self.bounds.get() else {
            return;
        };
        let scale = scale.max(0.01);
        let x = f32::from(at.x - b.origin.x) / scale;
        let width = f32::from(b.size.width) / scale;
        let v = self.range.value_at(x, width);
        self.commit(v, cx);
    }
}

impl Render for SliderState {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tk = Tokens::get(cx);
        let p = paint(&tk.t);
        let fraction = self.range.fraction(self.value);
        let ring = crate::ui::pane::FocusRing::focus_visible(&self.focus, window, cx);
        let scale = tk.scale;
        let bounds = self.bounds.clone();
        let dragging = self.dragging;
        let me = cx.entity().downgrade();
        div()
            .id("slider")
            .test_support()
            .key_context("Slider")
            .track_focus(&self.focus)
            .relative()
            .w_full()
            .h(tk.px(HEIGHT))
            .cursor_pointer()
            .on_prepaint(move |b, _, _| bounds.set(Some(b)))
            .children(range_parts(fraction, false, scale, &tk.t, "slider-thumb"))
            .when(ring, |d| {
                d.child(
                    div()
                        .id("slider-focus-ring")
                        .test_support()
                        .absolute()
                        .inset_0()
                        .border(tk.px(2.))
                        .border_color(hsla(p.focus)),
                )
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    window.prevent_default();
                    this.focus.focus(window, cx);
                    this.dragging = true;
                    this.slide_to(e.position, scale, cx);
                    cx.notify();
                }),
            )
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                let m = &e.keystroke.modifiers;
                if m.control || m.alt || m.platform || m.shift {
                    return;
                }
                if let Some(v) = this.range.key(e.keystroke.key.as_str(), this.value) {
                    cx.stop_propagation();
                    this.commit(v, cx);
                }
            }))
            // A drag follows the pointer past the range until release.
            .when(dragging, |d| {
                d.child(
                    canvas(
                        |_, _, _| {},
                        move |_, _, window, _| {
                            let on_move = me.clone();
                            window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                                if phase == DispatchPhase::Bubble && e.dragging() {
                                    on_move
                                        .update(cx, |this, cx| this.slide_to(e.position, scale, cx))
                                        .ok();
                                }
                            });
                            let on_up = me.clone();
                            window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                                if phase == DispatchPhase::Bubble {
                                    on_up
                                        .update(cx, |this, cx| {
                                            this.dragging = false;
                                            cx.notify();
                                        })
                                        .ok();
                                }
                            });
                        },
                    )
                    .absolute()
                    .size_0(),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::Range;

    #[test]
    fn values_clamp_to_the_range_and_align_to_the_step() {
        let r = Range::new(20., 100., 5.);
        assert_eq!(r.clamp(0.), 20.);
        assert_eq!(r.clamp(1000.), 100.);
        assert_eq!(r.clamp(33.), 35.);
        assert_eq!(r.clamp(32.4), 30.);
        assert_eq!(r.clamp(f32::NAN), 20.);
        assert_eq!(r.clamp(f32::INFINITY), 20.);
        // A span that is no multiple of the step keeps the last step in.
        assert_eq!(Range::new(0., 10., 4.).clamp(10.), 8.);
        // No usable step keeps the value.
        assert_eq!(Range::new(0., 1., 0.).clamp(0.37), 0.37);
        // Inverted bounds are reordered.
        assert_eq!(Range::new(24., 8., 1.).clamp(30.), 24.);
    }

    #[test]
    fn keys_step_page_and_jump_like_webkits_range() {
        let r = Range::new(8., 24., 1.);
        assert_eq!(r.key("right", 12.), Some(13.));
        assert_eq!(r.key("up", 12.), Some(13.));
        assert_eq!(r.key("left", 12.), Some(11.));
        assert_eq!(r.key("down", 12.), Some(11.));
        // A tenth of the range (1.6), aligned to the step.
        assert_eq!(r.key("pageup", 12.), Some(14.));
        assert_eq!(r.key("pagedown", 12.), Some(10.));
        assert_eq!(r.key("home", 12.), Some(8.));
        assert_eq!(r.key("end", 12.), Some(24.));
        assert_eq!(r.key("right", 24.), Some(24.), "held at the end");
        assert_eq!(r.key("left", 8.), Some(8.), "held at the start");
        assert_eq!(r.key("a", 12.), None);
        assert_eq!(r.key("enter", 12.), None);
        // A big step is never smaller than a step.
        assert_eq!(Range::new(0., 20., 5.).key("pageup", 0.), Some(5.));
    }

    #[test]
    fn the_pointer_maps_along_the_thumbs_travel() {
        let r = Range::new(0., 100., 1.);
        assert_eq!(r.value_at(0., 140.), 0.);
        assert_eq!(r.value_at(10., 140.), 0.);
        assert_eq!(r.value_at(70., 140.), 50.);
        assert_eq!(r.value_at(130., 140.), 100.);
        assert_eq!(r.value_at(139., 140.), 100.);
        // A range narrower than its thumb does not divide by zero.
        assert!(r.value_at(5., 10.).is_finite());
        assert_eq!(r.fraction(50.), 0.5);
        assert_eq!(Range::new(5., 5., 1.).fraction(5.), 0.);
    }
}
