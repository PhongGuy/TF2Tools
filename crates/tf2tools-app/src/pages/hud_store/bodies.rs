//! The HUD stores' detail bodies: what the dialog shows under the carousel.

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, Size, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, Div, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window, div, px,
    transparent_black,
};
use tf2tools_core::{StoreItem, StoreItemId};

use super::curated::{CuratedHud, Facet, Os, social_url};
use crate::counts::count_stat;
use crate::gb_card::{resolutions_line, store_tags};
use crate::i18n::{format, labelled, separated, tr};
use crate::ids;
use crate::links::gamebanana_page;
use crate::pages::common::{badge_of, styled_tag_button};
use crate::store_detail::{DetailBody, OnTag, closing_detail};
use crate::widgets::tip::tip;

/// Selects a curated facet value: the Curated tab's handler for its flag and tag chips.
pub type OnFacet = Rc<dyn Fn(Facet, &str, &mut Window, &mut App)>;

/// A curated HUD: release date, flags, OS / gamemodes / resolutions, tags, socials, and its
/// Repository button beside the name. With `on_facet` each flag and tag is a button that closes
/// the dialog and selects that value on its facet.
pub fn curated_body(on_facet: Option<OnFacet>) -> DetailBody {
    let on = |facet: Facet| {
        on_facet.clone().map(|on_facet| {
            closing_detail(
                Rc::new(move |value: &str, window: &mut Window, cx: &mut App| {
                    on_facet(facet, value, window, cx);
                }) as OnTag,
            )
        })
    };
    let (on_flag, on_tag) = (on(Facet::Flag), on(Facet::Tag));
    DetailBody::new(move |item: &StoreItem, window: &mut Window, cx: &mut App| {
        let Some(hud) = CuratedHud::from_item(item) else {
            return div().into_any_element();
        };
        let socials: Vec<(String, String, String)> = hud
            .socials
            .iter()
            .filter_map(|(key, value)| {
                Some((key.clone(), social_label(key), social_url(key, value)?))
            })
            .collect();
        v_flex()
            .gap_3()
            .children(
                hud.release_date
                    .as_deref()
                    .map(|d| date_row(cx, released_text(d))),
            )
            .children(tag_row(
                "flags",
                &hud.flags,
                false,
                on_flag.as_ref(),
                window,
                cx,
            ))
            .children(trait_rows(&hud).into_iter().map(|row| text_row(cx, row)))
            .children(tag_row(
                "tags",
                &hud.tags,
                true,
                on_tag.as_ref(),
                window,
                cx,
            ))
            .children((!socials.is_empty()).then(|| link_row(socials)))
            .into_any_element()
    })
    .with_action(|item, _, _| {
        let repo = CuratedHud::from_item(item)?.repo?;
        Some(link_button("repo", tr!("hud_store.detail.repository"), repo).into_any_element())
    })
    .with_mark(|item, _, cx| {
        CuratedHud::from_item(item)?
            .verified
            .then(|| verified_check(cx))
    })
    .with_byline(|item| CuratedHud::from_item(item).map(|hud| byline(&hud)))
}

/// v5's author line: the author, then each contributor, in the language's list form.
pub fn byline(hud: &CuratedHud) -> String {
    let names: Vec<&str> = std::iter::once(hud.author.as_str())
        .chain(hud.contributors.iter().map(String::as_str))
        .filter(|name| !name.is_empty())
        .collect();
    separated(&names)
}

/// The verified mark's icon, a badge of its own: the round check means "In TF2" or "In Library".
pub const VERIFIED_ICON: IconName = IconName::BadgeCheck;

// The verified mark: a size-5 icon in the primary colour, named and explained on hover.
fn verified_check(cx: &App) -> AnyElement {
    let label = tr!("hud_store.detail.verified");
    div()
        .id(ids::STORE_DETAIL_VERIFIED)
        .aria_label(label.clone())
        .test_support()
        .flex()
        .flex_none()
        .tooltip(tip(ids::STORE_DETAIL_VERIFIED_TIP, label))
        .child(
            Icon::new(VERIFIED_ICON)
                .with_size(Size::Size(px(20.)))
                .text_color(cx.theme().primary),
        )
        .into_any_element()
}

