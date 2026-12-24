//! Building blocks the pages share: v5's card frame, badges, empty state and skeletons.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::Button;
use gpui_kit::component::skeleton::Skeleton;
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, Size, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, Div, ElementId, EventEmitter, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, MouseButton, ParentElement, Pixels, Role, SharedString,
    StatefulInteractiveElement, Styled, TestSupportExt as _, Window, div, px, rgb,
    transparent_black,
};

use crate::i18n::tr;
use crate::ids;
use crate::shell::route::{NavigateTo, Page};
use crate::store_detail::OnTag;
use crate::widgets::labelled;
use crate::widgets::tip::tip;

/// v5's size-sm button with an icon (h-8 px-2.5): kit Medium height with this padding.
pub(super) const SM_ICON_PX: Pixels = px(10.);

/// Tailwind orange-500, v5's HUD conflict box and melee slot colour.
pub(crate) const ORANGE_500: u32 = 0xf97316;

/// Tailwind yellow-500, v5's sound and crosshair conflicts colour.
pub(super) const YELLOW_500: u32 = 0xeab308;

// v5's shadcn Card frame: a bordered, rounded panel on the group-box background.
pub(crate) fn card_frame(cx: &App) -> Div {
    let theme = cx.theme();
    div()
        .rounded(theme.radius_lg)
        .border_1()
        .border_color(theme.border)
        .bg(theme.group_box)
        .shadow_sm()
}

/// The radius for a picture flush with a `card_frame`'s top: the frame's own, inside its border.
/// A parent clips only to a rectangle, so the picture area and its image each take it.
pub(crate) fn card_top_radius(cx: &App) -> Pixels {
    cx.theme().radius_lg - px(1.)
}

/// A red trash can for a delete button, plain while the button is `disabled`: a colour set on the
/// icon would outlive the kit's disabled style.
pub(crate) fn trash_icon(disabled: bool, cx: &App) -> Icon {
    Icon::new(IconName::Trash).when(!disabled, |icon| icon.text_color(cx.theme().danger))
}

// shadcn's Badge, as the header draws it, labelled with its text for the tests and the pilot.
pub(crate) fn badge_of(
    id: impl Into<ElementId>,
    tag: Tag,
    border: Hsla,
    text: impl Into<SharedString>,
) -> impl IntoElement {
    let text = text.into();
    status(id, text.clone()).child(pill(tag, border, text, false))
}

/// `badge_of` for a store card's tag row: capped at the row's width, an overlong tag ends in an
/// ellipsis instead of running out. Status badges elsewhere keep their full text.
pub(crate) fn tag_badge(
    id: impl Into<ElementId>,
    tag: Tag,
    border: Hsla,
    text: impl Into<SharedString>,
) -> impl IntoElement {
    let text = text.into();
    status(id, text.clone())
        .min_w_0()
        .max_w_full()
        .overflow_hidden()
        .child(pill(tag, border, text, true))
}

// The badge's labelled wrapper, a status the tests and the pilot find by its text.
fn status(
    id: impl Into<ElementId>,
    text: SharedString,
) -> impl IntoElement + ParentElement + Styled {
    div()
        .id(id)
        .role(Role::Status)
        .aria_label(text)
        .test_support()
}

/// `badge_of`'s pill height: text-xs at 1.25 leading, py-0.5 and the 1 px border.
pub(crate) const BADGE_HEIGHT: Pixels = px(21.);

/// v5's `flex flex-wrap` badge row, `gap` apart both ways, capped at `rows` rows: a badge that
/// would start a row past the cap is clipped away whole. Test-supported under `id`.
pub(crate) fn badge_rows(
    id: impl Into<ElementId>,
    rows: usize,
    gap: Pixels,
) -> impl IntoElement + ParentElement + Styled {
    // Rows sit BADGE_HEIGHT + gap apart, so one past the cap starts below max_h and shows nothing.
    div()
        .id(id)
        .test_support()
        .flex()
        .flex_wrap()
        .gap(gap)
        .min_w_0()
        .max_h(BADGE_HEIGHT * rows as f32 + gap * rows.saturating_sub(1) as f32)
        .overflow_hidden()
}

