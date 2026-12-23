//! Theme backgrounds (AUD-1): the Background Image under the window body,
//! its blur, and a theme's animated canvas (`AnimatedBackground.svelte`).
//! Assertions read what the window paints (`painted_images`,
//! `painted_quads`), the picture it paints, and whether it asks for frames.

use crate::common;

use std::fs;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use common::layout;
use explorer_gpui::domain::layout::{DEFAULT_ID, FLOATING_ISLANDS_ID};
use explorer_gpui::domain::settings::Settings;
use explorer_gpui::model::watch::ManualWatcher;
use explorer_gpui::ui;
use explorer_gpui::ui::workspace::WorkspaceView;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    px, size, AnyWindowHandle, AppContext as _, Bounds, Entity, Point, TestAppContext,
    WindowBounds, WindowOptions, WindowVisibility,
};
use tempfile::TempDir;

struct Fixture {
    dir: TempDir,
    handle: AnyWindowHandle,
    ws: Entity<WorkspaceView>,
}

/// A user layout extending Default without its backdrop blur: the
/// wallpaper shows as its own filter leaves it.
const SHARP: &str = "sharp.css";
const SHARP_CSS: &str = "/*\n * @extends default\n */\n:root[data-layout=\"sharp.css\"] [data-region=\"app\"] {\n  backdrop-filter: none;\n}\n";

const W: f32 = 1000.0;
const H: f32 = 600.0;

/// A 400 x 200 picture: black left half, white right half (one hard edge).
fn halves(path: &Path) {
    let img = image::RgbaImage::from_fn(400, 200, |x, _| {
        let v = if x < 200 { 0 } else { 255 };
        image::Rgba([v, v, v, 255])
    });
    img.save(path).unwrap();
}

fn fixture(
    cx: &mut TestAppContext,
    motion: bool,
    settings: impl FnOnce(&mut Settings, &Path) + 'static,
) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    fs::create_dir_all(root.join("files/Documents")).unwrap();
    halves(&root.join("wall.png"));
    let start = explorer_gpui::domain::wire::to_wire(&root.join("files"));
    let (handle, ws) = cx.update(|cx| {
        let mut state = ui::app_state::AppState::new(None);
        state.blocking = ui::app_state::BlockingPool::Executor;
        state.home = start.clone();
        state.watcher = Rc::new(ManualWatcher::default());
        state.layouts = explorer_gpui::domain::layout::LayoutCatalog::new(&[(
            SHARP.to_string(),
            SHARP_CSS.to_string(),
        )]);
        // aurora: a translucent mica body, so what lies under it shows.
        state.settings.theme = "aurora".into();
        state.settings.layout_theme = DEFAULT_ID.into();
        settings(&mut state.settings, &root);
        ui::init(state, cx);
        cx.set_reduce_motion(!motion);
        open(start, cx)
    });
    let fx = Fixture { dir, handle, ws };
    settle(cx, &fx);
    fx
}

/// A W x H window on `start`.
fn open(start: String, cx: &mut gpui_kit::App) -> (AnyWindowHandle, Entity<WorkspaceView>) {
    let opts = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds {
            origin: Point::default(),
            size: size(px(W), px(H)),
        })),
        ..Default::default()
    };
    gpui_kit::open_window(opts, cx, move |w, cx| {
        cx.new(|cx| WorkspaceView::new(start, w, cx))
    })
    .expect("window")
}

fn settle(cx: &mut TestAppContext, fx: &Fixture) {
    common::settle(cx, fx.handle, 3);
}

fn wall(root: &Path) -> String {
    explorer_gpui::domain::wire::to_wire(&root.join("wall.png"))
}

/// The share of the picture's columns (on its middle row) that are neither
/// near black nor near white: about one column for a hard edge, many for a
/// blurred one.
fn soft_share(cx: &mut TestAppContext, fx: &Fixture) -> f32 {
    let image = cx
        .update(|cx| fx.ws.read(cx).wallpaper_image(cx))
        .expect("a wallpaper is drawn");
    let s = image.size(0);
    let (w, h) = (s.width.0 as usize, s.height.0 as usize);
    let bytes = image.as_bytes(0).unwrap();
    let row = h / 2;
    let soft = (0..w)
        .filter(|x| {
            let v = bytes[(row * w + x) * 4];
            (24..=231).contains(&v)
        })
        .count();
    soft as f32 / w as f32
}