/// A curated HUD's OS, gamemode and resolution lines, each "Label: a, b" in the current
/// language; a trait the HUD leaves empty has no line. Systems read as their proper names.
pub fn trait_rows(hud: &CuratedHud) -> Vec<String> {
    let os: Vec<&str> = hud
        .os
        .iter()
        .map(|raw| Os::from_key(raw).map_or(raw.as_str(), |os| os.name()))
        .collect();
    let gamemodes: Vec<&str> = hud.gamemodes.iter().map(String::as_str).collect();
    let resolutions: Vec<&str> = hud.resolutions.iter().map(String::as_str).collect();
    [
        (tr!("hud_store.detail.os"), os),
        (tr!("hud_store.detail.gamemodes"), gamemodes),
        (tr!("hud_store.detail.resolutions"), resolutions),
    ]
    .into_iter()
    .filter(|(_, values)| !values.is_empty())
    .map(|(name, values)| labelled(name, separated(&values)))
    .collect()
}

/// A GameBanana HUD: added date, likes and views, tags, one line listing its resolutions, and
/// its GameBanana button beside the name. With `on_tag` each tag is a button that closes the
/// dialog and hands its text there; the resolutions are plain text.
pub fn gamebanana_body(on_tag: Option<OnTag>) -> DetailBody {
    let on_tag = on_tag.map(closing_detail);
    DetailBody::new(move |item: &StoreItem, window: &mut Window, cx: &mut App| {
        let (resolutions, tags) = store_tags(item.kind(), item.tags());
        let tags: Vec<String> = tags.into_iter().map(str::to_owned).collect();
        let resolutions = (!resolutions.is_empty()).then(|| {
            crate::widgets::labelled(
                div().text_sm().text_color(cx.theme().muted_foreground),
                ids::STORE_DETAIL_RESOLUTIONS,
                resolutions_line(&resolutions),
            )
        });
        v_flex()
            .gap_3()
            .children(added_text(item.date_added()).map(|a| date_row(cx, a)))
            // v5's Stats row: the like and view counts as icon stats.
            .child(
                h_flex()
                    .gap_3()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(count_stat(
                        ids::STORE_DETAIL_LIKES,
                        IconName::ThumbsUp,
                        item.like_count(),
                    ))
                    .child(count_stat(
                        ids::STORE_DETAIL_VIEWS,
                        IconName::Eye,
                        item.view_count(),
                    )),
            )
            .children(tag_row("tags", &tags, true, on_tag.as_ref(), window, cx))
            .children(resolutions)
            .into_any_element()
    })
    .with_action(|item, _, _| gamebanana_link(item))
}

/// The detail header's GameBanana button for a GameBanana item with a profile page, else `None`.
pub fn gamebanana_link(item: &StoreItem) -> Option<AnyElement> {
    let (StoreItemId::GameBanana(id), url) = (item.id(), item.profile_url()) else {
        return None;
    };
    (!url.is_empty()).then(|| {
        link_button(
            "gamebanana",
            tr!("addon_detail.open"),
            gamebanana_page(url, *id),
        )
        .into_any_element()
    })
}

/// "Added May 3, 2026" for a GameBanana upload time (UTC date), or None when it does not parse.
pub fn added_text(unix: i64) -> Option<SharedString> {
    chrono::DateTime::from_timestamp(unix, 0).map(|d| {
        tr!(
            "hud_store.added",
            date = format::month_day_year(d.date_naive())
        )
    })
}

/// "Released Apr 1, 2015" for hud-db's ISO release date, worded as GameBanana's added date;
/// a date that does not parse reads as hud-db wrote it.
pub fn released_text(date: &str) -> SharedString {
    let date = chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").map_or_else(
        |_| SharedString::from(date.to_owned()),
        format::month_day_year,
    );
    tr!("hud_store.detail.released", date = date)
}