/// v5's FilterBadge: `badge_of`'s 21 px pill, filled primary with a transparent border while
/// `active`, outline (foreground text, border colour) otherwise; a button whose a11y `selected`
/// is `active`, on the tab order with Enter and Space as a click. The caller adds the click.
pub(crate) fn filter_badge<I: Into<ElementId>, T: Into<SharedString>>(
    id: I,
    active: bool,
    text: T,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement + StatefulInteractiveElement + Styled + use<I, T> {
    let id = id.into();
    let text = text.into();
    let theme = cx.theme();
    let (tag, border) = if active {
        (Tag::primary(), transparent_black())
    } else {
        (
            Tag::secondary().outline().text_color(theme.foreground),
            theme.border,
        )
    };
    let (button, border) = badge_button(id, text.clone(), Some(active), border, window, cx);
    button.child(pill(tag, border, text, false))
}

/// `filter_badge` filled, for an applied filter a click removes: the text truncates within the
/// width the caller caps and a trailing X says so. The caller adds the click.
pub(crate) fn removable_filter_badge<I: Into<ElementId>, T: Into<SharedString>>(
    id: I,
    text: T,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement + StatefulInteractiveElement + Styled + use<I, T> {
    let text = text.into();
    let (button, border) = badge_button(
        id.into(),
        text.clone(),
        Some(true),
        transparent_black(),
        window,
        cx,
    );
    let x = Icon::new(IconName::X).size_3().flex_none();
    let body = pill_body(Tag::primary(), border, text, true)
        .gap_1()
        .child(x);
    button.min_w_0().overflow_hidden().child(steady(body))
}

/// A store tag as a button: `tag_badge`'s outline pill, truncating at its row's width with the
/// whole tag in a tooltip, on the tab order with Enter and Space as a click. A click stops there, so the card behind stays
/// shut, and hands the tag text to `on_tag`.
pub(crate) fn tag_button(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    on_tag: OnTag,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let theme = cx.theme();
    let tag = Tag::secondary().outline().text_color(theme.foreground);
    let border = theme.border;
    styled_tag_button(id, text, tag, border, on_tag, window, cx)
}

/// `tag_button` drawn as `tag` with `border`, for a row whose badges are not outlined.
pub(crate) fn styled_tag_button(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    tag: Tag,
    border: Hsla,
    on_tag: OnTag,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let text = text.into();
    let (button, border) = badge_button(id.into(), text.clone(), None, border, window, cx);
    let clicked = text.clone();
    button
        .min_w_0()
        .max_w_full()
        .overflow_hidden()
        .cursor_pointer()
        .tooltip(tip(ids::STORE_TAG_TIP, text.clone()))
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            on_tag(&clicked, window, cx);
        })
        .child(pill(tag, border, text, true))
        .into_any_element()
}

// The focusable button the clickable badges share, labelled `text` and a11y `selected` when
// given, and the border its pill takes: `border`, or the ring while focused. A click does not
// take focus, as on the kit Button.
fn badge_button(
    id: ElementId,
    text: SharedString,
    selected: Option<bool>,
    border: Hsla,
    window: &mut Window,
    cx: &mut App,
) -> (
    impl IntoElement + StatefulInteractiveElement + Styled + ParentElement + use<>,
    Hsla,
) {
    let focus = window
        .use_keyed_state(id.clone(), cx, |_, cx| cx.focus_handle().tab_stop(true))
        .read(cx)
        .clone();
    let border = if focus.is_focused(window) {
        cx.theme().ring
    } else {
        border
    };
    let button = div()
        .id(id)
        .role(Role::Button)
        .aria_label(text)
        .when_some(selected, |button, selected| button.aria_selected(selected))
        .test_support()
        .track_focus(&focus)
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default());
    (button, border)
}

/// Wraps `child` in a same-bounds div whose hover lifts opacity by 1 / 0.9, cancelling the kit
/// Tag's own 0.9 hover dim (nested opacities multiply), since v5's span badges never dim.
pub(crate) fn steady(child: impl IntoElement) -> Div {
    div().hover(|style| style.opacity(1. / 0.9)).child(child)
}

// The shadcn Badge body both badges share: a rounded tag, px-2 py-0.5, medium text, steady;
// `truncate` lets it shrink below its text and end in an ellipsis.
fn pill(tag: Tag, border: Hsla, text: SharedString, truncate: bool) -> Div {
    steady(pill_body(tag, border, text, truncate))
}

