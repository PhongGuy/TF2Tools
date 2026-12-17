//! The HUD Maker's tooltip helpers: holders that show a tooltip over a possibly disabled
//! control, and the shared tooltips anchored beside a panel row.

use gpui_kit::{
    AnyElement, ElementId, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, TestSupportExt as _, div,
};

use crate::ids;
use crate::widgets::tip::tip;
pub(super) use crate::widgets::tip::{Spot, record, tip_beside_row};

/// `control` inside a holder (`ids::hud_maker_tip_for(of)`) that shows `text` as a tooltip read
/// under `ids::HUD_MAKER_TIP`; the holder still shows it while the control is disabled.
pub(super) fn tipped(
    of: &ElementId,
    text: impl Into<SharedString>,
    control: impl IntoElement,
) -> AnyElement {
    div()
        .id(ids::hud_maker_tip_for(of))
        .test_support()
        .tooltip(tip(ids::HUD_MAKER_TIP, text))
        .child(control)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use crate::widgets::tip::beside_row;
    use gpui_kit::{Bounds, point, px, size};

    #[test]
    fn a_tooltip_moves_level_with_its_control_and_right_of_its_row() {
        let control = Bounds::new(point(px(100.), px(40.)), size(px(28.), px(28.)));
        let row = Bounds::new(point(px(10.), px(40.)), size(px(150.), px(28.)));
        let at = beside_row(point(px(120.), px(66.)), control, row);
        // GPUI starts the tooltip at (121, 67); it must start at (164, 40).
        assert_eq!((at.x, at.y), (px(43.), px(-27.)));
    }
}
