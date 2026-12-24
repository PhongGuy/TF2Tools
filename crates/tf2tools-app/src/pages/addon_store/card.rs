//! The card a GameBanana add-on tab draws for one item.

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, FontWeight, InteractiveElement as _, IntoElement, ObjectFit,
    ParentElement as _, Pixels, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledImage as _, TestSupportExt as _, Window, div, img, px, transparent_black,
};
use tf2tools_core::{AddonCard, StoreItemId, StoreKind};

use crate::counts::count_stat;
use crate::gb_addon_installs::GbAddonOffer;
use crate::i18n::tr;
use crate::ids;
use crate::pages::common::{
    BADGE_HEIGHT, badge_of, badge_rows, card_frame, card_top_radius, tag_button,
};
use crate::remote_images::RemoteImage;
use crate::store_detail::OnTag;
use crate::widgets::{card_title, labelled};

/// The card's text area under its thumbnail, laid out like `gb_card`: p-6 around an 82 px header
/// (two name lines, author, pb 14 px), gap-6, then the mt-2 stats row.
const CARD_TEXT_HEIGHT: Pixels = px(178.);

/// The gap between the author and the tag row, and the tag chips' own gap.
const TAG_GAP: Pixels = px(4.);

/// The room a reserved tag row takes: one badge row and its gap above.
fn tag_row_height() -> Pixels {
    BADGE_HEIGHT + TAG_GAP
}

/// The card's height at `width`: the 16:9 thumbnail and the text area, plus
/// one badge row when the card reserves a `tag_row`.
pub fn card_height(width: Pixels, tag_row: bool) -> Pixels {
    let base = width * (9. / 16.) + CARD_TEXT_HEIGHT;
    if tag_row {
        base + tag_row_height()
    } else {
        base
    }
}

/// The tags a card shows first: the free tags (no ": "), then the attribute tags such as
/// "Resolution: 1920x1080", each group in listing order.
pub fn display_tags(tags: &[String]) -> Vec<&str> {
    let (free, attributes): (Vec<&str>, Vec<&str>) = tags
        .iter()
        .map(String::as_str)
        .partition(|t| !t.contains(": "));
    free.into_iter().chain(attributes).collect()
}

/// The number a card shows under its author: the one its grid is sorted by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CardStat {
    /// The like count.
    Likes,
    /// The place by downloads, as "#12"; a card without a rank shows its likes. A grid that
    /// mixes sections names the card's section in `within`, since each section ranks its own
    /// items: "#12 in Skins".
    DownloadRank { within: Option<SharedString> },
}

/// What a click on the card does.
pub type OpenAddon = Rc<dyn Fn(&mut Window, &mut App)>;

/// A card's install badge: its text, and whether it takes the accent colour (an update waits).
#[derive(Debug, Clone)]
pub struct CardBadge {
    pub text: SharedString,
    pub accent: bool,
}

impl CardBadge {
    /// The offer's badge in the current language, for the offers `GbAddonOffer::badge` names:
    /// "Update" in the accent, or "In TF2".
    pub fn of_offer(offer: GbAddonOffer) -> Option<Self> {
        let text = match offer {
            GbAddonOffer::Update => tr!("addon_store.badge.update"),
            GbAddonOffer::Installed => tr!("addon_store.badge.installed"),
            GbAddonOffer::Install | GbAddonOffer::InstallAgain => return None,
        };
        Some(CardBadge {
            text,
            accent: offer == GbAddonOffer::Update,
        })
    }
}