// `pill`'s tag before the steady wrapper, open for a trailing child.
fn pill_body(tag: Tag, border: Hsla, text: SharedString, truncate: bool) -> Tag {
    let tag = tag
        .rounded_full()
        .border_color(border)
        .px_2()
        .py_0p5()
        .font_weight(FontWeight::MEDIUM);
    if truncate {
        tag.min_w_0().child(div().truncate().child(text))
    } else {
        tag.child(text)
    }
}

/// Shuts `button`, an action that writes into the game, while `has_tf2` is false and says why
/// on hover. Call it after the button's own `disabled`, which it would otherwise lose to.
pub(crate) fn needs_tf2(button: Button, has_tf2: bool) -> Button {
    if has_tf2 {
        button
    } else {
        button
            .disabled(true)
            .tooltip(tr!("common.tf2_missing.needs_tf2"))
    }
}

/// v5's orange "TF2 not found" alert with `body` below the title; the caller decides when.
pub(crate) fn no_tf2_warning(
    id: &'static str,
    body: impl Into<SharedString>,
    cx: &App,
) -> AnyElement {
    tf2_alert(id, body.into(), None, cx)
}

/// `no_tf2_warning` with an "Open Settings" button (`settings_id`) that asks the shell for
/// the Settings page, for pages whose actions wait on the TF2 folder.
pub(crate) fn no_tf2_notice<T: EventEmitter<NavigateTo>>(
    id: &'static str,
    settings_id: &'static str,
    body: impl Into<SharedString>,
    cx: &mut Context<T>,
) -> AnyElement {
    let settings = Button::new(settings_id)
        .outline()
        .small()
        .label(tr!("common.tf2_missing.open_settings"))
        .on_click(cx.listener(|_, _, _, cx| cx.emit(NavigateTo(Page::Settings))));
    tf2_alert(id, body.into(), Some(settings.into_any_element()), cx)
}

// The orange alert; its title fits a folder never set and a saved folder that moved away.
fn tf2_alert(
    id: &'static str,
    body: SharedString,
    action: Option<AnyElement>,
    cx: &App,
) -> AnyElement {
    let orange: Hsla = rgb(ORANGE_500).into();
    let muted = cx.theme().muted_foreground;
    let title = tr!("common.tf2_missing.title");
    h_flex()
        .id(id)
        .role(Role::Alert)
        .aria_label(title.clone())
        .test_support()
        .items_start()
        .gap_3()
        .p_4()
        .rounded(cx.theme().radius_lg)
        .border_1()
        .border_color(orange.opacity(0.5))
        .bg(orange.opacity(0.1))
        .child(
            Icon::new(IconName::TriangleAlert)
                .with_size(Size::Size(px(20.)))
                .text_color(orange)
                .mt_0p5()
                .flex_none(),
        )
        .child(
            v_flex()
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(orange)
                        .child(title),
                )
                .child(div().text_sm().text_color(muted).child(body))
                .children(action.map(|action| div().mt_3().child(action))),
        )
        .into_any_element()
}

/// v5's EmptyState in a Card (`STORE_EMPTY_CARD`): a 48 px `icon` (`STORE_EMPTY_ICON`), the
/// title labelled `title_id`, then the muted description, labelled `description_id` when given.
pub(crate) fn empty_state_card(
    title_id: &'static str,
    icon: IconName,
    title: impl Into<SharedString>,
    description_id: Option<&'static str>,
    description: impl Into<SharedString>,
    cx: &App,
) -> AnyElement {
    empty_state_with_action(title_id, icon, title, description_id, description, None, cx)
}

