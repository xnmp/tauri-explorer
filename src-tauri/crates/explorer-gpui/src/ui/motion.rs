//! Entrance and state animations (backlog `AUD-7`), the WebView's CSS
//! keyframes over GPUI's `with_animation`, the one mechanism the shell
//! animates with (the toasts, `ui::spinner`). It holds a one-shot
//! animation at its end state under reduced motion (`App::reduce_motion`),
//! as the WebView's `prefers-reduced-motion` rules drop theirs. GPUI has no
//! element transforms, so moves go through offsets (`top`, `left`, a
//! margin) and a `scale()` is left out.

use std::time::Duration;

use gpui_kit::*;

/// Runs `animate` once over `duration` on the WebView's entrance curve
/// (`toastIn`, `menuReveal`, `slideUp`, `fadeIn`, `filterIn`:
/// `cubic-bezier(0, 0, 0, 1)`, a quint ease-out), `id` unique among its
/// siblings; the element starts again when it is drawn anew.
pub fn enter<E: IntoElement + 'static>(
    el: E,
    id: impl Into<ElementId>,
    duration: Duration,
    animate: impl Fn(E, f32) -> E + 'static,
) -> AnimationElement<E> {
    el.with_animation(
        id,
        Animation::new(duration).with_easing(ease_out_quint()),
        animate,
    )
}

/// `ContextMenu.svelte`'s `menuReveal`: 140ms.
pub const MENU_REVEAL: Duration = Duration::from_millis(140);
/// `menuReveal`'s `margin-top: -6px` at its start.
pub const MENU_DROP: f32 = 6.;
/// `menuReveal` ends at `clip-path: inset(-40px)`, outset so the flyout
/// shadow is not clipped in its last frames.
const MENU_REVEAL_OUTSET: f32 = 40.;

/// The part of `bounds` `menuReveal` shows at `t` (0..1, eased): its
/// `clip-path` runs from `inset(0 0 100% 0)` to `inset(-40px)`, each edge
/// interpolated, so the box opens downward from its top edge while the
/// clip grows out to the shadow. `None` once it is done (no clip).
pub fn reveal_mask(bounds: Bounds<Pixels>, t: f32) -> Option<Bounds<Pixels>> {
    if !t.is_finite() || t >= 1. {
        return None;
    }
    let t = t.max(0.);
    let out = px(MENU_REVEAL_OUTSET * t);
    let height = bounds.size.height * t + out * 2.;
    Some(Bounds {
        origin: point(bounds.origin.x - out, bounds.origin.y - out),
        size: size(bounds.size.width + out * 2., height),
    })
}

/// How far above its place the revealed box sits at `t`: `menuReveal`'s
/// `margin-top` from `-drop` to 0.
pub fn reveal_lift(t: f32, drop: Pixels) -> Pixels {
    if t.is_finite() {
        drop * -(1. - t.clamp(0., 1.))
    } else {
        px(0.)
    }
}

/// The context menu (or its submenu) entering: the box opens downward
/// from its top edge ([`reveal_mask`]) while it drops `drop` (6px at the
/// window's zoom) into place ([`reveal_lift`]). `key` tells one opening
/// from the next.
pub fn reveal(menu: impl IntoElement, key: impl Into<ElementId>, drop: Pixels) -> AnyElement {
    let clipped = crate::ui::clip::Clipped {
        child: menu.into_any_element(),
        mask: Default::default(),
        painted: Default::default(),
        shift: None,
        reveal: Some((0., drop)),
    };
    enter(clipped, key, MENU_REVEAL, move |mut c, t| {
        c.reveal = Some((t, drop));
        c
    })
    .into_any_element()
}

/// `modal.css`'s `modal-shake`: 300ms `ease-out`.
pub const SHAKE: Duration = Duration::from_millis(300);

/// `modal-shake`'s offset at `t` (0..1, linear time): 0, -4, 4, -4, 4, 0
/// px at 0, 20, 40, 60, 80 and 100%, each step on CSS `ease-out`, which
/// a keyframe animation applies per step.
pub fn shake_offset(t: f32) -> f32 {
    const STOPS: [f32; 6] = [0., -4., 4., -4., 4., 0.];
    if !t.is_finite() || t <= 0. || t >= 1. {
        return 0.;
    }
    let at = t * 5.;
    let step = (at.floor() as usize).min(4);
    let local = crate::domain::easing::ease_out(at - step as f32);
    STOPS[step] + (STOPS[step + 1] - STOPS[step]) * local
}

