//! What a window draws under its body (AUD-1): the wallpaper
//! (`.theme-background-layer`) and the theme's animated canvas
//! (`AnimatedBackground.svelte`), in that order, on the window's base
//! colour. Which of them show, and how, is the layout's
//! (`LayoutTokens::backdrop`); the pictures are `model::wallpaper`'s and
//! the motion is `domain::bg_animation`'s.
//!
//! The wallpaper is decoded and prepared once per path and [`Want`], off
//! the UI thread, in GPUI's asset cache, so windows that want the same
//! picture share one; until a new picture is ready the last one for the
//! same path stays on screen, stretched. The animation asks for a frame
//! only while it runs (the theme names one, motion is allowed and the app
//! root does not blur it away) and the window is visible; a window that
//! comes back into view is redrawn and resumes where it stopped.

use std::sync::Arc;

use gpui_kit::*;

use crate::domain::bg_animation::{Animation, Colors, Frame, Kind};
use crate::domain::layout::Backdrop;
use crate::domain::wallpaper::{self, Want};
use crate::model::wallpaper as model;
use crate::ui::app_state::AppState;
use crate::ui::layout;
use crate::ui::theme::{hsla, Tokens};

/// A wallpaper picture: a wire path and what a window wants of it.
type Key = (String, Want);

/// The asset loader for wallpapers: the prepared picture, or `None` when
/// the file holds none.
enum WallpaperPicture {}

impl Asset for WallpaperPicture {
    type Source = Key;
    type Output = Option<Arc<RenderImage>>;

    #[allow(clippy::manual_async_fn)] // the trait's future must be Send
    fn load(
        (path, want): Key,
        cx: &mut App,
    ) -> impl std::future::Future<Output = Self::Output> + Send + 'static {
        let svg = AppState::get(cx).svg.clone();
        async move {
            let frames = model::load(path, want, svg).await.ok()?;
            Some(Arc::new(RenderImage::new(frames)))
        }
    }
}

/// One window's backdrop.
pub struct BackdropView {
    /// The wallpaper on screen, and what this window asked for last.
    shown: Option<(Key, Arc<RenderImage>)>,
    wanted: Option<Key>,
    /// Current animated-wallpaper frame: `(image.id, frame_index, at_ms)`.
    wallpaper_anim: Option<(ImageId, usize, u64)>,
    animation: Option<Running>,
    _visibility: Subscription,
}

struct Running {
    sim: Animation,
    at_ms: u64,
}

