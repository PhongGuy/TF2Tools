//! The Sound Store's card: v5's `SoundStoreCard` as a fixed-height text card.

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, Size, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, WeakEntity, Window, div, px,
    transparent_black,
};
use tf2tools_core::{Favorite, StoreCard, StoreItemId, StoreKind};

use super::model::{LibraryMark, category_label};
use crate::audio::player::{PlayState, Player};
use crate::counts::count_stat;
use crate::favorites::favorite_star;
use crate::gb_card::OpenCard;
use crate::i18n::tr;
use crate::ids;
use crate::pages::common::{badge_rows, card_frame, card_top_radius, tag_badge, tag_button};
use crate::store_detail::OnTag;
use crate::store_download::{card_hold, download_button_held};
use crate::store_preview::play_preview;
use crate::widgets::{card_title, labelled};

/// v5 shows at most this many tags beside the category badge.
const CARD_TAGS: usize = 3;
/// The badges wrap onto at most this many rows; a badge past them is hidden whole.
const BADGE_ROWS: usize = 2;
/// The muted header band above the card's text.
const HEADER_HEIGHT: f32 = 56.;

/// What the page knows about a card beyond its store row.
#[derive(Debug, Clone, Copy)]
pub(super) struct CardState {
    /// Where this card's preview is in the player; `None` when the player holds another or none.
    pub playing: Option<PlayState>,
    /// How much of this item the library holds, as stored or downloaded this session.
    pub mark: LibraryMark,
    /// Whether the card's own Download click is still listing the item's files.
    pub working: bool,
}

/// One sound card's content (everything inside the shared `store_card` cell). A click on the
/// card calls `open` and its button calls `download`, spinning while `state.working`. Each tag
/// is a button handing its text to `on_tag`; the category badge stays plain.
#[expect(
    clippy::too_many_arguments,
    reason = "each argument is a separate part of the card"
)]
pub(super) fn sound_card(
    card: &StoreCard,
    state: CardState,
    player: &WeakEntity<Player>,
    open: OpenCard,
    download: OpenCard,
    on_tag: OnTag,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let play = play_button(card, state, player);
    // Only a whole item counts as owned; the detail reads a partly held pack's share itself.
    let whole = state.mark == LibraryMark::Whole;
    // An owned sound's button only opens it, so it promises no start while another downloads.
    let button = download_button_held(
        StoreKind::Sounds,
        &card.id,
        state.mark.icon(),
        state.mark.label(),
        whole,
        card_hold(state.working, whole),
        move |window, cx| {
            // Kit buttons let clicks bubble, and the card behind would open the dialog too.
            cx.stop_propagation();
            download(window, cx);
        },
        cx,
    );
    // The tags are built before the theme is borrowed, since a tag button reads `cx` itself.
    let tags: Vec<AnyElement> = card
        .tags
        .iter()
        .take(CARD_TAGS)
        .enumerate()
        .map(|(ix, t)| {
            let id = ids::store_card_tag(StoreKind::Sounds, &card.id, ix);
            tag_button(id, t.clone(), Rc::clone(&on_tag), window, cx)
        })
        .collect();
    let star = favorite_star(
        ids::store_favorite(StoreKind::Sounds, &card.id),
        Favorite::from_card(StoreKind::Sounds, card),
        cx,
    );
    let top = card_top_radius(cx);
    let theme = cx.theme();
    let hover = crate::theme::card_hover(theme);
    // The muted header is the card's image area, so tests and the pilot find it by that id.
    let header = div()
        .id(ids::store_card_image(StoreKind::Sounds, &card.id))
        .test_support()
        .flex_none()
        .w_full()
        .h(px(HEADER_HEIGHT))
        .rounded_t(top)
        .relative()
        .bg(theme.muted)
        .flex()
        .items_center()
        .justify_center()
        .child(
            Icon::new(IconName::Volume2)
                .with_size(Size::Size(px(24.)))
                .text_color(theme.muted_foreground.opacity(0.3)),
        )
        // The star rides the header's top right corner, clear of the name and play button.
        .child(div().absolute().top_2().right_2().child(star));
    let badge = category_label(card.category.as_deref()).map(|label| {
        tag_badge(
            ids::store_card_category(StoreKind::Sounds, &card.id),
            Tag::secondary(),
            transparent_black(),
            label,
        )
        .into_any_element()
    });
    let badges: Vec<AnyElement> = badge.into_iter().chain(tags).collect();
    // The grid already wraps this card in its `store_card` id, so the click target gets its own.
    card_frame(cx)
        .id(ids::SOUND_STORE_CARD_TARGET)
        .cursor_pointer()
        // v5's hover:bg-accent/50, made opaque because a hover fill replaces the card's own.
        .hover(move |card| card.bg(hover))
        .on_click(move |_, window, cx| open(window, cx))
        .size_full()
        .flex()
        .flex_col()
        // The header starts at the card's top edge, clipped to its rounded corners.
        .overflow_hidden()
        .child(header)
        .child(
            v_flex()
                .flex_1()
                .min_h_0()
                .p_6()
                .gap_6()
                // v5's row: the name-and-author column takes the width, the play button sits
                // right with its top on the name's (v5's items-start; the kit's h_flex centres).
                // Below it, v5's CardHeader pb-2 and the grid's 6 px row gap.
                .child(
                    h_flex()
                        .items_start()
                        .gap_2()
                        .pb(px(14.))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    h_flex()
                                        .min_w_0()
                                        .gap_1()
                                        .child(card_title(
                                            ids::store_card_name(StoreKind::Sounds, &card.id),
                                            card.name.clone(),
                                            px(24.),
                                        ))
                                        .children(whole.then(|| {
                                            Icon::new(IconName::CircleCheck)
                                                .small()
                                                .text_color(theme.primary)
                                        })),
                                )
                                .children(crate::i18n::format::credit(&card.author).map(
                                    |author| {
                                        labelled(
                                            div()
                                                .truncate()
                                                .text_sm()
                                                .line_height(px(20.))
                                                .text_color(theme.muted_foreground),
                                            ids::store_card_author(StoreKind::Sounds, &card.id),
                                            tr!("addon_store.card.by", author = author),
                                        )
                                    },
                                )),
                        )
                        .children(play),
                )
                // v5's CardContent: the category badge and tags wrapped gap-1.5 apart, then mt-2
                // the text-xs stats, over pb-2.
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .pb_2()
                        .when(!badges.is_empty(), |content| {
                            content.child(badge_rows(
                                ids::store_card_tags(StoreKind::Sounds, &card.id),
                                BADGE_ROWS,
                                px(6.),
                                badges,
                            ))
                        })
                        .child(
                            h_flex()
                                .flex_none()
                                .mt_2()
                                .gap_3()
                                .text_xs()
                                .line_height(px(16.))
                                .text_color(theme.muted_foreground)
                                .child(count_stat(
                                    ids::store_likes(StoreKind::Sounds, &card.id),
                                    IconName::ThumbsUp,
                                    card.like_count,
                                ))
                                .child(count_stat(
                                    ids::store_views(StoreKind::Sounds, &card.id),
                                    IconName::Eye,
                                    card.view_count,
                                )),
                        ),
                )
                // v5's footer: the button alone at the card's bottom, full width.
                .child(div().mt_auto().w_full().child(button)),
        )
        .into_any_element()
}