// Both HUD stores' date line, under one id so the two details read alike.
fn date_row(cx: &App, text: SharedString) -> impl IntoElement {
    crate::widgets::labelled(
        div().text_sm().text_color(cx.theme().muted_foreground),
        ids::STORE_DETAIL_DATE,
        text,
    )
}

fn text_row(cx: &App, text: impl Into<SharedString>) -> Div {
    div()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
}

// v5's header link: an outline button with the ExternalLink icon, opening `url` in the browser.
fn link_button(key: &str, label: impl Into<SharedString>, url: String) -> Button {
    Button::new(ids::store_detail_link(key))
        .outline()
        .icon(IconName::ExternalLink)
        .label(label)
        .on_click(move |_, _, cx| cx.open_url(&url))
}

/// v5's icon for a curated HUD social, by its key: Discord a message bubble, Support a heart,
/// any other an external-link arrow.
pub fn social_icon(key: &str) -> IconName {
    match key {
        "discord" => IconName::MessageCircle,
        "support" => IconName::Heart,
        _ => IconName::ExternalLink,
    }
}

// The HUD's socials as ghost buttons, each opening its URL; (key, label, url). The ids carry a
// `social:` prefix so a social named "repo" never shares the header button's id. v5 leads each
// with a 14 px icon 6 px before the label; the kit's own icon slot can carry neither an id nor that
// gap, so icon and label ride in one child row and the button keeps its name for screen readers.
fn link_row(links: Vec<(String, String, String)>) -> impl IntoElement {
    h_flex()
        .gap_2()
        .flex_wrap()
        .children(links.into_iter().map(|(key, label, url)| {
            let icon = div()
                .id(ids::store_detail_social_icon(&key))
                .test_support()
                .flex()
                .flex_none()
                .child(Icon::new(social_icon(&key)).with_size(Size::Size(px(14.))));
            let text = div()
                .id(ids::store_detail_social_label(&key))
                .test_support()
                .child(label.clone());
            Button::new(ids::store_detail_link(&format!("social:{key}")))
                .ghost()
                .accessibility_label(label)
                .child(h_flex().gap_1p5().child(icon).child(text))
                .on_click(move |_, _, cx| cx.open_url(&url))
        }))
}

// v5's flags are secondary badges and its tags outline ones, the cards' badges, keyed by `row`.
// With `on_tag` each is a tag button in the same look.
fn tag_row(
    row: &'static str,
    values: &[String],
    outline: bool,
    on_tag: Option<&OnTag>,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    if values.is_empty() {
        return None;
    }
    let chips: Vec<AnyElement> = values
        .iter()
        .enumerate()
        .map(|(ix, v)| {
            let id = ids::store_detail_tag(row, ix);
            let theme = cx.theme();
            let (tag, border) = if outline {
                (
                    Tag::secondary().outline().text_color(theme.foreground),
                    theme.border,
                )
            } else {
                (Tag::secondary(), transparent_black())
            };
            match on_tag {
                Some(on_tag) => {
                    styled_tag_button(id, v.clone(), tag, border, Rc::clone(on_tag), window, cx)
                }
                None => badge_of(id, tag, border, v.clone()).into_any_element(),
            }
        })
        .collect();
    Some(
        h_flex()
            .gap_1p5()
            .flex_wrap()
            .children(chips)
            .into_any_element(),
    )
}

// A social's button label, v5's names: brands (Discord, YouTube) keep their name in every
// language, descriptive labels come from the catalogue, and an unknown key reads as its words.
fn social_label(key: &str) -> String {
    match key {
        "support" => tr!("hud_store.detail.social.support").to_string(),
        "steam_group" => tr!("hud_store.detail.social.steam_group").to_string(),
        "album" => tr!("hud_store.detail.social.album").to_string(),
        "discord" => "Discord".into(),
        "steam_profile" => "Steam".into(),
        "twitter" => "Twitter".into(),
        "youtube" => "YouTube".into(),
        "twitch" => "Twitch".into(),
        "github" => "GitHub".into(),
        _ => capitalize(&key.replace('_', " ")),
    }
}

fn capitalize(word: &str) -> String {
    let mut chars = word.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}