impl BackdropView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let this = cx.entity().downgrade();
        // A window that comes back into view draws, and so resumes.
        let visibility = window.observe_window_visibility(move |_, _, cx| {
            let _ = this.update(cx, |_, cx| cx.notify());
        });
        cx.on_release(|this: &mut Self, cx| {
            for key in this
                .wanted
                .take()
                .into_iter()
                .chain(this.shown.take().map(|(k, _)| k))
            {
                cx.remove_asset::<WallpaperPicture>(&key);
            }
        })
        .detach();
        Self {
            shown: None,
            wanted: None,
            wallpaper_anim: None,
            animation: None,
            _visibility: visibility,
        }
    }

    /// The wallpaper picture this window draws now, if any (tests: a
    /// painted sprite's pixels cannot be read back).
    #[cfg(any(test, feature = "test-support"))]
    pub fn wallpaper_image(&self) -> Option<Arc<RenderImage>> {
        self.shown.as_ref().map(|(_, i)| i.clone())
    }

    /// The frame index of an animated wallpaper drawn last (tests).
    #[cfg(any(test, feature = "test-support"))]
    pub fn wallpaper_frame(&self) -> usize {
        self.wallpaper_anim.map_or(0, |(_, index, _)| index)
    }

    /// Sets what this window asks for and shows, letting go of any
    /// picture it no longer does: the cache drops it (a window still
    /// showing it keeps its own copy) and so does this window's atlas.
    fn hold(
        &mut self,
        wanted: Option<Key>,
        shown: Option<(Key, Arc<RenderImage>)>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let old_wanted = std::mem::replace(&mut self.wanted, wanted);
        let old_shown = std::mem::replace(&mut self.shown, shown);
        if let Some((_, image)) = &old_shown {
            if self
                .shown
                .as_ref()
                .is_none_or(|(_, i)| !Arc::ptr_eq(i, image))
            {
                let _ = window.drop_image(image.clone());
            }
        }
        for key in old_wanted.into_iter().chain(old_shown.map(|(k, _)| k)) {
            if self.wanted.as_ref() != Some(&key)
                && self.shown.as_ref().is_none_or(|(k, _)| *k != key)
            {
                cx.remove_asset::<WallpaperPicture>(&key);
            }
        }
    }

    /// The wallpaper layer for `path`, asking for a new picture when the
    /// window needs one.
    fn wallpaper_layer(
        &mut self,
        path: &str,
        blur: f32,
        bd: &Backdrop,
        zoom: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let viewport = window.viewport_size();
        let layer = wallpaper::layer(f32::from(viewport.width), f32::from(viewport.height), zoom);
        let device = window.scale_factor();
        let key = (
            path.to_string(),
            wallpaper::want(
                layer.w * device,
                layer.h * device,
                wallpaper::sigma(blur, bd.app_blur) * zoom * device,
                bd.app_saturate,
            ),
        );
        // Another window may have let the cache drop what this one shows.
        let shown = match &self.shown {
            Some((k, _)) if *k == key => self.shown.clone(),
            _ => match window.use_asset::<WallpaperPicture>(&key, cx) {
                Some(Some(image)) => Some((key.clone(), image)),
                Some(None) => None,
                // Until it is ready the last picture for this path stays.
                None => self.shown.clone().filter(|((p, _), _)| p == path),
            },
        };
        self.hold(Some(key), shown, window, cx);
        let (_, image) = self.shown.clone()?;
        let frame_count = image.frame_count();
        let frame_index = if frame_count > 1 {
            let now = AppState::clock_ms(cx);
            let (mut index, mut at_ms) = match self.wallpaper_anim {
                Some((id, i, at)) if id == image.id => (i.min(frame_count - 1), at),
                _ => (0, now),
            };
            if bd.motion {
                let delay_ms =
                    (std::time::Duration::from(image.delay(index)).as_millis() as u64).max(16);
                if now.saturating_sub(at_ms) >= delay_ms {
                    index = (index + 1) % frame_count;
                    at_ms = now;
                }
                if window.is_visible() {
                    window.request_animation_frame();
                }
            }
            self.wallpaper_anim = Some((image.id, index, at_ms));
            index
        } else {
            self.wallpaper_anim = None;
            0
        };
        let radii = crate::ui::cutout::window_corners(&layout::tokens(window, cx), window, cx);
        let dims = image.size(frame_index);
        let cover = wallpaper::cover(layer, (dims.width.0 as u32, dims.height.0 as u32));
        Some(
            div()
                .absolute()
                .inset_0()
                .opacity(bd.opacity)
                .child(
                    canvas(
                        |_, _, _| {},
                        move |bounds, _, window, _| {
                            let at = bounds.origin + point(px(cover.x), px(cover.y));
                            let image_bounds = Bounds::new(at, size(px(cover.w), px(cover.h)));
                            let _ = window.paint_image(
                                bounds,
                                image_bounds,
                                radii,
                                image,
                                frame_index,
                                false,
                            );
                        },
                    )
                    .size_full(),
                )
                .into_any_element(),
        )
    }

    /// The animation's frame now, stepping it (or starting it) first.
    fn animation_frame(
        &mut self,
        kind: Kind,
        colors: Colors,
        width: f32,
        height: f32,
        cx: &App,
    ) -> Frame {
        let now = AppState::clock_ms(cx);
        match &mut self.animation {
            Some(run) if run.sim.kind == kind && run.sim.colors == colors => {
                run.sim
                    .step(now.saturating_sub(run.at_ms) as f64, width, height);
                run.at_ms = now;
            }
            // A theme change starts afresh (`$effect` on the theme id).
            slot => {
                *slot = Some(Running {
                    sim: Animation::start(kind, colors, width, height, now),
                    at_ms: now,
                })
            }
        }
        self.animation
            .as_ref()
            .map(|r| r.sim.frame())
            .unwrap_or_default()
    }
}

