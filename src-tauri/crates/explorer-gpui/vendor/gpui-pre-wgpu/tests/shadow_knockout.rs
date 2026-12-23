//! explorer-gpui patch (LB:floating-islands): a drop shadow is drawn only
//! outside its element (`bounds`), as CSS `box-shadow` is, sharp or blurred,
//! so a translucent fill over it does not show it through. Needs a Vulkan
//! device (lavapipe will do): `cargo test --features test-support`.
#![cfg(target_os = "linux")]

use gpui::{
    Bounds, ContentMask, Corners, DevicePixels, PlatformHeadlessRenderer, Point, Scene, Shadow,
    Size,
};
use gpui_wgpu::WgpuHeadlessRenderer;

fn rect(x: f32, y: f32, w: f32, h: f32) -> Bounds<gpui::ScaledPixels> {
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

fn shadow(blur: f32) -> Shadow {
    Shadow {
        order: 0,
        blur_radius: blur.into(),
        // The element: the middle 32px square.
        bounds: rect(16.0, 16.0, 32.0, 32.0),
        corner_radii: Corners::default(),
        content_mask: ContentMask {
            bounds: rect(0.0, 0.0, 64.0, 64.0),
        },
        color: gpui::blue(),
        // The shadow's shape: the element spread 8px each way.
        shape_bounds: rect(8.0, 8.0, 48.0, 48.0),
        shape_corner_radii: Corners::default(),
        inset: false.into(),
        pad: 0,
    }
}

#[test]
fn a_drop_shadow_is_not_drawn_inside_its_element() -> anyhow::Result<()> {
    let mut renderer = WgpuHeadlessRenderer::new()?;
    let size = Size {
        width: DevicePixels(64),
        height: DevicePixels(64),
    };
    for blur in [0.0, 2.0] {
        let mut scene = Scene::default();
        scene.insert_primitive(shadow(blur));
        scene.finish();
        let image = renderer.render_scene_to_image(&scene, size)?;
        // Inside the element nothing is drawn; in the spread ring it is.
        for (x, y) in [(32, 32), (18, 18), (44, 30)] {
            assert_eq!(
                image.get_pixel(x, y).0,
                [0, 0, 0, 255],
                "blur {blur}: ({x}, {y}) is inside the element"
            );
        }
        let ring = image.get_pixel(11, 32).0;
        assert!(
            ring[2] > 100 && ring[0] == 0,
            "blur {blur}: the ring outside the element is blue, got {ring:?}"
        );
    }
    Ok(())
}
