//! The Sound Store's detail body: v5's sound detail under the shared file list.

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::Button;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, Size, h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _,
    TestSupportExt as _, WeakEntity, Window, div, transparent_black,
};
use tf2tools_core::{StoreFile, StoreItem, StoreItemId, StoreKind};

use super::model::category_label;
use crate::audio::player::{PlayState, Player};
use crate::counts::count_stat;
use crate::i18n::tr;
use crate::ids;
use crate::pages::common::{badge_of, tag_button};
use crate::pages::hud_store::bodies::{added_text, gamebanana_link};
use crate::store_detail::{DetailBody, DetailItem, OnTag, closing_detail};
use crate::store_download::StoreDownloads;
use crate::store_pack::{PackFlavour, PackTarget, open_pack_dialog, text as pack_text};
use crate::store_preview::{play_preview, preview_key};
use crate::widgets::labelled;

/// v5's sound detail: the added date, category badge, likes and views, a "Play Preview" /
/// "Cancel" / "Stop Preview" button (`ids::STORE_PREVIEW`, only with a preview URL) toggling
/// `player`, and the tags. With `on_tag` each tag is a button that closes the dialog and hands its
/// text there. The header links to the item's GameBanana page. Every file row also gets "Choose
/// sounds", which opens that file's pack dialog over the detail.
pub fn sound_body(player: WeakEntity<Player>, on_tag: Option<OnTag>) -> DetailBody {
    let on_tag = on_tag.map(closing_detail);
    let pack_player = player.clone();
    DetailBody::new(move |item: &StoreItem, window: &mut Window, cx: &mut App| {
        // The tags are built before the theme is borrowed, since a tag button reads `cx` itself.
        let tags: Vec<AnyElement> = item
            .tags()
            .iter()
            .enumerate()
            .map(|(ix, t)| {
                let id = ids::store_detail_tag("tags", ix);
                if let Some(on_tag) = &on_tag {
                    return tag_button(id, t.clone(), Rc::clone(on_tag), window, cx);
                }
                let theme = cx.theme();
                badge_of(
                    id,
                    Tag::secondary().outline().text_color(theme.foreground),
                    theme.border,
                    t.clone(),
                )
                .into_any_element()
            })
            .collect();
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        // An empty category reads as "Sound", as on the card, never as an empty badge.
        let summary = h_flex()
            .gap_3()
            .items_center()
            .text_sm()
            .text_color(muted)
            .child(badge_of(
                ids::STORE_DETAIL_CATEGORY,
                Tag::secondary(),
                transparent_black(),
                category_label(item.category()),
            ))
            .child(count_stat(
                ids::STORE_DETAIL_LIKES,
                IconName::ThumbsUp,
                item.like_count(),
            ))
            .child(count_stat(
                ids::STORE_DETAIL_VIEWS,
                IconName::Eye,
                item.view_count(),
            ));
        // The upload date leads, in the HUD Store's "Added <date>" wording; an unknown (zero)
        // date has no line rather than reading as 1970.
        let added = (item.date_added() > 0)
            .then(|| added_text(item.date_added()))
            .flatten()
            .map(|text| {
                labelled(
                    div().text_sm().text_color(muted),
                    ids::STORE_DETAIL_ADDED,
                    text,
                )
            });
        v_flex()
            .gap_3()
            .children(added)
            .child(summary)
            // The column stretches its children; the row keeps the button as wide as its label.
            .children(preview_button(&player, item, cx).map(|b| h_flex().child(b)))
            .child(h_flex().gap_1p5().flex_wrap().children(tags))
            .into_any_element()
    })
    .with_action(|item, _, _| gamebanana_link(item))
    .with_file_action(move |item, index, file, _, cx| {
        choose_button(&pack_player, item, index, file, cx)
    })
}

/// A file row's "Choose sounds": it opens the file's pack dialog, and waits while any download runs.
fn choose_button(
    player: &WeakEntity<Player>,
    item: &DetailItem,
    index: usize,
    file: &StoreFile,
    cx: &App,
) -> Option<AnyElement> {
    let StoreItemId::GameBanana(gb) = item.id else {
        return None;
    };
    let busy = StoreDownloads::global(cx).is_some_and(|d| d.read(cx).is_busy());
    let label = pack_text::choose(StoreKind::Sounds);
    let target = PackTarget {
        gb,
        name: item.name.clone(),
        file_index: index,
        file: file.clone(),
    };
    let player = player.clone();
    let button = Button::new(ids::store_pack_choose(index))
        .outline()
        .label(label.clone())
        .accessibility_label(label)
        .disabled(busy)
        .on_click(move |_, window, cx| {
            open_pack_dialog(
                target.clone(),
                PackFlavour::Sounds(player.clone()),
                window,
                cx,
            );
        });
    Some(button.into_any_element())
}

// The button's 16 px icon, drawn as a child so it sits before the text slot.
fn icon(name: IconName) -> AnyElement {
    Icon::new(name).with_size(Size::Medium).into_any_element()
}

// Toggles the page's player on this sound's preview. It reads "Play Preview", "Cancel" with a
// spinner while the bytes download, then "Stop Preview" while the preview plays.
fn preview_button(player: &WeakEntity<Player>, item: &StoreItem, cx: &App) -> Option<Button> {
    let StoreItemId::GameBanana(id) = *item.id() else {
        return None;
    };
    item.preview_url().filter(|url| !url.is_empty())?;
    let state = player
        .upgrade()
        .and_then(|p| p.read(cx).state_of(&preview_key(id)));
    let (player, name, author) = (
        player.clone(),
        item.name().to_owned(),
        item.author().to_owned(),
    );
    let play = tr!("sound_store.preview.play");
    let cancel = tr!("sounds.button.cancel_preview");
    let stop = tr!("sound_store.preview.stop");
    let (lead, shown) = match state {
        None => (icon(IconName::Play), play.clone()),
        Some(PlayState::Playing) => (icon(IconName::Square), stop.clone()),
        Some(PlayState::Loading) => (
            div()
                .id(ids::STORE_PREVIEW_SPINNER)
                .test_support()
                .child(Spinner::new())
                .into_any_element(),
            cancel.clone(),
        ),
    };
    // The text slot is as wide as the widest of the three labels in this locale: the others sit
    // in it with no height and hidden, so the button keeps one width through every state.
    let slot = v_flex()
        .items_center()
        .child(labelled(
            div().whitespace_nowrap(),
            ids::STORE_PREVIEW_LABEL,
            shown.clone(),
        ))
        .children(
            [play, cancel, stop]
                .map(|text| div().h_0().invisible().whitespace_nowrap().child(text)),
        );
    let button = Button::new(ids::STORE_PREVIEW)
        .outline()
        .child(lead)
        .child(slot)
        .accessibility_label(shown);
    let button = button.on_click(move |_, _, cx| {
        if let Some(player) = player.upgrade() {
            play_preview(&player, id, &name, &author, cx);
        }
    });
    Some(button)
}