/// Paints `frame` (CSS pixels) at `zoom` from `origin`, applying the app
/// root's `saturate()` backdrop filter.
fn paint_frame(
    frame: &Frame,
    origin: Point<Pixels>,
    zoom: f32,
    saturate: f32,
    window: &mut Window,
) {
    let at = |p: (f32, f32)| origin + point(px(p.0 * zoom), px(p.1 * zoom));
    for line in &frame.lines {
        let mut path = PathBuilder::stroke(px(line.width * zoom));
        path.move_to(at(line.from));
        path.line_to(at(line.to));
        if let Ok(path) = path.build() {
            window.paint_path(path, hsla(wallpaper::saturate_rgba(line.color, saturate)));
        }
    }
    for dot in &frame.dots {
        let r = dot.radius * zoom;
        let c = at(dot.center);
        let bounds = Bounds::new(c - point(px(r), px(r)), size(px(2.0 * r), px(2.0 * r)));
        window.paint_quad(
            fill(bounds, hsla(wallpaper::saturate_rgba(dot.color, saturate))).corner_radii(px(r)),
        );
    }
}

impl Render for BackdropView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lt = layout::tokens(window, cx);
        let bd = lt.backdrop.clone();
        let zoom = Tokens::get(cx).scale;
        let settings = &AppState::get(cx).settings;
        let (path, blur) = (
            settings.background_image.trim().to_string(),
            settings.background_blur as f32,
        );
        let wallpaper = if bd.wallpaper && !path.is_empty() {
            self.wallpaper_layer(&path, blur, &bd, zoom, window, cx)
        } else {
            self.wallpaper_anim = None;
            self.hold(None, None, window, cx);
            None
        };
        let saturate = bd.app_saturate;
        let animation = match bd.animation {
            Some((kind, colors)) if bd.motion => {
                let viewport = window.viewport_size();
                let (w, h) = (
                    f32::from(viewport.width) / zoom,
                    f32::from(viewport.height) / zoom,
                );
                let frame = self.animation_frame(kind, colors, w, h, cx);
                // `document.hidden` pauses the WebView's loop.
                if window.is_visible() {
                    window.request_animation_frame();
                }
                Some(
                    canvas(
                        |_, _, _| {},
                        move |bounds, _, window, _| {
                            paint_frame(&frame, bounds.origin, zoom, saturate, window)
                        },
                    )
                    .absolute()
                    .inset_0(),
                )
            }
            // Turning reduced motion on mid-run freezes the running canvas's
            // last frame without stepping or requesting frames, as the
            // WebView's `stopAnimation()` leaves the canvas painted (`AUD-1b`).
            // Starting under reduced motion (or switching theme under it)
            // draws nothing.
            Some((kind, colors)) => match &self.animation {
                Some(run) if run.sim.kind == kind && run.sim.colors == colors => {
                    let frame = run.sim.frame();
                    Some(
                        canvas(
                            |_, _, _| {},
                            move |bounds, _, window, _| {
                                paint_frame(&frame, bounds.origin, zoom, saturate, window)
                            },
                        )
                        .absolute()
                        .inset_0(),
                    )
                }
                _ => {
                    self.animation = None;
                    None
                }
            },
            None => {
                self.animation = None;
                None
            }
        };
        div()
            .absolute()
            .inset_0()
            .children(wallpaper)
            .children(animation)
    }
}