// v5 shows the play button only for a row with a preview; it toggles the page's player.
fn play_button(card: &StoreCard, state: CardState, player: &WeakEntity<Player>) -> Option<Button> {
    let StoreItemId::GameBanana(id) = card.id else {
        return None;
    };
    if !card.has_preview {
        return None;
    }
    let (player, name, author) = (player.clone(), card.name.clone(), card.author.clone());
    // The icon-only button names its action, so a screen reader and a test hear Play, Stop or
    // Cancel. While the preview downloads a 16 px spinner takes the icon's place; a button with
    // children pads like a labelled one, so `p_0` keeps it centred. The click still cancels.
    let button = Button::new(ids::store_play(StoreKind::Sounds, &card.id));
    let (button, action) = match state.playing {
        None => (button.icon(IconName::Play), tr!("sounds.button.play")),
        Some(PlayState::Playing) => (button.icon(IconName::Square), tr!("sounds.button.stop")),
        Some(PlayState::Loading) => (
            button.p_0().child(
                div()
                    .id(ids::store_play_spinner(StoreKind::Sounds, &card.id))
                    .test_support()
                    .child(Spinner::new()),
            ),
            tr!("sounds.button.cancel_preview"),
        ),
    };
    let button = button
        .ghost()
        .flex_none()
        .size(px(36.))
        .tooltip(action.clone())
        .accessibility_label(action)
        .on_click(move |_, _, cx| {
            // The card itself opens the detail, so the click stops here.
            cx.stop_propagation();
            if let Some(player) = player.upgrade() {
                play_preview(&player, id, &name, &author, cx);
            }
        });
    Some(button)
}