/// The images painted, as (bounds in window px, opacity).
fn images(cx: &mut TestAppContext, fx: &Fixture) -> Vec<(Bounds<f32>, f32)> {
    cx.update_window(fx.handle, |_, w, _| {
        let scale = w.scale_factor();
        w.painted_images()
            .into_iter()
            .map(|s| {
                let b = s.bounds;
                (
                    Bounds {
                        origin: Point::new(b.origin.x.0 / scale, b.origin.y.0 / scale),
                        size: size(b.size.width.0 / scale, b.size.height.0 / scale),
                    },
                    s.opacity,
                )
            })
            .collect()
    })
    .unwrap()
}

/// The full-window image under everything: the wallpaper.
fn wallpaper_sprite(cx: &mut TestAppContext, fx: &Fixture) -> Option<(Bounds<f32>, f32)> {
    images(cx, fx).into_iter().find(|(b, _)| {
        b.origin.x.abs() < 1.0
            && b.origin.y.abs() < 1.0
            && (b.size.width - W).abs() < 1.0
            && (b.size.height - H).abs() < 1.0
    })
}

#[gpui_kit::test]
fn the_wallpaper_is_painted_over_the_whole_window_at_the_background_opacity(
    cx: &mut TestAppContext,
) {
    let fx = fixture(cx, false, |s, root| {
        s.background_image = wall(root);
        s.background_opacity = 40.0;
    });
    let (_, opacity) = wallpaper_sprite(cx, &fx).expect("the wallpaper covers the window");
    assert!((opacity - 0.4).abs() < 1e-3, "{opacity}");
    // Nothing opaque covers it: the body over it is translucent, painted
    // after it, over the whole window.
    let (opaque_over, translucent_over) = cx
        .update_window(fx.handle, |_, w, _| {
            let scale = w.scale_factor();
            let sprite = w
                .painted_images()
                .into_iter()
                .find(|s| (s.bounds.size.width.0 / scale - W).abs() < 1.0)
                .expect("the wallpaper sprite");
            let whole = |q: &&gpui_kit::Quad| {
                let b = q.bounds;
                q.order > sprite.order
                    && b.origin.x.0 <= 0.5
                    && b.origin.y.0 <= 0.5
                    && b.size.width.0 / scale >= W - 0.5
                    && b.size.height.0 / scale >= H - 0.5
            };
            let alpha = |q: &&gpui_kit::Quad| q.background.as_solid().map_or(0.0, |c| c.a);
            let quads = w.painted_quads();
            (
                quads.iter().filter(whole).any(|q| alpha(&q) > 0.999),
                quads
                    .iter()
                    .filter(whole)
                    .any(|q| (0.001..0.999).contains(&alpha(&q))),
            )
        })
        .unwrap();
    assert!(!opaque_over, "no opaque layer over the wallpaper");
    assert!(translucent_over, "a translucent body over the wallpaper");
    // The layout of the file list is unchanged and clean.
    let pane = cx.update(|cx| fx.ws.read(cx).active_pane());
    cx.update_window(fx.handle, |_, w, cx| {
        layout::assert_clean(
            &layout::pane_surface(w, pane.read(cx), cx),
            "with a wallpaper",
        )
    })
    .unwrap();
}

#[gpui_kit::test]
fn no_wallpaper_is_painted_when_none_is_set_or_it_is_cleared(cx: &mut TestAppContext) {
    let fx = fixture(cx, false, |_, _| {});
    assert!(wallpaper_sprite(cx, &fx).is_none());
    assert!(cx.update(|cx| fx.ws.read(cx).wallpaper_image(cx)).is_none());

    let root = explorer_gpui::domain::wire::canonicalize(fx.dir.path()).unwrap();
    cx.update(|cx| {
        cx.global_mut::<ui::app_state::AppState>()
            .settings
            .background_image = wall(&root);
        cx.refresh_windows();
    });
    settle(cx, &fx);
    assert!(wallpaper_sprite(cx, &fx).is_some(), "set: drawn");

    cx.update(|cx| {
        cx.global_mut::<ui::app_state::AppState>()
            .settings
            .background_image = String::new();
        cx.refresh_windows();
    });
    settle(cx, &fx);
    assert!(wallpaper_sprite(cx, &fx).is_none(), "cleared: gone");
    assert!(cx.update(|cx| fx.ws.read(cx).wallpaper_image(cx)).is_none());
}

