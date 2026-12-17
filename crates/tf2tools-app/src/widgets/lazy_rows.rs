//! An element that builds its child at layout rather than at render, for virtualized rows.

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Bounds, Element, GlobalElementId, InspectorElementId, LayoutId, Pixels,
    Window, div,
};

type BuildRows = Box<dyn FnOnce(&mut Window, &mut App) -> AnyElement>;

/// An element whose child is built at layout, so the builder runs once the page's render has
/// returned its leases.
pub(crate) struct LazyRows {
    build: Option<BuildRows>,
}

impl LazyRows {
    pub(crate) fn new(build: impl FnOnce(&mut Window, &mut App) -> AnyElement + 'static) -> Self {
        Self {
            build: Some(Box::new(build)),
        }
    }
}

impl Element for LazyRows {
    type RequestLayoutState = AnyElement;
    type PrepaintState = ();

    fn id(&self) -> Option<gpui_kit::ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, AnyElement) {
        let mut child = match self.build.take() {
            Some(build) => build(window, cx),
            None => div().into_any_element(),
        };
        (child.request_layout(window, cx), child)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        child: &mut AnyElement,
        window: &mut Window,
        cx: &mut App,
    ) {
        child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        child: &mut AnyElement,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        child.paint(window, cx);
    }
}
