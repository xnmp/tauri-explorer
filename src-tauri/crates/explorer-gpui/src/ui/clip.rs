//! Clipping a child to a mask worked out as it is placed (`Clipped`): a
//! context menu or dialog card to the part its entrance has revealed, a
//! split's new pane to the part its divider has uncovered.

use gpui_kit::*;

pub enum Clip {
    /// The part of the child's bounds this gives (`ui::workspace`, RN-11).
    /// It clips the pointer too.
    Within(Box<dyn Fn(Bounds<Pixels>) -> Bounds<Pixels>>),
    /// How far a reveal (`ui::motion::reveal`) has run, how far it drops
    /// and its clip's final outset: the child is lifted by `reveal_lift`
    /// and clipped to `reveal_mask` of its lifted box. It clips what is
    /// painted only: the WebView's clip-path also takes the pointer, but
    /// GPUI hit-tests the last frame, so a press lands where the rows are
    /// drawn once the reveal ends.
    Reveal(f32, Pixels, Pixels),
}

/// `child` painted only inside `clip`.
pub struct Clipped {
    pub child: AnyElement,
    pub clip: Clip,
}

impl Element for Clipped {
    type RequestLayoutState = ();
    type PrepaintState = Option<ContentMask<Pixels>>;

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
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let child = &mut self.child;
        match &self.clip {
            Clip::Within(part) => {
                let mask = Some(ContentMask {
                    bounds: part(bounds),
                });
                window.with_content_mask(mask.clone(), |window| child.prepaint(window, cx));
                mask
            }
            &Clip::Reveal(t, drop, outset) => {
                let lift = point(px(0.), crate::ui::motion::reveal_lift(t, drop));
                window.with_element_offset(lift, |window| child.prepaint(window, cx));
                crate::ui::motion::reveal_mask(bounds + lift, t, outset)
                    .map(|bounds| ContentMask { bounds })
            }
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        mask: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        window.with_content_mask(mask.take(), |window| self.child.paint(window, cx));
    }
}