/// Windows that want the same picture share one decode and one prepared
/// picture, even after the first briefly wanted another.
#[gpui_kit::test]
fn windows_of_one_size_share_one_picture(cx: &mut TestAppContext) {
    let fx = fixture(cx, false, |s, root| s.background_image = wall(root));
    let blur = |cx: &mut TestAppContext, px: f64| {
        cx.update(|cx| {
            cx.global_mut::<ui::app_state::AppState>()
                .settings
                .background_blur = px;
            cx.refresh_windows();
        })
    };
    blur(cx, 20.0);
    cx.update_window(fx.handle, |_, w, cx| w.render_frame(cx))
        .unwrap();
    blur(cx, 0.0);
    settle(cx, &fx);
    let start = explorer_gpui::domain::wire::to_wire(&fx.dir.path().join("files"));
    let (handle, ws) = cx.update(|cx| open(start, cx));
    common::settle(cx, handle, 3);
    let (a, b) = cx.update(|cx| {
        (
            fx.ws.read(cx).wallpaper_image(cx).expect("first drawn"),
            ws.read(cx).wallpaper_image(cx).expect("second drawn"),
        )
    });
    assert_eq!(a.id, b.id, "one picture for both windows");
}

#[gpui_kit::test]
fn a_picture_that_cannot_be_decoded_paints_nothing(cx: &mut TestAppContext) {
    let fx = fixture(cx, false, |s, root| {
        fs::write(root.join("bad.png"), b"not a picture").unwrap();
        s.background_image = explorer_gpui::domain::wire::to_wire(&root.join("bad.png"));
    });
    assert!(wallpaper_sprite(cx, &fx).is_none());
}

/// Default blurs everything under its body by 60px (`backdrop-filter`), so
/// even an unblurred wallpaper is drawn soft; a layout without that filter
/// and with the layer shown draws it sharp unless Wallpaper Blur is set.
#[gpui_kit::test]
fn the_wallpaper_is_blurred_by_the_app_roots_filter_and_its_own(cx: &mut TestAppContext) {
    let default = fixture(cx, false, |s, root| s.background_image = wall(root));
    let soft = soft_share(cx, &default);
    assert!(soft > 0.1, "60px of blur over a 1040px layer: {soft}");

    let sharp = fixture(cx, false, |s, root| {
        s.background_image = wall(root);
        s.layout_theme = SHARP.into();
    });
    let sharp_share = soft_share(cx, &sharp);
    assert!(sharp_share < 0.02, "no blur: one hard edge: {sharp_share}");

    let blurred = fixture(cx, false, |s, root| {
        s.background_image = wall(root);
        s.layout_theme = SHARP.into();
        s.background_blur = 20.0;
    });
    let blurred_share = soft_share(cx, &blurred);
    assert!(blurred_share > 0.03, "Wallpaper Blur 20: {blurred_share}");
}

/// Floating Islands hides the wallpaper layer, as its stylesheet does.
#[gpui_kit::test]
fn a_layout_that_hides_the_backdrop_paints_no_wallpaper(cx: &mut TestAppContext) {
    let fx = fixture(cx, false, |s, root| {
        s.background_image = wall(root);
        s.layout_theme = FLOATING_ISLANDS_ID.into();
    });
    assert!(cx.update(|cx| fx.ws.read(cx).wallpaper_image(cx)).is_none());
}

