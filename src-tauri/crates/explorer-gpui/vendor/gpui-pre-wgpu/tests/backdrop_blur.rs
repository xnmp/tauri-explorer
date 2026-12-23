//! explorer-gpui patch (PS-15): a backdrop blur blurs what is drawn under it,
//! inside its bounds and nowhere else, and what is drawn after it stays sharp.
//! Needs a Vulkan device (lavapipe will do): `cargo test --features test-support`.
#![cfg(target_os = "linux")]

use gpui::{
    BackdropBlur, BorderStyle, Bounds, ContentMask, Corners, DevicePixels, Edges, Hsla,
    PlatformHeadlessRenderer, Point, Quad, ScaledPixels, Scene, Size,
};
use gpui_wgpu::WgpuHeadlessRenderer;

fn rect(x: f32, y: f32, w: f32, h: f32) -> Bounds<ScaledPixels> {
    Bounds {
        origin: Point {
            x: x.into(),
            y: y.into(),
        },
        size: Size {
            width: w.into(),
            height: h.into(),
        },
    }
}

fn solid(bounds: Bounds<ScaledPixels>, color: Hsla) -> Quad {
    Quad {
        order: 0,
        border_style: BorderStyle::Solid,
        bounds,
        content_mask: ContentMask { bounds },
        background: color.into(),
        border_color: color,
        corner_radii: Corners::default(),
        border_widths: Edges::default(),
    }
}

fn blur(bounds: Bounds<ScaledPixels>, radius: f32) -> BackdropBlur {
    BackdropBlur {
        order: 0,
        sigma: 4.0.into(),
        bounds,
        corner_radii: Corners::all(radius.into()),
        content_mask: ContentMask {
            bounds: rect(0.0, 0.0, 64.0, 64.0),
        },
    }
}

/// A 64px frame: white left half, black right half, a blur over a 32px square
/// from `blur_x`, and a red square painted over the blur.
fn render(blur_x: f32, blur_radius: f32) -> anyhow::Result<image::RgbaImage> {
    let mut renderer = WgpuHeadlessRenderer::new()?;
    let mut scene = Scene::default();
    scene.insert_primitive(solid(rect(0.0, 0.0, 32.0, 64.0), gpui::white()));
    scene.insert_primitive(solid(rect(32.0, 0.0, 32.0, 64.0), gpui::black()));
    scene.insert_primitive(blur(rect(blur_x, 16.0, 32.0, 32.0), blur_radius));
    scene.insert_primitive(solid(rect(36.0, 36.0, 8.0, 8.0), gpui::red()));
    scene.finish();
    let size = Size {
        width: DevicePixels(64),
        height: DevicePixels(64),
    };
    renderer.render_scene_to_image(&scene, size)
}

fn luma(image: &image::RgbaImage, x: u32, y: u32) -> u8 {
    image.get_pixel(x, y).0[0]
}

#[test]
fn a_backdrop_blur_blurs_an_edge_under_it_and_leaves_the_rest_sharp() -> anyhow::Result<()> {
    let image = render(16.0, 0.0)?;
    // Under the blur the white/black edge is a gradient: the pixels each side
    // of it are neither white nor black, and it is symmetric about the edge.
    let (left, right) = (luma(&image, 31, 24), luma(&image, 32, 24));
    assert!(
        (100..=200).contains(&left) && (55..=155).contains(&right) && left > right,
        "the edge is blurred inside the bounds: {left} | {right}"
    );
    assert!(
        luma(&image, 20, 24) > 200 && luma(&image, 44, 24) < 55,
        "far from the edge the colours are still themselves"
    );
    // Outside the bounds the edge stays sharp, above and below the blur.
    for y in [8, 56] {
        assert_eq!(
            (luma(&image, 31, y), luma(&image, 32, y)),
            (255, 0),
            "row {y} is outside the blur"
        );
    }
    // Beside the blur the left half's own pixels are untouched.
    assert_eq!(luma(&image, 15, 32), 255);
    assert_eq!(image.get_pixel(48, 32).0, [0, 0, 0, 255]);
    // What is painted after the blur is drawn over it, sharp.
    assert_eq!(image.get_pixel(40, 40).0, [255, 0, 0, 255]);
    assert!(image.get_pixel(35, 40).0[0] < 200, "beside the red square it is blurred");
    Ok(())
}

#[test]
fn a_rounded_backdrop_blur_leaves_its_corners_unblurred() -> anyhow::Result<()> {
    // The blur's left edge is 4px from the white/black edge.
    let square = render(28.0, 0.0)?;
    let rounded = render(28.0, 14.0)?;
    // The square's corner pixel is blurred; the rounded blur's corner is cut
    // away, so that pixel keeps its colour, while the edge's middle is blurred.
    assert_ne!(luma(&square, 29, 17), 255, "the square corner is blurred");
    assert_eq!(luma(&rounded, 29, 17), 255, "the cut corner stays sharp");
    assert_ne!(luma(&rounded, 29, 32), 255, "the middle of the edge is blurred");
    Ok(())
}
