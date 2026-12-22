//! Clipping a child to a mask (`Clipped`): the floating rename box to its
//! list's scroller, a context menu or dialog card to the part its entrance
//! has revealed.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::*;

/// A mask worked out from the bounds it clips.
pub type MaskOf = Rc<dyn Fn(Bounds<Pixels>) -> Bounds<Pixels>>;

/// `child` painted (and hit) only inside `mask`, the clip its anchor sat
/// in: a floating rename box is drawn after the list (`deferred`, so it
/// rises over the neighbouring columns), which would otherwise drop the
/// list's own clip, as the WebView's box is clipped by its scroller
/// (`FileItem.svelte`, `.details-rows`, `.list-scroller`): never past the
/// pane's edge, never over the Details header. `painted` records the
/// clip it was painted in (tests read it). The context menu's entrance
/// (`reveal`) clips it to the part its reveal has uncovered so far.
pub struct Clipped {
    pub child: AnyElement,
    pub mask: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub painted: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// Moves the child across by this many px when it is placed: a Tiles
    /// box's offset from its name, which its anchor works out from this
    /// frame's layout before the deferred box is placed (`None`: none).
    pub shift: Option<Rc<Cell<f32>>>,
    /// How far a reveal (`ui::motion::reveal`) has run, how far it drops
    /// and its clip's final outset: the child is lifted by `reveal_lift`
    /// and the mask follows its lifted box instead of `mask`'s value.
    pub reveal: Option<(f32, Pixels, Pixels)>,
    /// The mask worked out from the child's own bounds as it is placed,
    /// in place of `mask`'s value: a split's new pane, uncovered from the
    /// divider's side (`ui::workspace`, RN-11). It clips the pointer too.
    pub mask_of: Option<MaskOf>,
}

impl Clipped {
    fn masked<R>(&self, window: &mut Window, f: impl FnOnce(&mut Window) -> R) -> R {
        match self.mask.get() {
            Some(bounds) => window.with_content_mask(Some(ContentMask { bounds }), f),
            None => f(window),
        }
    }
}

impl Element for Clipped {
    type RequestLayoutState = ();
    type PrepaintState = ();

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
    ) {
        if let Some(mask_of) = &self.mask_of {
            self.mask.set(Some(mask_of(bounds)));
        }
        let lift = self.reveal.map_or(px(0.), |(t, drop, outset)| {
            let lift = crate::ui::motion::reveal_lift(t, drop);
            let lifted = Bounds {
                origin: point(bounds.origin.x, bounds.origin.y + lift),
                size: bounds.size,
            };
            self.mask
                .set(crate::ui::motion::reveal_mask(lifted, t, outset));
            lift
        });
        let mut child = std::mem::replace(&mut self.child, Empty.into_any_element());
        let shift = self
            .shift
            .as_ref()
            .map(|s| s.get())
            .filter(|s| s.is_finite())
            .unwrap_or(0.0);
        let mut place = |window: &mut Window| {
            window.with_element_offset(point(px(shift), lift), |window| child.prepaint(window, cx))
        };
        // A reveal clips what is painted only: the WebView's clip-path
        // also takes the pointer, but GPUI hit-tests the last frame, so a
        // press lands where the rows are drawn once the reveal ends.
        if self.reveal.is_some() {
            place(window);
        } else {
            self.masked(window, place);
        }
        self.child = child;
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let mut child = std::mem::replace(&mut self.child, Empty.into_any_element());
        self.masked(window, |window| {
            self.painted.set(Some(window.content_mask().bounds));
            child.paint(window, cx)
        });
        self.child = child;
    }
}