/// The canvas's dots: tiny quads in `rgb` (GPUI splits a round quad into
/// pieces sharing its bounds), one per distinct box, as (x, y, size,
/// alpha) in device pixels.
fn dots(cx: &mut TestAppContext, fx: &Fixture, rgb: (u8, u8, u8)) -> Vec<(i32, i32, i32, i32)> {
    let mut found = cx
        .update_window(fx.handle, |_, w, _| {
            let scale = w.scale_factor();
            w.painted_quads()
                .iter()
                // Stars are small squares; a 1px rule is not one.
                .filter(|q| {
                    q.bounds.size.width.0 / scale <= 4.0 && q.bounds.size.height.0 / scale <= 4.0
                })
                .filter_map(|q| {
                    let c = q.background.as_solid()?.to_rgb();
                    let near = |v: f32, want: u8| (v * 255.0 - want as f32).abs() < 1.5;
                    // The canvas never paints them opaque (at most 0.8).
                    (c.a < 0.9 && near(c.r, rgb.0) && near(c.g, rgb.1) && near(c.b, rgb.2))
                        .then_some((
                            q.bounds.origin.x.0 as i32,
                            q.bounds.origin.y.0 as i32,
                            q.bounds.size.width.0 as i32,
                            (c.a * 255.0).round() as i32,
                        ))
                })
                .collect::<Vec<_>>()
        })
        .unwrap();
    found.sort();
    found.dedup();
    found
}

const AURORA_TEXT: (u8, u8, u8) = (0xe2, 0xe8, 0xf0);
const HACKER_ACCENT: (u8, u8, u8) = (0x00, 0xff, 0x41);

/// Delivers the next frame, if one was asked for: how many callbacks ran.
fn next_frame(cx: &mut TestAppContext, fx: &Fixture) -> usize {
    cx.update_window(fx.handle, |_, w, cx| w.simulate_next_frame(cx))
        .unwrap()
}

/// Whether the window keeps asking for frames: delivers ten, drawing
/// after each, and reports whether the last three were all asked for
/// (anything else settles within a few).
fn keeps_asking(cx: &mut TestAppContext, fx: &Fixture) -> bool {
    let mut asked = Vec::new();
    for _ in 0..10 {
        asked.push(next_frame(cx, fx) > 0);
        cx.run_until_parked();
        cx.update_window(fx.handle, |_, w, cx| w.render_frame(cx))
            .unwrap();
    }
    asked[7..].iter().all(|a| *a)
}

/// `theme` on the sharp layout at half Background Opacity, so the canvas
/// shows through the body for every theme (hacker's 0.98 mica hides it at
/// full opacity, as in the WebView).
fn animated(cx: &mut TestAppContext, theme: &'static str, motion: bool) -> Fixture {
    fixture(cx, motion, move |s, _| {
        s.theme = theme.into();
        s.layout_theme = SHARP.into();
        s.background_opacity = 50.0;
    })
}

/// Whether an opaque layer covering the window is painted after the first
/// of the canvas's dots in `rgb` (it would hide them all).
fn dots_covered(cx: &mut TestAppContext, fx: &Fixture, rgb: (u8, u8, u8)) -> bool {
    cx.update_window(fx.handle, |_, w, _| {
        let scale = w.scale_factor();
        let quads = w.painted_quads();
        let near = |v: f32, want: u8| (v * 255.0 - want as f32).abs() < 1.5;
        let first = quads
            .iter()
            // Stars are small squares; a 1px rule is not one.
            .filter(|q| {
                q.bounds.size.width.0 / scale <= 4.0 && q.bounds.size.height.0 / scale <= 4.0
            })
            .filter(|q| {
                q.background.as_solid().is_some_and(|c| {
                    let c = c.to_rgb();
                    c.a < 0.9 && near(c.r, rgb.0) && near(c.g, rgb.1) && near(c.b, rgb.2)
                })
            })
            .map(|q| q.order)
            .min()
            .expect("dots drawn");
        quads.iter().any(|q| {
            let b = q.bounds;
            q.order > first
                && b.origin.x.0 <= 0.5
                && b.origin.y.0 <= 0.5
                && b.size.width.0 / scale >= W - 0.5
                && b.size.height.0 / scale >= H - 0.5
                && q.background.as_solid().is_some_and(|c| c.a > 0.999)
        })
    })
    .unwrap()
}

