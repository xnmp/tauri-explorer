//! A picture in the preview: placed, zoomed, panned, and what a click on it
//! or beside it does.

use super::*;

impl PreviewView {
    pub(super) fn render_image(
        &self,
        path: &str,
        pixels: Option<(u32, u32)>,
        tk: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // Fullscreen zooms about the area's centre and pans (#236).
        let view = if self.fullscreen {
            self.zoom
        } else {
            ZoomView::default()
        };
        let docked_area = self.docked_area.clone();
        let measured_scale = self.image_scale.clone();
        let measured_center = self.image_center.clone();
        // `.preview-image-container`: 20px padding docked, none fullscreen.
        let fullscreen = self.fullscreen;
        let inset = if fullscreen { px(0.) } else { tk.px(20.) };
        // Natural size is in device-independent pixels at 100% zoom. The
        // fullscreen pane cancels the app zoom (`.preview-pane.fullscreen
        // { zoom: calc(1 / var(--app-zoom)) }`), so there a picture's
        // natural size, its pans and the checkerboard are unscaled.
        let scale = if fullscreen { 1.0 } else { tk.scale };
        let natural = pixels.map(|(pw, ph)| (pw as f32 * scale, ph as f32 * scale));
        let failed = (tk.c(|t| t.text_tertiary), tk.text_px(13.));
        let (backdrop_cursor, picture_cursor) = image_cursors(
            fullscreen,
            self.is_card(),
            view.is_zoomed(),
            self.drag.is_some(),
        );
        let picture = img(picture::source(path))
            .object_fit(ObjectFit::Contain)
            // The header passed but the decode did not (a broken body, a
            // budget only the decode can see).
            .with_fallback(move || {
                div()
                    .id("preview-image-error")
                    .test_support()
                    .aria_label("Cannot preview image")
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(failed.1)
                    .text_color(failed.0)
                    .child("Cannot preview image")
                    .into_any_element()
            })
            .id("preview-image")
            .test_support()
            // `.preview-image`: `--radius-sm` and `--shadow-card` docked,
            // square fullscreen.
            .when(!fullscreen && tk.bevel.is_none(), |d| {
                d.rounded(tk.radius(crate::ui::settings::RADIUS_SM))
                    .shadow(vec![
                        BoxShadow {
                            color: hsla(0., 0., 0., 0.06),
                            offset: point(px(0.), tk.px(1.)),
                            blur_radius: tk.px(3.),
                            spread_radius: px(0.),
                            inset: false,
                        },
                        BoxShadow {
                            color: hsla(0., 0., 0., 0.04),
                            offset: point(px(0.), px(0.)),
                            blur_radius: tk.px(1.),
                            spread_radius: px(0.),
                            inset: false,
                        },
                    ])
            })
            .cursor(picture_cursor)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, _, _| {
                    if this.fullscreen && this.zoom.is_zoomed() {
                        this.drag = Some(e.position);
                    }
                }),
            )
            // Large already, the click is the area's (below).
            .when(!fullscreen, |d| {
                d.on_click(cx.listener(|this, _, w, cx| {
                    cx.stop_propagation();
                    this.set_fullscreen(true, w, cx);
                }))
            });
        // The picture is sized from the area this frame lays out, never a
        // previous frame's (`fit.rs`): it hugs the visible picture, so only
        // the picture takes the click (#1078).
        let picture = fit::fit_to_bounds(move |area, window, _| {
            measured_scale.set(window.scale_factor());
            measured_center.set(area.center());
            if !fullscreen {
                docked_area.set(area.size);
            }
            let place = image_zoom::placement(
                natural,
                (f32::from(area.size.width), f32::from(area.size.height)),
                view,
                scale,
            );
            let origin = area.origin + point(px(place.x), px(place.y));
            let picture = picture.w(px(place.width)).h(px(place.height));
            (origin, picture.into_any_element())
        })
        .absolute()
        .size_full();
        // The checkerboard behind the picture (transparency shows through),
        // over the whole media area, padding included.
        let checker = canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let s = tk_scale(scale);
                let fill: Hsla = gpui_kit::Rgba {
                    r: 1.,
                    g: 1.,
                    b: 1.,
                    a: 0.03,
                }
                .into();
                let (bw, bh) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    for [x, y, w, h] in preview::checker_squares(bw, bh, s) {
                        window.paint_quad(gpui_kit::fill(
                            Bounds::new(bounds.origin + point(px(x), px(y)), size(px(w), px(h))),
                            fill,
                        ));
                    }
                });
            },
        )
        .absolute()
        .size_full();
        div()
            .id("preview-checker")
            .test_support()
            .relative()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .when_some(backdrop_cursor, |d, cursor| d.cursor(cursor))
            // Full screen, a click at fit goes back to the pane, on the
            // picture or around it (#2593). The second of a double click on
            // the docked picture must not, nor a drag's release. In the
            // large card it fills the window instead (#2616). None goes on to
            // the content, whose double click leaves full screen.
            .when(fullscreen, |d| {
                d.on_click(cx.listener(|this, e: &ClickEvent, w, cx| {
                    let dragged = matches!(e, ClickEvent::Mouse(e) if {
                        let by = e.up.position - e.down.position;
                        image_zoom::exceeds_drag_slop(by.x.into(), by.y.into())
                    });
                    cx.stop_propagation();
                    let once = e.click_count() == 1 && !dragged;
                    if once && !this.zoom.is_zoomed() {
                        this.toggle_fill(w, cx);
                    }
                }))
            })
            .child(checker)
            .child(
                div()
                    .id("preview-image-area")
                    .test_support()
                    .absolute()
                    .top(inset)
                    .left(inset)
                    .right(inset)
                    .bottom(inset)
                    .overflow_hidden()
                    .on_scroll(cx.listener(move |this, e: &ScrollEvent, _, cx| {
                        // Ctrl+wheel zooms at the cursor (fullscreen only).
                        if !this.fullscreen || !e.modifiers.control {
                            return;
                        }
                        let dy = f32::from(e.delta.pixel_delta(px(20.)).y);
                        if dy == 0.0 {
                            return;
                        }
                        let c = this.image_center.get();
                        let anchor = image_zoom::Point::new(
                            f32::from(e.position.x - c.x) / scale,
                            f32::from(e.position.y - c.y) / scale,
                        );
                        let zoom = image_zoom::wheel_zoom(this.zoom.zoom, dy);
                        this.zoom = image_zoom::zoom_around(this.zoom, zoom, anchor);
                        cx.stop_propagation();
                        cx.notify();
                    }))
                    .on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, _, cx| {
                        let Some(last) = this.drag else {
                            return;
                        };
                        if e.pressed_button != Some(MouseButton::Left) {
                            this.drag = None;
                            return;
                        }
                        let delta = image_zoom::Point::new(
                            f32::from(e.position.x - last.x) / scale,
                            f32::from(e.position.y - last.y) / scale,
                        );
                        this.zoom = image_zoom::pan_by(this.zoom, delta);
                        this.drag = Some(e.position);
                        cx.notify();
                    }))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _: &MouseUpEvent, _, _| {
                            this.drag = None;
                        }),
                    )
                    .child(picture),
            )
            .when(fullscreen, |d| d.child(zoom_pill(view.zoom)))
            .into_any_element()
    }
}