/// An error message's shake as it appears (`.modal-card .error-message`),
/// `unit` the window's zoomed pixel (`Tokens::px(1.)`).
pub fn shake<E: Styled + IntoElement + 'static>(
    el: E,
    id: impl Into<ElementId>,
    unit: Pixels,
) -> AnimationElement<E> {
    el.with_animation(id, Animation::new(SHAKE), move |el, t| {
        el.relative().left(unit * shake_offset(t))
    })
}

/// `FileList.svelte`'s `fadeIn` on the empty, error and drive-gone states:
/// 300ms (its `scale(0.95)` start has no GPUI counterpart).
pub const STATUS_FADE: Duration = Duration::from_millis(300);
/// `ProgressDialog.svelte`'s `slideUp`: 200ms, rising 20px.
pub const PANEL_RISE: Duration = Duration::from_millis(200);
pub const PANEL_RISE_BY: f32 = 20.;
/// `FilterBar.svelte`'s `filterIn`: a 150ms fade.
pub const FILTER_FADE: Duration = Duration::from_millis(150);

/// Fades `el` in over `duration`.
pub fn fade_in<E: Styled + IntoElement + 'static>(
    el: E,
    id: impl Into<ElementId>,
    duration: Duration,
) -> AnimationElement<E> {
    enter(el, id, duration, |el, t| el.opacity(t))
}

/// [`fade_in`] for a state that has been shown `elapsed` already: drawn
/// anew after its fade (a tab shown again), it is whole at once.
pub fn fade_in_after<E: Styled + IntoElement + 'static>(
    el: E,
    id: impl Into<ElementId>,
    duration: Duration,
    elapsed: Duration,
) -> AnyElement {
    if elapsed >= duration {
        el.into_any_element()
    } else {
        fade_in(el, id, duration).into_any_element()
    }
}

/// `ThumbnailImage.svelte`'s `.thumbnail-full { transition: opacity 150ms
/// ease }`.
pub const THUMB_FADE: Duration = Duration::from_millis(150);

/// A thumbnail that landed `landed_ago`: one that has just loaded fades in
/// on CSS `ease`; one drawn again later (a cache hit, a tab shown again, a
/// row scrolled back) is whole at once, as the WebView skips the fade for
/// a cached thumbnail (#259).
pub fn thumbnail_in<E: Styled + IntoElement + 'static>(
    el: E,
    id: impl Into<ElementId>,
    landed_ago: Duration,
) -> AnyElement {
    if landed_ago >= THUMB_FADE {
        return el.into_any_element();
    }
    el.with_animation(
        id,
        Animation::new(THUMB_FADE).with_easing(crate::domain::easing::ease),
        |el, t| el.opacity(t),
    )
    .into_any_element()
}

/// A repeating keyframe pulse on opacity: `rest` at 0% and 100%, `peak` at
/// 50%, each half on CSS `ease-in-out`, every `period`. It starts after
/// `delay`, drawn whole until then (`animation-delay` without a fill
/// mode). Under reduced motion it holds at `rest`. It requests frames only
/// while it is drawn.
pub fn pulse<E: Styled + IntoElement + 'static>(
    el: E,
    id: impl Into<ElementId>,
    period: Duration,
    delay: Duration,
    rest: f32,
    peak: f32,
) -> AnimationElement<E> {
    let half =
        |t: f32| crate::domain::easing::ease_in_out(if t < 0.5 { t * 2. } else { (1. - t) * 2. });
    let beat = Animation::new(period).repeat().with_easing(half);
    let delayed = !delay.is_zero();
    let chain = if delayed {
        vec![Animation::new(delay), beat]
    } else {
        vec![beat]
    };
    el.with_animations(id, chain, move |el, ix, v| {
        if delayed && ix == 0 {
            el
        } else {
            el.opacity(rest + (peak - rest) * v)
        }
    })
}

/// `--transition-fast` (`80ms cubic-bezier(0.25, 0.1, 0.25, 1)`) as a
/// critically damped spring that settles (to 1%) in 80ms and is about 84%
/// of the way at 40ms (CSS `ease`: 80%).
const TRANSITION_FAST: SpringConfig = SpringConfig::new(83. * 83., 2. * 83., 1.);

