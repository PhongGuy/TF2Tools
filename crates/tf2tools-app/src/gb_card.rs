//! The GameBanana store card the HUD and crosshair stores share.

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, FontWeight, InteractiveElement as _, IntoElement, ObjectFit,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, StyledImage as _,
    TestSupportExt as _, Window, div, img, px,
};
use tf2tools_core::{Favorite, StoreCard, StoreKind};

use crate::counts::count_stat;
use crate::favorites::favorite_star;
use crate::i18n::tr;
use crate::ids;
use crate::library_mark::LibraryMark;
use crate::pages::common::{badge_rows, card_frame, card_top_radius, tag_button};
use crate::remote_images::RemoteImage;
use crate::store_detail::OnTag;
use crate::store_download::{ButtonHold, download_button_held};
use crate::widgets::labelled;

/// v5 shows at most this many tags on a GameBanana card.
const CARD_TAGS: usize = 3;

/// The tag rows each store's fixed card height holds: three for GameBanana HUDs, one for
/// Crosshairs.
fn tag_rows(kind: StoreKind) -> usize {
    match kind {
        StoreKind::Crosshairs => 1,
        StoreKind::CuratedHuds
        | StoreKind::GameBananaHuds
        | StoreKind::Sounds
        | StoreKind::Addons
        | _ => 3,
    }
}

/// What a click on the card or its button does.
pub type OpenCard = Rc<dyn Fn(&mut Window, &mut App)>;

/// A GameBanana store card as v5's HUD and crosshair stores draw it: the 16:9 thumbnail (else a
/// muted area with `placeholder`), the name with a check when `mark` is whole, "by {author}", up
/// to three tags, likes and views, and `download_button` reading `mark`'s label.
/// A click on the card calls `open` and the button calls `download`, spinning while `working`;
/// each tag is a button handing its text to `on_tag`.
#[expect(
    clippy::too_many_arguments,
    reason = "each argument is a separate part of the card"
)]
pub fn gamebanana_card(
    kind: StoreKind,
    card: &StoreCard,
    image: Option<RemoteImage>,
    mark: LibraryMark,
    placeholder: IconName,
    open: OpenCard,
    download: OpenCard,
    working: bool,
    on_tag: OnTag,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let tags: Vec<AnyElement> = card
        .tags
        .iter()
        .take(CARD_TAGS)
        .enumerate()
        .map(|(ix, t)| {
            let id = ids::store_card_tag(kind, &card.id, ix);
            tag_button(id, t.clone(), Rc::clone(&on_tag), window, cx)
        })
        .collect();
    let star = favorite_star(
        ids::store_favorite(kind, &card.id),
        Favorite::from_card(kind, card),
        cx,
    );
    let top = card_top_radius(cx);
    let theme = cx.theme();
    let hover = crate::theme::card_hover(theme);
    let shot = div()
        .id(ids::store_card_image(kind, &card.id))
        .test_support()
        .flex_none()
        .w_full()
        .aspect_ratio(16. / 9.)
        .overflow_hidden()
        .rounded_t(top)
        .relative()
        .bg(theme.muted)
        .flex()
        .items_center()
        .justify_center();
    let shot = match image {
        Some(RemoteImage::Ready(image)) => {
            shot.child(
                img(image)
                    .size_full()
                    .object_fit(ObjectFit::Cover)
                    .rounded_t(top),
            )
        }
        _ => shot.child(
            Icon::new(placeholder)
                .large()
                .text_color(theme.muted_foreground),
        ),
    };
    // The star rides the image's top right corner, so it never moves the card's text, on the
    // curated cards' backdrop so it reads over any image.
    let shot = shot.child(
        div()
            .absolute()
            .top_2()
            .right_2()
            .rounded_md()
            .bg(theme.background.opacity(0.8))
            .child(star),
    );
    // Only a whole item is owned; a partly held pack still offers its files.
    let in_library = mark == LibraryMark::Whole;
    // An owned item's button only opens it, so it promises no start while another downloads.
    let hold = match (working, in_library) {
        (true, _) => ButtonHold::Working,
        (false, true) => ButtonHold::Opens,
        (false, false) => ButtonHold::Free,
    };
    let button = download_button_held(
        kind,
        &card.id,
        mark.icon(),
        mark.label(),
        in_library,
        hold,
        move |window, cx| {
            // Kit buttons let clicks bubble, and the card behind would open the dialog too.
            cx.stop_propagation();
            download(window, cx);
        },
        cx,
    );
    // The grid already wraps this card in its `store_card` id, so the click target gets its own.
    card_frame(cx)
        .id(ids::GAMEBANANA_CARD)
        .cursor_pointer()
        // v5's hover:bg-accent/50, made opaque because a hover fill replaces the card's own.
        .hover(move |card| card.bg(hover))
        .on_click(move |_, window, cx| open(window, cx))
        .size_full()
        .flex()
        .flex_col()
        // The image starts at the card's top edge, clipped to its rounded corners.
        .overflow_hidden()
        .child(shot)
        .child(
            v_flex()
                .flex_1()
                .min_h_0()
                // v5's px-6 body under the image, its sections gap-6 apart.
                .p_6()
                .gap_6()
                // v5's CardHeader: 24 px name, 20 px author, its 6 px row gap and pb-2 below.
                .child(
                    v_flex()
                        .min_w_0()
                        .pb(px(14.))
                        .child(
                            h_flex()
                                .gap_1()
                                .child(labelled(
                                    div()
                                        .truncate()
                                        .line_height(px(24.))
                                        .font_weight(FontWeight::SEMIBOLD),
                                    ids::store_card_name(kind, &card.id),
                                    card.name.clone(),
                                ))
                                .children(in_library.then(|| {
                                    Icon::new(IconName::CircleCheck)
                                        .small()
                                        .text_color(theme.primary)
                                })),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_sm()
                                .line_height(px(20.))
                                .text_color(theme.muted_foreground)
                                .child(tr!(
                                    "addon_store.card.by",
                                    author = crate::i18n::format::credit(&card.author)
                                )),
                        ),
                )
                // v5's CardContent: the wrapped tags (left out when there are none), then mt-2
                // the text-xs stats.
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .pb_2()
                        .when(!card.tags.is_empty(), |content| {
                            content.child(
                                badge_rows(
                                    ids::store_card_tags(kind, &card.id),
                                    tag_rows(kind),
                                    px(4.),
                                )
                                .children(tags),
                            )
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
                                    ids::store_likes(kind, &card.id),
                                    IconName::ThumbsUp,
                                    card.like_count,
                                ))
                                .child(count_stat(
                                    ids::store_views(kind, &card.id),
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