/// The image surface's cursors: the backdrop's, if it has its own, and the
/// picture's. Docked, the picture zooms in (opens full screen); full screen,
/// the backdrop zooms out (goes back) and so does the picture, though at fit
/// it shows it can be zoomed (#2593). In the large `card` a click zooms in to
/// full screen on either (#2616). A zoomed picture is grabbed, and grabbing, with the
/// backdrop, while it is panned.
fn image_cursors(
    fullscreen: bool,
    card: bool,
    zoomed: bool,
    panning: bool,
) -> (Option<CursorStyle>, CursorStyle) {
    if !fullscreen {
        return (None, CursorStyle::ZoomIn);
    }
    if panning {
        return (Some(CursorStyle::ClosedHand), CursorStyle::ClosedHand);
    }
    let backdrop = match (zoomed, card) {
        (_, false) => Some(CursorStyle::ZoomOut),
        (false, true) => Some(CursorStyle::ZoomIn),
        (true, true) => None,
    };
    let picture = if zoomed {
        CursorStyle::OpenHand
    } else {
        CursorStyle::ZoomIn
    };
    (backdrop, picture)
}

#[cfg(test)]
mod cursor_tests {
    use super::image_cursors;
    use gpui_kit::CursorStyle::{ClosedHand, OpenHand, ZoomIn, ZoomOut};

    #[test]
    fn the_cursor_says_what_a_click_does() {
        let docked = image_cursors(false, false, false, false);
        assert_eq!(docked, (None, ZoomIn), "docked");
        let full = |zoomed, panning| image_cursors(true, false, zoomed, panning);
        assert_eq!(full(false, false), (Some(ZoomOut), ZoomIn), "fit");
        assert_eq!(full(true, false), (Some(ZoomOut), OpenHand), "zoomed");
        let card = |zoomed, panning| image_cursors(true, true, zoomed, panning);
        assert_eq!(card(false, false), (Some(ZoomIn), ZoomIn), "card, fit");
        assert_eq!(card(true, false), (None, OpenHand), "card, zoomed");
        for panned in [full(true, true), card(true, true)] {
            assert_eq!(panned, (Some(ClosedHand), ClosedHand), "panning");
        }
    }
}