#[gpui_kit::test]
fn a_starfield_theme_draws_eighty_twinkling_stars_and_keeps_asking_for_frames(
    cx: &mut TestAppContext,
) {
    let fx = animated(cx, "aurora", true);
    let first = dots(cx, &fx, AURORA_TEXT);
    // Eighty stars (two may snap to one box).
    assert!((76..=80).contains(&first.len()), "{first:?}");
    assert!(!dots_covered(cx, &fx, AURORA_TEXT), "seen through the body");
    // One step covers at most four 60 Hz frames.
    cx.executor().advance_clock(Duration::from_millis(500));
    cx.update_window(fx.handle, |_, w, cx| w.render_frame(cx))
        .unwrap();
    let later = dots(cx, &fx, AURORA_TEXT);
    assert!((76..=80).contains(&later.len()));
    assert_ne!(first, later, "the stars twinkle");
    assert!(keeps_asking(cx, &fx), "and keep asking for frames");
}

#[gpui_kit::test]
fn a_particles_theme_draws_sixty_drifting_dots(cx: &mut TestAppContext) {
    // Measure the chrome's own accent-tinted marks first (before running
    // the live fixture, since `animated(..., false)` turns on reduced
    // motion on the shared `TestAppContext`).
    let still = animated(cx, "hacker", false);
    let chrome = dots(cx, &still, HACKER_ACCENT).len();
    assert!(chrome <= 2, "{chrome}");
    let fx = animated(cx, "hacker", true);
    let first = dots(cx, &fx, HACKER_ACCENT);
    // Sixty dots (two may snap to one box), and the chrome's one small
    // accent-tinted mark.
    assert!((56..=60).contains(&(first.len() - chrome)), "{first:?}");
    assert!(
        !dots_covered(cx, &fx, HACKER_ACCENT),
        "seen through the body"
    );
    cx.executor().advance_clock(Duration::from_millis(2000));
    cx.update_window(fx.handle, |_, w, cx| w.render_frame(cx))
        .unwrap();
    assert_ne!(first, dots(cx, &fx, HACKER_ACCENT), "the dots drift");
}

#[gpui_kit::test]
fn no_frames_are_asked_for_under_reduced_motion_or_without_an_animation(cx: &mut TestAppContext) {
    let still = animated(cx, "aurora", false);
    assert!(
        dots(cx, &still, AURORA_TEXT).len() < 10,
        "reduced motion: no stars"
    );
    assert!(!keeps_asking(cx, &still), "reduced motion: idle");
    let plain = animated(cx, "dark", true);
    assert!(!keeps_asking(cx, &plain), "no animation: idle");
    // Default's backdrop blur dissolves the canvas: nothing to draw.
    let blurred = fixture(cx, true, |_, _| {});
    assert!(dots(cx, &blurred, AURORA_TEXT).len() < 10);
    assert!(!keeps_asking(cx, &blurred), "blurred away: idle");
    // Floating Islands paints an opaque body over it: nothing to draw.
    let islands = fixture(cx, true, |s, _| s.layout_theme = FLOATING_ISLANDS_ID.into());
    assert!(dots(cx, &islands, AURORA_TEXT).len() < 10);
    assert!(!keeps_asking(cx, &islands), "covered: idle");
}

#[gpui_kit::test]
fn a_hidden_window_stops_asking_for_frames_and_resumes_when_shown(cx: &mut TestAppContext) {
    let fx = animated(cx, "aurora", true);
    assert!(keeps_asking(cx, &fx));
    cx.simulate_window_visibility_change(fx.handle, WindowVisibility::Hidden);
    assert!(!keeps_asking(cx, &fx), "hidden: idle");
    cx.simulate_window_visibility_change(fx.handle, WindowVisibility::Visible);
    cx.run_until_parked();
    cx.update_window(fx.handle, |_, w, cx| w.render_frame(cx))
        .unwrap();
    assert!(keeps_asking(cx, &fx), "shown again: running");
}