/// A GameBanana add-on card: thumbnail (else the `placeholder` icon), name (tagged with
/// `badge`, "In TF2" or "Update", when given, else "Outdated" when obsolete), author and the
/// number `stat` names. A click calls `open`;
/// with `reveal`, a "Mature" cover hides the thumbnail and a click on the cover calls
/// `reveal` instead. A `star` rides the thumbnail's top right corner. With `on_tag`, a row of
/// up to three tag buttons sits under the author, each handing its tag to `on_tag`.
#[allow(clippy::too_many_arguments)]
pub fn gb_addon_card(
    section: &str,
    card: &AddonCard,
    image: Option<RemoteImage>,
    placeholder: IconName,
    stat: CardStat,
    badge: Option<CardBadge>,
    open: OpenAddon,
    reveal: Option<OpenAddon>,
    star: Option<AnyElement>,
    on_tag: Option<OnTag>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    // The tag buttons read the window's focus, so they are built before the theme is borrowed.
    let tags = on_tag.map(|on_tag| {
        let item = StoreItemId::GameBanana(card.id);
        let chips: Vec<AnyElement> = display_tags(&card.tags)
            .into_iter()
            .take(3)
            .enumerate()
            .map(|(ix, tag)| {
                let id = ids::store_card_tag(StoreKind::Addons, &item, ix);
                tag_button(id, tag.to_owned(), Rc::clone(&on_tag), window, cx)
            })
            .collect();
        // The row keeps its height when empty, so an untagged card's likes stay level.
        badge_rows(
            ids::store_card_tags(StoreKind::Addons, &item),
            1,
            TAG_GAP,
            chips,
        )
        .mt(TAG_GAP)
        .min_h(BADGE_HEIGHT)
    });
    let top = card_top_radius(cx);
    let theme = cx.theme();
    let hover = crate::theme::card_hover(theme);
    let shot = div()
        .id(ids::addon_gb_card_image(section, card.id))
        .test_support()
        .flex_none()
        .w_full()
        .aspect_ratio(16. / 9.)
        .overflow_hidden()
        .rounded_t(top)
        .bg(theme.muted)
        .relative()
        .flex()
        .items_center()
        .justify_center();
    let shot = match image {
        Some(RemoteImage::Ready(image)) => shot.child(
            img(image)
                .size_full()
                .object_fit(ObjectFit::Cover)
                .rounded_t(top),
        ),
        _ => shot.child(
            div()
                .id(ids::addon_gb_card_placeholder(section, card.id))
                .test_support()
                .child(
                    Icon::new(placeholder)
                        .large()
                        .text_color(theme.muted_foreground),
                ),
        ),
    };
    // The cover swallows its click, so revealing a thumbnail never opens the detail.
    let cover = reveal.map(|reveal| {
        h_flex()
            .id(ids::addon_gb_card_reveal(section, card.id))
            .test_support()
            .absolute()
            .inset_0()
            .rounded_t(top)
            .items_center()
            .justify_center()
            .gap_2()
            .bg(theme.background.opacity(0.4))
            .text_sm()
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme.foreground)
            .cursor_pointer()
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                reveal(window, cx);
            })
            .child(Icon::new(IconName::EyeOff))
            .child(tr!("addon_store.card.mature"))
    });
    // The star sits above the mature cover, so starring never needs a reveal first.
    let star = star.map(|star| div().absolute().top_2().right_2().child(star));
    let shot = shot.children(cover).children(star);
    // One status badge at most, so the name keeps its room on a narrow card; the install
    // badge wins over "Outdated".
    let outdated = (card.obsolete && badge.is_none()).then(|| {
        div().flex_none().child(badge_of(
            ids::addon_gb_card_outdated(section, card.id),
            Tag::secondary(),
            transparent_black(),
            tr!("addon_store.card.outdated"),
        ))
    });
    // An update waiting is the one state worth the accent colour; installed stays quiet.
    let installed = badge.map(|badge| {
        let tag = if badge.accent {
            Tag::primary()
        } else {
            Tag::secondary()
        };
        div().flex_none().child(badge_of(
            ids::addon_gb_card_badge(section, card.id),
            tag,
            transparent_black(),
            badge.text,
        ))
    });
    let rank = match stat {
        CardStat::DownloadRank { within } => card.download_rank.map(|rank| match within {
            Some(section) => tr!("addon_store.card.rank_in", rank = rank, section = section),
            None => tr!("addon_store.card.rank", rank = rank),
        }),
        CardStat::Likes => None,
    };
    let number = match rank {
        Some(rank) => h_flex()
            .gap_1()
            .items_center()
            .child(Icon::new(IconName::Download).xsmall())
            .child(labelled(
                div(),
                ids::addon_gb_card_rank(section, card.id),
                rank,
            ))
            .into_any_element(),
        None => count_stat(
            ids::addon_gb_card_likes(section, card.id),
            IconName::ThumbsUp,
            card.like_count,
        )
        .into_any_element(),
    };
    card_frame(cx)
        .id(ids::addon_gb_card(section, card.id))
        .accessibility_id(ids::addon_gb_card(section, card.id).to_string())
        .aria_label(card.name.clone())
        .test_support()
        .cursor_pointer()
        .hover(move |frame| frame.bg(hover))
        .on_click(move |_, window, cx| open(window, cx))
        .size_full()
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(shot)
        .child(
            v_flex()
                .h(CARD_TEXT_HEIGHT
                    + if tags.is_some() {
                        tag_row_height()
                    } else {
                        px(0.)
                    })
                .flex_none()
                .min_w_0()
                .p_6()
                .gap_6()
                // A one-line name leaves its second line's room above the stats, so the stats
                // of every card in a row line up.
                .justify_between()
                .child(
                    v_flex()
                        .min_w_0()
                        .pb(px(14.))
                        .child(
                            h_flex()
                                .min_w_0()
                                .gap_2()
                                .items_center()
                                .child(card_title(
                                    ids::addon_gb_card_name(section, card.id),
                                    card.name.clone(),
                                    px(24.),
                                ))
                                .children(outdated)
                                .children(installed),
                        )
                        .children(crate::i18n::format::credit(&card.author).map(|author| {
                            labelled(
                                div()
                                    .truncate()
                                    .text_sm()
                                    .line_height(px(20.))
                                    .text_color(theme.muted_foreground),
                                ids::addon_gb_card_author(section, card.id),
                                tr!("addon_store.card.by", author = author),
                            )
                        }))
                        .children(tags),
                )
                .child(
                    h_flex()
                        .mt_2()
                        .text_xs()
                        .line_height(px(16.))
                        .text_color(theme.muted_foreground)
                        .child(number),
                ),
        )
        .into_any_element()
}
