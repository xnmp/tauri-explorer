//! An element that builds its child from its own laid-out bounds, in the
//! frame that lays it out (#2022).
//!
//! The preview picture needs an explicit size fitted to its area: an
//! auto-sized `img` takes the image's natural size, and only the picture
//! itself may take the click that enters fullscreen (#1078). Sizing it in
//! `render` from the area measured in the previous frame drew every first
//! frame after a resize at the old area's size, and nothing redrew it:
//! `Window::refresh` is a no-op while the window is drawing. Entering
//! fullscreen drew the docked size in the window; leaving drew the
//! fullscreen size cropped in the dock. Laying the child out as a root
//! during prepaint, once the bounds are known, is GPUI's own pattern for
//! content that depends on its container (`List`, `UniformList`).

use gpui_kit::*;

/// Builds the child for `bounds`: where its top-left goes (window
/// coordinates) and the element, which is laid out at its own size.
type Build = Box<dyn FnOnce(Bounds<Pixels>, &mut Window, &mut App) -> (Point<Pixels>, AnyElement)>;

pub struct FitToBounds {
    build: Option<Build>,
    style: StyleRefinement,
}

/// An element filling whatever its style gives it, whose one child
/// `build` makes from the bounds it was given in this frame.
pub fn fit_to_bounds(
    build: impl FnOnce(Bounds<Pixels>, &mut Window, &mut App) -> (Point<Pixels>, AnyElement) + 'static,
) -> FitToBounds {
    FitToBounds {
        build: Some(Box::new(build)),
        style: StyleRefinement::default(),
    }
}

impl Styled for FitToBounds {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl Element for FitToBounds {
    type RequestLayoutState = ();
    type PrepaintState = Option<AnyElement>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.refine(&self.style);
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        let build = self.build.take()?;
        let (origin, mut child) = build(bounds, window, cx);
        let available = size(
            AvailableSpace::Definite(bounds.size.width),
            AvailableSpace::Definite(bounds.size.height),
        );
        child.prepaint_as_root(origin, available, window, cx);
        Some(child)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        child: &mut Option<AnyElement>,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(child) = child {
            child.paint(window, cx);
        }
    }
}
