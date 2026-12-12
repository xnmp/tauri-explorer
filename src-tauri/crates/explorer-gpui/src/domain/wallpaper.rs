//! Where the window's wallpaper (Background Image, AUD-1) is drawn, and
//! the picture prepared for it.
//!
//! `+page.svelte`'s `.theme-background-layer` is fixed at `inset: -20px`
//! (past the window, so its blur has no faded edge), `background-size:
//! cover`, `background-position: center`, `opacity: var(--bg-opacity)` and
//! `filter: blur(<Wallpaper Blur>px)`. The app root's `backdrop-filter`
//! (Default: `blur(60px)`) blurs it again under the window body; two
//! Gaussian blurs are one of the root-sum-square sigma.
//!
//! GPUI has no filters, so the picture is blurred once, off the UI thread,
//! at no more pixels than the blur leaves: a picture blurred by sigma
//! carries nothing finer, so it is shrunk until the sigma is
//! [`WORK_SIGMA`] pixels and the GPU's linear sampling stretches it back.
//! Scale and sigma are quantised ([`plan`]) so resizing a window re-blurs
//! only at a step, never every frame.

/// `inset: -20px`, in CSS pixels.
pub const BLEED: f32 = 20.0;

/// The sigma a blurred picture is prepared at, past which it is shrunk.
pub const WORK_SIGMA: f32 = 4.0;

/// Steps per octave the prepared picture's scale is quantised to.
const SCALE_STEPS: f32 = 4.0;

/// Steps per pixel the prepared sigma is quantised to.
const SIGMA_STEPS: f32 = 4.0;

/// A rectangle in window pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// The layer's box for a `width` x `height` window at `zoom` (the CSS
/// `zoom` scales its inset).
pub fn layer(width: f32, height: f32, zoom: f32) -> Rect {
    let bleed = BLEED * zoom;
    Rect {
        x: -bleed,
        y: -bleed,
        w: width + 2.0 * bleed,
        h: height + 2.0 * bleed,
    }
}

/// `background-size: cover; background-position: center` of an
/// `image`-sized picture in `layer`: scaled to cover it, centred.
pub fn cover(layer: Rect, image: (u32, u32)) -> Rect {
    let (iw, ih) = (image.0.max(1) as f32, image.1.max(1) as f32);
    let s = (layer.w / iw).max(layer.h / ih);
    let (w, h) = (iw * s, ih * s);
    Rect {
        x: layer.x + (layer.w - w) / 2.0,
        y: layer.y + (layer.h - h) / 2.0,
        w,
        h,
    }
}

/// The wallpaper's total blur in CSS pixels: its own `filter` (only when
/// positive) and the app root's backdrop blur, one Gaussian.
pub fn sigma(wallpaper_blur: f32, app_blur: f32) -> f32 {
    let own = if wallpaper_blur.is_finite() && wallpaper_blur > 0.0 {
        wallpaper_blur
    } else {
        0.0
    };
    let app = if app_blur.is_finite() {
        app_blur.max(0.0)
    } else {
        0.0
    };
    own.hypot(app)
}

/// The picture to prepare: the source scaled to `width` x `height`, then
/// blurred by `sigma` of its own pixels (`sigma_quarters` / 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Plan {
    pub width: u32,
    pub height: u32,
    pub sigma_quarters: u32,
}

impl Plan {
    pub fn sigma(&self) -> f32 {
        self.sigma_quarters as f32 / SIGMA_STEPS
    }
}

