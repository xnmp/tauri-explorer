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
//! A window asks for its picture by [`Want`], quantised so resizing a
//! window re-blurs only at a step, never every frame, and windows of
//! nearly one size share one picture.

/// `inset: -20px`, in CSS pixels.
pub const BLEED: f32 = 20.0;

/// The sigma a blurred picture is prepared at, past which it is shrunk.
pub const WORK_SIGMA: f32 = 4.0;

/// Steps per octave a wanted size, and per pixel a wanted blur, is
/// quantised to.
const STEPS: f32 = 4.0;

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
    wallpaper_blur.max(0.0).hypot(app_blur.max(0.0))
}

/// What a window asks of its wallpaper: the layer's size in device
/// pixels and the blur over it, quantised to a quarter octave and a
/// quarter pixel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Want {
    width_step: i32,
    height_step: i32,
    sigma_quarters: u32,
}

/// The [`Want`] for a `width` x `height` layer under a blur of `sigma`, all
/// in device pixels.
pub fn want(width: f32, height: f32, sigma: f32) -> Want {
    let step = |n: f32| (n.max(1.0).log2() * STEPS).round() as i32;
    Want {
        width_step: step(width),
        height_step: step(height),
        sigma_quarters: (sigma.max(0.0) * STEPS).round() as u32,
    }
}

/// The picture to prepare from a decoded source: its size, and the blur in
/// its own pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Plan {
    pub width: u32,
    pub height: u32,
    pub sigma: f32,
}

impl Want {
    /// The plan for a `source`-sized picture covering the wanted layer:
    /// never more pixels than the source or than the layer shows, and
    /// under a blur, shrunk until its sigma is [`WORK_SIGMA`].
    pub fn plan(&self, source: (u32, u32)) -> Plan {
        let unstep = |s: i32| 2f32.powf(s as f32 / STEPS);
        let (sw, sh) = (source.0.max(1) as f32, source.1.max(1) as f32);
        let cover = (unstep(self.width_step) / sw).max(unstep(self.height_step) / sh);
        let sigma = self.sigma_quarters as f32 / STEPS / cover;
        let f = cover.min(1.0).min(WORK_SIGMA / sigma);
        let side = |n: f32| ((n * f).round() as u32).max(1);
        Plan {
            width: side(sw),
            height: side(sh),
            sigma: sigma * f,
        }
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
    fn two_blurs_are_one_root_sum_square_blur() {
        assert_eq!(sigma(0.0, 0.0), 0.0);
        assert_eq!(sigma(8.0, 0.0), 8.0);
        assert_eq!(sigma(0.0, 60.0), 60.0);
        assert!((sigma(11.0, 60.0) - 61.0).abs() < 1e-4);
        assert_eq!(sigma(-3.0, 0.0), 0.0);
    }

    #[test]
    fn a_sharp_picture_keeps_what_the_screen_shows_and_no_more() {
        // Shown at half size: prepared at half size, no blur.
        let p = want(2048.0, 1024.0, 0.0).plan((4096, 2048));
        assert_eq!(
            p,
            Plan {
                width: 2048,
                height: 1024,
                sigma: 0.0
            }
        );
        // Shown enlarged: never more than the source.
        let p = want(2048.0, 2048.0, 0.0).plan((800, 600));
        assert_eq!((p.width, p.height), (800, 600));
    }

    #[test]
    fn a_blurred_picture_shrinks_until_its_sigma_is_the_work_sigma() {
        // 64 device px of blur over a picture shown 1:1: a sixteenth of
        // the pixels each way, the blur's share of the picture kept.
        let p = want(4096.0, 2048.0, 64.0).plan((4096, 2048));
        assert_eq!(
            p,
            Plan {
                width: 256,
                height: 128,
                sigma: WORK_SIGMA
            }
        );
        // A small blur keeps the resolution and blurs in source pixels.
        let p = want(1024.0, 1024.0, 2.0).plan((1024, 1024));
        assert_eq!(
            p,
            Plan {
                width: 1024,
                height: 1024,
                sigma: 2.0
            }
        );
    }

    #[test]
    fn resizing_a_window_a_little_keeps_the_same_want() {
        assert_eq!(want(1000.0, 600.0, 60.0), want(1010.0, 605.0, 60.0));
        assert_ne!(want(1000.0, 600.0, 60.0), want(1400.0, 600.0, 60.0));
    }

    #[test]
    fn a_degenerate_want_still_prepares_a_pixel() {
        let p = want(f32::NAN, 0.0, 1e9).plan((1, 100_000));
        assert_eq!(p.width, 1);
        assert!(p.sigma.is_finite());
    }
}
