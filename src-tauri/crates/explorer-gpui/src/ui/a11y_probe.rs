//! Reads back the accessibility facts the file views give their elements.
//!
//! GPUI's test platform never activates the accessibility tree (its window
//! drops the adapter's activation callback), and gpui-kit's
//! `ElementSnapshot` keeps role, label, selected and expanded but not level,
//! position in set or grid indices. In test builds (`test-support`), [`probe`]
//! wraps an element and records what it writes to its accessibility node; in
//! production builds it is a zero-cost identity function.

#[cfg(not(any(test, feature = "test-support")))]
#[inline]
pub fn probe<E: gpui_kit::Element>(inner: E) -> E {
    inner
}

#[cfg(any(test, feature = "test-support"))]
mod inner {
    use std::cell::{Cell, RefCell};
    use std::collections::HashMap;

    use gpui_kit::*;

    /// What one element tells assistive technology.
    #[derive(Debug, Clone, PartialEq, Eq, Default)]
    pub struct Facts {
        pub role: Option<Role>,
        pub label: Option<String>,
        pub level: Option<usize>,
        pub position_in_set: Option<usize>,
        pub size_of_set: Option<usize>,
        pub expanded: Option<bool>,
        pub selected: Option<bool>,
        pub row_index: Option<usize>,
        pub column_index: Option<usize>,
        pub row_count: Option<usize>,
        pub column_count: Option<usize>,
        /// The id of the nearest probed element it is drawn inside.
        pub parent: Option<String>,
    }

    thread_local! {
        static RECORDING: Cell<bool> = const { Cell::new(false) };
        static FACTS: RefCell<HashMap<String, Facts>> = RefCell::new(HashMap::new());
        static OPEN: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    }

    /// Starts recording on this thread, forgetting earlier frames: what the
    /// next frames draw is what [`facts`] returns.
    pub fn record() {
        RECORDING.with(|r| r.set(true));
        FACTS.with(|f| f.borrow_mut().clear());
    }

    /// The facts of the element with `id` (its `ElementId` as text) from the
    /// frames drawn since [`record`].
    pub fn facts(id: &str) -> Option<Facts> {
        FACTS.with(|f| f.borrow().get(id).cloned())
    }

    /// Every recorded element with `role`, by id.
    pub fn with_role(role: Role) -> Vec<(String, Facts)> {
        FACTS.with(|f| {
            f.borrow()
                .iter()
                .filter(|(_, facts)| facts.role == Some(role))
                .map(|(id, facts)| (id.clone(), facts.clone()))
                .collect()
        })
    }

    /// Wraps `inner`, which must have an id, for [`facts`].
    pub fn probe<E: Element>(inner: E) -> Probe<E> {
        Probe { inner }
    }

    pub struct Probe<E> {
        inner: E,
    }

    impl<E: Element> Probe<E> {
        fn open(&self) -> Option<String> {
            if !RECORDING.with(Cell::get) {
                return None;
            }
            let id = self.inner.id()?.to_string();
            let role = self.inner.a11y_role();
            let mut node = accesskit::Node::new(role.unwrap_or(Role::Unknown));
            self.inner.write_a11y_info(&mut node);
            let facts = Facts {
                role,
                label: node.label().map(str::to_string),
                level: node.level(),
                position_in_set: node.position_in_set(),
                size_of_set: node.size_of_set(),
                expanded: node.is_expanded(),
                selected: node.is_selected(),
                row_index: node.row_index(),
                column_index: node.column_index(),
                row_count: node.row_count(),
                column_count: node.column_count(),
                parent: OPEN.with(|o| o.borrow().last().cloned()),
            };
            FACTS.with(|f| f.borrow_mut().insert(id.clone(), facts));
            OPEN.with(|o| o.borrow_mut().push(id.clone()));
            Some(id)
        }
    }

    impl<E: Element> Element for Probe<E> {
        type RequestLayoutState = E::RequestLayoutState;
        type PrepaintState = E::PrepaintState;

        fn id(&self) -> Option<ElementId> {
            self.inner.id()
        }

        fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
            self.inner.source_location()
        }

        fn request_layout(
            &mut self,
            id: Option<&GlobalElementId>,
            inspector: Option<&InspectorElementId>,
            window: &mut Window,
            cx: &mut App,
        ) -> (LayoutId, Self::RequestLayoutState) {
            self.inner.request_layout(id, inspector, window, cx)
        }

        fn prepaint(
            &mut self,
            id: Option<&GlobalElementId>,
            inspector: Option<&InspectorElementId>,
            bounds: Bounds<Pixels>,
            layout: &mut Self::RequestLayoutState,
            window: &mut Window,
            cx: &mut App,
        ) -> Self::PrepaintState {
            let opened = self.open();
            let state = self
                .inner
                .prepaint(id, inspector, bounds, layout, window, cx);
            if opened.is_some() {
                OPEN.with(|o| o.borrow_mut().pop());
            }
            state
        }

        fn paint(
            &mut self,
            id: Option<&GlobalElementId>,
            inspector: Option<&InspectorElementId>,
            bounds: Bounds<Pixels>,
            layout: &mut Self::RequestLayoutState,
            prepaint: &mut Self::PrepaintState,
            window: &mut Window,
            cx: &mut App,
        ) {
            self.inner
                .paint(id, inspector, bounds, layout, prepaint, window, cx)
        }

        fn a11y_role(&self) -> Option<Role> {
            self.inner.a11y_role()
        }

        fn write_a11y_info(&self, node: &mut accesskit::Node) {
            self.inner.write_a11y_info(node)
        }

        fn a11y_synthetic_children(
            &mut self,
            prepaint: &mut Self::PrepaintState,
            builder: &mut A11ySubtreeBuilder,
        ) {
            self.inner.a11y_synthetic_children(prepaint, builder)
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
pub use inner::*;