/// `empty_state_card` with v5's EmptyState `action` (a button) 16 px under the description.
pub(crate) fn empty_state_with_action(
    title_id: &'static str,
    icon: IconName,
    title: impl Into<SharedString>,
    description_id: Option<&'static str>,
    description: impl Into<SharedString>,
    action: Option<AnyElement>,
    cx: &App,
) -> AnyElement {
    let muted = cx.theme().muted_foreground;
    let description = description.into();
    let text = div()
        .mt_1()
        .max_w(px(384.))
        .text_sm()
        .text_center()
        .text_color(muted);
    let description = match description_id {
        Some(id) => labelled(text, id, description).into_any_element(),
        None => text.child(description).into_any_element(),
    };
    // v5 pads three layers: the Card by py-6, its CardContent and the EmptyState by py-12 each.
    card_frame(cx)
        .id(ids::STORE_EMPTY_CARD)
        .test_support()
        .w_full()
        .py_6()
        .child(
            v_flex().px_6().py_12().items_center().child(
                v_flex()
                    .py_12()
                    .items_center()
                    .child(
                        div().id(ids::STORE_EMPTY_ICON).test_support().mb_4().child(
                            Icon::new(icon)
                                .with_size(Size::Size(px(48.)))
                                .text_color(muted),
                        ),
                    )
                    .child(labelled(
                        div().text_lg().font_weight(FontWeight::SEMIBOLD),
                        title_id,
                        title,
                    ))
                    .child(description)
                    .children(action.map(|action| div().mt_4().child(action))),
            ),
        )
        .into_any_element()
}

/// v5's library EmptyState in a Card: a 48 px `icon`, the title labelled `id`, the muted
/// `description` when given, and the `actions` row under it, as v5's action slot sat.
pub(crate) fn library_empty_state(
    id: &'static str,
    icon: IconName,
    title: SharedString,
    description: Option<SharedString>,
    actions: Option<AnyElement>,
    cx: &App,
) -> AnyElement {
    let muted = cx.theme().muted_foreground;
    card_frame(cx)
        .py_6()
        .child(
            v_flex().items_center().px_6().py_8().child(
                v_flex()
                    .items_center()
                    .py_12()
                    .child(
                        Icon::new(icon)
                            .with_size(Size::Size(px(48.)))
                            .text_color(muted)
                            .mb_4(),
                    )
                    .child(labelled(
                        div().text_lg().font_weight(FontWeight::SEMIBOLD),
                        id,
                        title,
                    ))
                    .children(description.map(|description| {
                        div()
                            .mt_1()
                            .max_w(px(384.))
                            .text_sm()
                            .text_center()
                            .text_color(muted)
                            .child(description)
                    }))
                    .children(actions.map(|row| div().mt_4().child(row))),
            ),
        )
        .into_any_element()
}

/// What tops a skeleton card, as v5's store cards are topped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SkeletonTop {
    /// Nothing: the addon cards.
    None,
    /// A 16:9 image block: the HUD and crosshair cards.
    Image,
    /// A muted 56 px band around a 24 px square: the sound cards' icon header.
    Icon,
}

/// `count` pulsing placeholder cards (`ids::skeleton_card(i)`) in a `columns`-wide grid labelled
/// `label` under `id`, each topped by `top`.
pub(crate) fn skeleton_cards(
    id: &'static str,
    label: impl Into<SharedString>,
    count: usize,
    columns: usize,
    top: SkeletonTop,
    cx: &App,
) -> AnyElement {
    let radius = cx.theme().radius;
    let (muted, muted_foreground) = (cx.theme().muted, cx.theme().muted_foreground);
    // v5's skeleton Card: an optional image block, a title bar, two text bars, a button bar.
    let card = |ix: usize| {
        card_frame(cx)
            .id(ids::skeleton_card(ix))
            .test_support()
            .overflow_hidden()
            .flex()
            .flex_col()
            .map(|card| match top {
                SkeletonTop::None => card,
                SkeletonTop::Image => {
                    card.child(Skeleton::new().w_full().h_auto().aspect_ratio(16. / 9.))
                }
                SkeletonTop::Icon => card.child(
                    h_flex().h(px(56.)).justify_center().bg(muted).child(
                        Skeleton::new()
                            .size_6()
                            .rounded(radius)
                            .bg(muted_foreground.opacity(0.1)),
                    ),
                ),
            })
            .child(
                v_flex()
                    .p_6()
                    .gap_6()
                    .child(Skeleton::new().h_5().w(px(128.)).rounded(radius))
                    .child(
                        v_flex()
                            .gap_2()
                            .child(Skeleton::new().rounded(radius))
                            .child(Skeleton::new().w_2_3().rounded(radius)),
                    )
                    .child(Skeleton::new().h_8().rounded(radius)),
            )
    };
    div()
        .id(id)
        .role(Role::Status)
        .aria_label(label.into())
        .test_support()
        .grid()
        .grid_cols(columns as u16)
        .gap_4()
        .children((0..count).map(card))
        .into_any_element()
}