/// AUD-1b(2): Default's `backdrop-filter: blur(60px) saturate(125%)` boosts
/// the wallpaper's chroma, while a layout without `saturate()` leaves it
/// untouched.
#[gpui_kit::test]
fn the_wallpaper_takes_the_app_roots_saturate_filter(cx: &mut TestAppContext) {
    let coral = |path: &Path| {
        let img = image::RgbaImage::from_pixel(64, 64, image::Rgba([180, 100, 80, 255]));
        img.save(path).unwrap();
    };
    let center_bgra = |cx: &mut TestAppContext, fx: &Fixture| {
        let image = cx
            .update(|cx| fx.ws.read(cx).wallpaper_image(cx))
            .expect("wallpaper drawn");
        let s = image.size(0);
        let (w, h) = (s.width.0 as usize, s.height.0 as usize);
        let bytes = image.as_bytes(0).unwrap();
        let i = ((h / 2) * w + (w / 2)) * 4;
        (bytes[i + 2], bytes[i + 1], bytes[i])
    };
    let default = fixture(cx, false, move |s, root| {
        let p = root.join("coral.png");
        coral(&p);
        s.background_image = explorer_gpui::domain::wire::to_wire(&p);
    });
    let (dr, _dg, db) = center_bgra(cx, &default);
    let sharp = fixture(cx, false, move |s, root| {
        let p = root.join("coral.png");
        coral(&p);
        s.background_image = explorer_gpui::domain::wire::to_wire(&p);
        s.layout_theme = SHARP.into();
    });
    let (sr, sg, sb) = center_bgra(cx, &sharp);
    assert_eq!((sr, sg, sb), (180, 100, 80), "no saturate: unchanged");
    assert!(
        dr > 185 && db < 75,
        "Default saturate(125%) widens chroma: ({dr}, {db})"
    );
}

/// AUD-1b(3): an animated GIF wallpaper keeps its frames, advances them on
/// the clock while motion is allowed, and freezes under reduced motion.
#[gpui_kit::test]
fn an_animated_gif_wallpaper_advances_frames_and_freezes_under_reduced_motion(
    cx: &mut TestAppContext,
) {
    use image::codecs::gif::GifEncoder;
    use image::{Delay, Frame};

    let write_gif = |path: &Path| {
        let mut out = fs::File::create(path).unwrap();
        let mut enc = GifEncoder::new(&mut out);
        let delay = Delay::from_numer_denom_ms(100, 1);
        let f0 = Frame::from_parts(
            image::RgbaImage::from_pixel(32, 32, image::Rgba([220, 40, 40, 255])),
            0,
            0,
            delay,
        );
        let f1 = Frame::from_parts(
            image::RgbaImage::from_pixel(32, 32, image::Rgba([40, 40, 220, 255])),
            0,
            0,
            delay,
        );
        enc.encode_frames([f0, f1]).unwrap();
    };
    let fx = fixture(cx, true, move |s, root| {
        let p = root.join("anim.gif");
        write_gif(&p);
        s.background_image = explorer_gpui::domain::wire::to_wire(&p);
        s.layout_theme = SHARP.into();
    });
    let image = cx
        .update(|cx| fx.ws.read(cx).wallpaper_image(cx))
        .expect("gif loaded");
    assert_eq!(image.frame_count(), 2, "both frames kept");
    let before = cx.update(|cx| fx.ws.read(cx).wallpaper_frame(cx));
    cx.executor().advance_clock(Duration::from_millis(150));
    cx.update_window(fx.handle, |_, w, cx| w.render_frame(cx))
        .unwrap();
    let after = cx.update(|cx| fx.ws.read(cx).wallpaper_frame(cx));
    assert_ne!(before, after, "frame advanced after delay");
    assert!(
        keeps_asking(cx, &fx),
        "keeps asking for frames while animated"
    );

    // Reduced motion freezes the current frame and stops asking for frames.
    cx.update(|cx| {
        cx.set_reduce_motion(true);
        cx.refresh_windows();
    });
    cx.update_window(fx.handle, |_, w, cx| w.render_frame(cx))
        .unwrap();
    let frozen = cx.update(|cx| fx.ws.read(cx).wallpaper_frame(cx));
    cx.executor().advance_clock(Duration::from_millis(300));
    cx.update_window(fx.handle, |_, w, cx| w.render_frame(cx))
        .unwrap();
    assert_eq!(
        cx.update(|cx| fx.ws.read(cx).wallpaper_frame(cx)),
        frozen,
        "frozen under reduced motion"
    );
    assert!(!keeps_asking(cx, &fx), "idle under reduced motion");
}