/// The plan for an `image`-sized source drawn at `cover_scale` device
/// pixels per source pixel under a blur of `sigma` device pixels. Never
/// more pixels than the source or than the screen shows; under a blur,
/// shrunk until its sigma is [`WORK_SIGMA`].
pub fn plan(image: (u32, u32), cover_scale: f32, sigma: f32) -> Plan {
    let cover_scale = if cover_scale.is_finite() && cover_scale > 0.0 {
        cover_scale
    } else {
        1.0
    };
    let sigma_src = if sigma.is_finite() {
        sigma.max(0.0)
    } else {
        0.0
    } / cover_scale;
    let mut f = cover_scale.min(1.0);
    if sigma_src * f > WORK_SIGMA {
        f = WORK_SIGMA / sigma_src;
    }
    let f = 2f32
        .powf((f.log2() * SCALE_STEPS).round() / SCALE_STEPS)
        .min(1.0);
    let side = |n: u32| ((n.max(1) as f32 * f).round() as u32).max(1);
    Plan {
        width: side(image.0),
        height: side(image.1),
        sigma_quarters: (sigma_src * f * SIGMA_STEPS).round() as u32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_layer_bleeds_twenty_css_pixels_past_the_window() {
        assert_eq!(
            layer(1000.0, 600.0, 1.0),
            Rect {
                x: -20.0,
                y: -20.0,
                w: 1040.0,
                h: 640.0
            }
        );
        assert_eq!(layer(1000.0, 600.0, 1.5).x, -30.0);
    }

    #[test]
    fn cover_fills_the_layer_and_centres_the_overflow() {
        let l = layer(1000.0, 600.0, 1.0);
        // A square picture: the width decides, the height overflows evenly.
        let c = cover(l, (500, 500));
        assert_eq!((c.w, c.h), (1040.0, 1040.0));
        assert_eq!(c.x, -20.0);
        assert_eq!(c.y, -20.0 - (1040.0 - 640.0) / 2.0);
        // A wide panorama: the height decides.
        let c = cover(l, (4000, 500));
        assert_eq!(c.h, 640.0);
        assert!(c.w > l.w);
        assert!(
            (c.x + c.w / 2.0 - (l.x + l.w / 2.0)).abs() < 1e-3,
            "centred"
        );
        // A degenerate picture never divides by zero.
        assert!(cover(l, (0, 0)).w.is_finite());
    }

    #[test]
    fn two_blurs_are_one_root_sum_square_blur_and_bad_values_are_none() {
        assert_eq!(sigma(0.0, 0.0), 0.0);
        assert_eq!(sigma(8.0, 0.0), 8.0);
        assert_eq!(sigma(0.0, 60.0), 60.0);
        assert!((sigma(11.0, 60.0) - 61.0).abs() < 1e-4);
        assert_eq!(sigma(-3.0, 0.0), 0.0);
        assert_eq!(sigma(f32::NAN, f32::INFINITY), 0.0);
    }

    #[test]
    fn a_sharp_picture_keeps_what_the_screen_shows_and_no_more() {
        // Shown at half size: prepared at half size, no blur.
        let p = plan((4000, 2000), 0.5, 0.0);
        assert_eq!((p.width, p.height, p.sigma_quarters), (2000, 1000, 0));
        // Shown enlarged: never more than the source.
        let p = plan((800, 600), 2.5, 0.0);
        assert_eq!((p.width, p.height), (800, 600));
    }

    #[test]
    fn a_blurred_picture_shrinks_until_its_sigma_is_the_work_sigma() {
        // 60 device px of blur over a picture shown 1:1.
        let p = plan((3840, 2160), 1.0, 60.0);
        assert!(p.width < 3840 / 8, "{p:?}");
        let s = p.sigma();
        assert!((WORK_SIGMA * 0.8..=WORK_SIGMA * 1.2).contains(&s), "{p:?}");
        // The blur's share of the picture is kept: sigma over width is
        // 60 / 3840 within the quantisation.
        let share = s / p.width as f32;
        assert!((share / (60.0 / 3840.0) - 1.0).abs() < 0.1, "{p:?}");
        // A small blur keeps the resolution and blurs in source pixels.
        let p = plan((1000, 1000), 1.0, 2.0);
        assert_eq!((p.width, p.sigma_quarters), (1000, 8));
    }

    #[test]
    fn resizing_a_window_a_little_keeps_the_same_plan() {
        let a = plan((3840, 2160), 0.50, 60.0);
        let b = plan((3840, 2160), 0.51, 60.0);
        assert_eq!(a, b);
    }

    #[test]
    fn nonsense_scales_and_sigmas_plan_a_drawable_picture() {
        for p in [
            plan((0, 0), 0.0, f32::NAN),
            plan((10, 10), f32::INFINITY, -1.0),
            plan((1, 100_000), 1e-9, 1e9),
        ] {
            assert!(p.width >= 1 && p.height >= 1, "{p:?}");
        }
    }
}
