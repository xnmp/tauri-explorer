//! What a window draws under its body (AUD-1): the wallpaper
//! (`.theme-background-layer`) and the theme's animated canvas
//! (`AnimatedBackground.svelte`), in that order, on the window's base
//! colour. Which of them show, and how, is the layout's
//! (`LayoutTokens::backdrop`); the pictures are `model::wallpaper`'s and
//! the motion is `domain::bg_animation`'s.
//!
//! The wallpaper is decoded once per path and prepared once per plan, off
//! the UI thread; until a new plan is ready the last picture for the same
//! path stays on screen, stretched. The animation asks for a frame only
//! while it runs (the theme names one, motion is allowed and the app root
//! does not blur it away) and the window is visible; a window that comes
//! back into view is redrawn and resumes where it stopped.

use std::sync::Arc;

use gpui_kit::*;

use crate::domain::bg_animation::{Animation, Colors, Frame, Kind};
use crate::domain::layout::Backdrop;
use crate::domain::wallpaper::{self, Plan};
use crate::model::wallpaper::{self as model, Bitmap};
use crate::ui::app_state::AppState;
use crate::ui::layout;
use crate::ui::theme::{hsla, Tokens};

/// One window's backdrop.
pub struct BackdropView {
    wallpaper: Wallpaper,
    animation: Option<Running>,
    _visibility: Subscription,
}

#[derive(Default)]
struct Wallpaper {
    /// The decoded picture for a path, or `None` when it cannot be drawn.
    source: Option<(String, Option<Arc<Bitmap>>)>,
    decoding: Option<(String, Task<()>)>,
    /// The picture on screen: its path, plan and image.
    shown: Option<(String, Plan, Arc<RenderImage>)>,
    preparing: Option<((String, Plan), Task<()>)>,
}

struct Running {
    kind: Kind,
    colors: Colors,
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
        Self {
            wallpaper: Wallpaper::default(),
            animation: None,
            _visibility: visibility,
        }
    }

    /// The wallpaper picture this window draws now, if any (tests).
    pub fn wallpaper_image(&self) -> Option<Arc<RenderImage>> {
        self.wallpaper.shown.as_ref().map(|(_, _, i)| i.clone())
    }

    /// Forgets the wallpaper: its source, any work on it, and the picture
    /// on screen, which leaves the atlas.
    fn hide_wallpaper(&mut self, window: &mut Window) {
        if let Some((_, _, image)) = std::mem::take(&mut self.wallpaper).shown {
            let _ = window.drop_image(image);
        }
    }

    /// The wallpaper layer for `path`, starting its decode or preparation
    /// when the window needs a new picture.
    fn wallpaper_layer(
        &mut self,
        path: &str,
        blur: f32,
        bd: &Backdrop,
        zoom: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let w = &self.wallpaper;
        let other = |p: &String| p != path;
        if w.shown.as_ref().is_some_and(|(p, ..)| other(p))
            || w.source.as_ref().is_some_and(|(p, _)| other(p))
        {
            self.hide_wallpaper(window);
        }
        let w = &mut self.wallpaper;
        let source = match &w.source {
            Some((p, source)) if p == path => source.clone(),
            _ => {
                if w.decoding.as_ref().is_none_or(|(p, _)| p != path) {
                    let svg = AppState::get(cx).svg.clone();
                    let (wire, owned) = (path.to_string(), path.to_string());
                    let task = cx.spawn(async move |this, cx| {
                        let decoded = cx
                            .background_spawn(model::decode(wire, svg))
                            .await
                            .ok()
                            .map(Arc::new);
                        let _ = this.update(cx, |this, cx| {
                            this.wallpaper.decoding = None;
                            this.wallpaper.source = Some((owned, decoded));
                            cx.notify();
                        });
                    });
                    w.decoding = Some((path.to_string(), task));
                }
                None
            }
        };
        let source = source?;
        let viewport = window.viewport_size();
        let (vw, vh) = (f32::from(viewport.width), f32::from(viewport.height));
        let dims = source.dimensions();
        let cover = wallpaper::cover(wallpaper::layer(vw, vh, zoom), dims);
        let device = window.scale_factor();
        let plan = wallpaper::plan(
            dims,
            cover.w / dims.0.max(1) as f32 * device,
            wallpaper::sigma(blur, bd.app_blur) * zoom * device,
        );
        let current = w
            .shown
            .as_ref()
            .is_some_and(|(p, shown, _)| p == path && *shown == plan);
        let pending = w
            .preparing
            .as_ref()
            .is_some_and(|((p, planned), _)| p == path && *planned == plan);
        if !current && !pending {
            let owned = path.to_string();
            let task = cx.spawn_in(window, async move |this, cx| {
                let image = cx
                    .background_spawn(async move {
                        let prepared = model::prepare(&source, plan);
                        Arc::new(RenderImage::new([image::Frame::new(prepared)]))
                    })
                    .await;
                let _ = this.update_in(cx, |this, window, cx| {
                    this.wallpaper.preparing = None;
                    if let Some((_, _, old)) = this.wallpaper.shown.replace((owned, plan, image)) {
                        let _ = window.drop_image(old);
                    }
                    cx.notify();
                });
            });
            w.preparing = Some(((path.to_string(), plan), task));
        }
        let (_, _, image) = w.shown.clone()?;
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
                                Corners::default(),
                                image,
                                0,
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
            Some(run) if run.kind == kind && run.colors == colors => {
                run.sim
                    .step(now.saturating_sub(run.at_ms) as f64, width, height);
                run.at_ms = now;
            }
            // A theme change starts afresh (`$effect` on the theme id).
            slot => {
                *slot = Some(Running {
                    kind,
                    colors,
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

/// Paints `frame` (CSS pixels) at `zoom` from `origin`.
fn paint_frame(frame: &Frame, origin: Point<Pixels>, zoom: f32, window: &mut Window) {
    let at = |p: (f32, f32)| origin + point(px(p.0 * zoom), px(p.1 * zoom));
    for line in &frame.lines {
        let mut path = PathBuilder::stroke(px(line.width * zoom));
        path.move_to(at(line.from));
        path.line_to(at(line.to));
        if let Ok(path) = path.build() {
            window.paint_path(path, hsla(line.color));
        }
    }
    for dot in &frame.dots {
        let r = dot.radius * zoom;
        let c = at(dot.center);
        let bounds = Bounds::new(c - point(px(r), px(r)), size(px(2.0 * r), px(2.0 * r)));
        window.paint_quad(fill(bounds, hsla(dot.color)).corner_radii(px(r)));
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
            self.hide_wallpaper(window);
            None
        };
        let animation = match bd.animation {
            Some((kind, colors)) => {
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
                            paint_frame(&frame, bounds.origin, zoom, window)
                        },
                    )
                    .absolute()
                    .inset_0(),
                )
            }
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