/// A CSS transition between two states: `animate` gets 0 (off) to 1 (on).
/// Unlike [`enter`], it does not play when the element is first drawn (a
/// tab shown again, a panel opened): a change of `on` while it is drawn
/// moves it there over `--transition-fast`, and a change mid-way turns
/// back from where it stands, as CSS does. GPUI's spring element
/// (`with_spring`, the vendored animation module's retargetable
/// counterpart of `with_animation`) keeps that state under `id` and snaps
/// under reduced motion.
pub fn transition<E: IntoElement + 'static>(
    el: E,
    id: impl Into<ElementId>,
    on: bool,
    animate: impl FnOnce(E, f32) -> E + 'static,
) -> SpringAnimationElement<E> {
    el.with_spring(
        id,
        SpringAnimation::new(TRANSITION_FAST)
            .to(on)
            .with_epsilon(0.01),
        move |el, phase| animate(el, phase.0.clamp(0., 1.)),
    )
}

/// `FilesSidebarView.svelte`'s and `ScmSection.svelte`'s `.chevron`: the
/// WebView's right chevron (`M4 3L7 6L4 9` in a 12-unit box, `stroke`
/// wide) drawn `side` square in `color`, turned 90° to point down while
/// `open` (`.chevron.expanded { transform: rotate(90deg) }`), turning over
/// `--transition-fast` when it changes ([`transition`]). An `svg()` turns
/// its painted sprite without changing layout or hit testing, as a CSS
/// transform does.
pub fn chevron(
    id: impl Into<ElementId>,
    open: bool,
    side: Pixels,
    stroke: f32,
    color: Hsla,
) -> AnyElement {
    let markup = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="12" height="12" viewBox="0 0 12 12" fill="none"><path d="M4 3L7 6L4 9" stroke="black" stroke-width="{stroke}" stroke-linecap="round" stroke-linejoin="round"/></svg>"#
    );
    let glyph = svg()
        .data(markup.as_bytes())
        .flex_none()
        .size(side)
        .text_color(color);
    transition(glyph, id, open, |glyph, t| {
        glyph.with_transformation(Transformation::rotate(radians(
            t * std::f32::consts::FRAC_PI_2,
        )))
    })
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{reveal_lift, reveal_mask, shake_offset};
    use gpui_kit::{point, px, size, Bounds};

    #[test]
    fn the_reveal_opens_downward_and_ends_unclipped() {
        let b = Bounds {
            origin: point(px(100.), px(50.)),
            size: size(px(220.), px(300.)),
        };
        assert_eq!(
            reveal_mask(b, 0.),
            Some(Bounds {
                origin: b.origin,
                size: size(px(220.), px(0.)),
            })
        );
        let half = reveal_mask(b, 0.5).unwrap();
        assert_eq!(half.origin, point(px(80.), px(30.)));
        assert_eq!(half.size, size(px(260.), px(190.)));
        assert_eq!(reveal_mask(b, 1.), None);
        assert_eq!(reveal_mask(b, f32::NAN), None);
        assert_eq!(reveal_mask(b, -1.), reveal_mask(b, 0.));
        assert_eq!(reveal_lift(0., px(6.)), px(-6.));
        assert_eq!(reveal_lift(0.5, px(6.)), px(-3.));
        assert_eq!(reveal_lift(1., px(6.)), px(0.));
        assert_eq!(reveal_lift(f32::NAN, px(6.)), px(0.));
    }

    #[test]
    fn the_shake_swings_four_px_each_way_and_settles() {
        let near = |t: f32, want: f32| {
            let got = shake_offset(t);
            assert!((got - want).abs() < 0.01, "{t}: {got}");
        };
        near(0., 0.);
        near(0.2, -4.);
        near(0.4, 4.);
        near(0.6, -4.);
        near(0.8, 4.);
        near(1., 0.);
        assert_eq!(shake_offset(f32::NAN), 0.);
        let mid = shake_offset(0.1);
        assert!(mid < 0. && mid > -4., "{mid}");
        for i in 0..=100 {
            assert!(shake_offset(i as f32 / 100.).abs() <= 4.);
        }
    }
}