/// AUD-1b(4): turning reduced motion on mid-run freezes the animated canvas
/// at its last frame instead of clearing it, and stops asking for frames.
#[gpui_kit::test]
fn turning_reduced_motion_on_mid_run_freezes_the_canvas_instead_of_clearing_it(
    cx: &mut TestAppContext,
) {
    let fx = animated(cx, "aurora", true);
    let running = dots(cx, &fx, AURORA_TEXT);
    assert!((76..=80).contains(&running.len()), "{running:?}");
    cx.update(|cx| {
        cx.set_reduce_motion(true);
        cx.refresh_windows();
    });
    cx.update_window(fx.handle, |_, w, cx| w.render_frame(cx))
        .unwrap();
    let frozen = dots(cx, &fx, AURORA_TEXT);
    assert_eq!(frozen, running, "last frame stays painted");
    assert!(
        !dots_covered(cx, &fx, AURORA_TEXT),
        "still visible through body"
    );
    cx.executor().advance_clock(Duration::from_millis(500));
    cx.update_window(fx.handle, |_, w, cx| w.render_frame(cx))
        .unwrap();
    assert_eq!(
        dots(cx, &fx, AURORA_TEXT),
        frozen,
        "frozen canvas does not advance"
    );
    assert!(!keeps_asking(cx, &fx), "frozen canvas asks for no frames");
}

/// AUD-1b (9): under client-side decorations the window's corners are
/// rounded; GPUI clips to rectangles, so the wallpaper and the body layer
/// over it round themselves, or their square corners poke out of the frame.
/// A server-decorated window keeps them square.
#[gpui_kit::test]
fn the_wallpaper_and_body_layers_follow_the_client_framed_corners(cx: &mut TestAppContext) {
    let fx = fixture(cx, false, |s, root| s.background_image = wall(root));
    // The top-left radii of every full-window picture (the wallpaper, the body's raster).
    let corners = |cx: &mut TestAppContext| -> Vec<f32> {
        settle(cx, &fx);
        cx.update_window(fx.handle, |_, w, _| {
            let scale = w.scale_factor();
            let whole = |b: Bounds<gpui_kit::ScaledPixels>| {
                b.origin.x.0 / scale <= 40.0 && (b.size.width.0 / scale - W).abs() < 80.0
            };
            w.painted_images()
                .iter()
                .filter(|s| whole(s.bounds))
                .map(|s| s.corner_radii.top_left.0 / scale)
                .collect()
        })
        .unwrap()
    };
    let sprites = corners(cx);
    assert!(!sprites.is_empty());
    assert!(sprites.iter().all(|r| *r == 0.0), "{sprites:?}");
    cx.simulate_window_decorations_change(
        fx.handle,
        gpui_kit::Decorations::Client {
            tiling: gpui_kit::Tiling::default(),
        },
    );
    let sprites = corners(cx);
    assert!(!sprites.is_empty());
    assert!(
        sprites.iter().all(|r| *r > 0.0),
        "the wallpaper and the body round to the frame: {sprites:?}"
    );
}

/// AUD-1b (12): the sidebar's edge rule is its own colour over whatever
/// lies under it. Over a wallpaper that is the translucent body and the
/// picture, so a colour precomposited with the body would count the body
/// twice.
#[gpui_kit::test]
fn the_sidebar_rule_over_a_wallpaper_is_its_own_translucent_colour(cx: &mut TestAppContext) {
    let fx = fixture(cx, false, |s, root| s.background_image = wall(root));
    let rule = cx
        .update_window(fx.handle, |_, w, cx| {
            let lt = explorer_gpui::ui::layout::tokens(w, cx);
            lt.sidebar_rule.expect("default rules the sidebar").color
        })
        .unwrap();
    let want = f32::from(rule.3) / 255.0;
    let alphas = cx
        .update_window(fx.handle, |_, w, _| {
            let scale = w.scale_factor();
            let edge = w.find("sidebar-edge").bounds();
            w.painted_quads()
                .iter()
                .filter(|q| {
                    (q.bounds.size.width.0 / scale - 1.0).abs() < 0.01
                        && (q.bounds.origin.x.0 / scale - f32::from(edge.origin.x)).abs() < 0.5
                        && (q.bounds.size.height.0 / scale - f32::from(edge.size.height)).abs()
                            < 0.5
                })
                .filter_map(|q| q.background.as_solid().map(|c| c.a))
                .collect::<Vec<_>>()
        })
        .unwrap();
    assert!(
        alphas.iter().any(|a| (a - want).abs() < 0.01),
        "the rule paints at its own alpha {want}: {alphas:?}"
    );
}
