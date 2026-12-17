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
