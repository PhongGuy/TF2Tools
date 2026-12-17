//! The sortable headers the logs.tf tables share. A titled header is a button filling its
//! column, its title at the column's start or, over numbers, at its end, beside a slot for the
//! sorted column's arrow; the kill matrix's icon
//! headers carry the arrow in a row under them. Either keeps the arrow's room when unsorted,
//! so sorting never moves the table.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Icon, Selectable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Div, ElementId, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div, px,
};

use super::text::abbreviation_tip;
use crate::i18n::tr;
use crate::ids;
use crate::widgets::tip::tip;

// The arrow slot's size, an xsmall icon's.
const ARROW: Pixels = px(12.);

/// Where a header's title sits: at the start over text, at the end over right-aligned numbers.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Align {
    Start,
    End,
}

/// The header button `id` reading `label` in an element `title`, the title at `align`'s side
/// with the arrow slot on its inner side, so the title lines up with the column's values.
/// `sorted` is the direction when this column leads, and the arrow then carries `arrow` as its
/// id. The caller sizes it.
pub(super) fn sortable(
    id: ElementId,
    title: ElementId,
    label: SharedString,
    arrow: ElementId,
    sorted: Option<bool>,
    align: Align,
) -> Button {
    let slot = div()
        .size(ARROW)
        .flex_none()
        .when_some(sorted, |el, descending| {
            el.child(sort_arrow(arrow, descending))
        });
    // logs.tf's abbreviations spell themselves out on hover.
    let text = div()
        .id(title)
        .test_support()
        .when_some(abbreviation_tip(&label), |el, full| {
            el.tooltip(tip(ids::LOGSTF_TIP, full))
        })
        .child(label.clone());
    let content = h_flex().flex_1().min_w_0().gap_0p5();
    let content = match align {
        Align::Start => content.child(text).child(slot),
        Align::End => content.justify_end().child(slot).child(text),
    };
    Button::new(id)
        .ghost()
        .xsmall()
        .accessibility_label(label)
        .child(content)
        .selected(sorted.is_some())
        .flex_none()
        .px_0()
}

/// `button` over its arrow row, for the kill matrix's icon headers; `sorted` is the direction
/// when this column leads, and the arrow then carries `arrow` as its id.
pub(super) fn arrow_under(button: Button, arrow: ElementId, sorted: Option<bool>) -> Div {
    let row = div()
        .h(ARROW)
        .flex_none()
        .when_some(sorted, |el, descending| {
            el.child(sort_arrow(arrow, descending))
        });
    v_flex().flex_none().items_center().child(button).child(row)
}

// The direction as a small chevron, said in words for readers.
fn sort_arrow(id: ElementId, descending: bool) -> impl IntoElement {
    let (icon, words) = if descending {
        (IconName::ChevronDown, tr!("logs_tf.sort.descending"))
    } else {
        (IconName::ChevronUp, tr!("logs_tf.sort.ascending"))
    };
    div()
        .id(id)
        .aria_label(words)
        .test_support()
        .child(Icon::new(icon).xsmall())
}
