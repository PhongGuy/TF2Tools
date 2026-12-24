//! v5's muted sync banner for a GameBanana store or the maps or add-on catalogue: "Updating the
//! {noun} list from GameBanana...", the "{fetched} of {total} checked" count and a bar, shown only
//! while that sync runs.

use gpui_kit::component::progress::Progress;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, IntoElement, ParentElement as _, Pixels, SharedString, Styled as _, div, px,
};
use tf2tools_core::StoreKind;

use super::labelled;
use crate::addons_sync::addons_sync;
use crate::i18n::format::grouped;
use crate::i18n::names::addon_section_name;
use crate::i18n::tr;
use crate::ids;
use crate::maps_sync::maps_sync;
use crate::sync::{SyncTick, sync_hub};

/// "Updating the {noun} list from GameBanana..." plus " Not all items loaded yet." when the store has rows.
/// Sounds, crosshairs and HUDs are named; any other kind is "the store list".
pub fn banner_text(kind: StoreKind, has_rows: bool) -> String {
    let syncing = match kind {
        StoreKind::Sounds => tr!("widgets.sync_banner.sounds"),
        StoreKind::Crosshairs => tr!("widgets.sync_banner.crosshairs"),
        StoreKind::GameBananaHuds => tr!("widgets.sync_banner.huds"),
        StoreKind::CuratedHuds | StoreKind::Addons | _ => tr!("widgets.sync_banner.items"),
    };
    with_partial(syncing, has_rows)
}

/// The maps catalogue's banner text, worded as a store's.
pub fn maps_banner_text(has_rows: bool) -> String {
    with_partial(tr!("widgets.sync_banner.maps"), has_rows)
}

/// The add-on catalogue's banner text, worded as a store's.
pub fn addons_banner_text(has_rows: bool) -> String {
    with_partial(tr!("widgets.sync_banner.addons"), has_rows)
}

// Each kind is its own whole sentence, so a language inflects its noun freely; the partial
// note follows as a second sentence.
fn with_partial(syncing: SharedString, has_rows: bool) -> String {
    let mut text = syncing.to_string();
    if has_rows {
        text.push(' ');
        text.push_str(&tr!("widgets.sync_banner.partial"));
    }
    text
}

/// The banner's right-hand count: "{fetched} of {total} checked", or None until the sync knows
/// its total. It counts listing entries the sync has read, not the items the store holds.
pub fn banner_count(tick: SyncTick) -> Option<String> {
    if tick.total == 0 {
        return None;
    }
    let (done, total) = (grouped(tick.fetched.into()), grouped(tick.total.into()));
    Some(tr!("widgets.sync_banner.count", done = done, total = total).to_string())
}

/// The banner bar's fill in 0..=100; 0 while the total is still unknown.
pub fn banner_percent(tick: SyncTick) -> f32 {
    if tick.total == 0 {
        return 0.0;
    }
    (tick.fetched as f32 / tick.total as f32 * 100.0).min(100.0)
}

/// The banner while `kind` syncs; `None` without a hub or while that store is idle.
/// The page must observe the hub and its grid, or the banner only changes on unrelated redraws.
pub fn sync_banner(kind: StoreKind, has_rows: bool, cx: &App) -> Option<AnyElement> {
    let tick = sync_hub(cx)?.read(cx).progress(kind)?;
    Some(banner_view(banner_text(kind, has_rows), tick, cx))
}

/// The maps banner while the maps sync runs; `None` without one or while it is idle.
/// The page must observe the maps sync, as a store page observes the hub.
pub fn maps_sync_banner(has_rows: bool, cx: &App) -> Option<AnyElement> {
    let tick = maps_sync(cx)?.read(cx).progress()?;
    Some(banner_view(maps_banner_text(has_rows), tick, cx))
}

/// The add-ons banner text for a tick: it names the section and step its count belongs to
/// when the tick has a part, since each section counts against its own total.
pub fn addons_tick_text(tick: SyncTick, has_rows: bool) -> String {
    match tick.part {
        Some(part) => with_partial(
            tr!(
                "widgets.sync_banner.addons_part",
                section = addon_section_name(part.section()),
                step = part.step(),
                steps = part.steps()
            ),
            has_rows,
        ),
        None => addons_banner_text(has_rows),
    }
}

/// The add-ons banner while the add-ons sync runs; `None` without one or while it is idle.
/// The page must observe the add-ons sync, as a store page observes the hub.
pub fn addons_sync_banner(has_rows: bool, cx: &App) -> Option<AnyElement> {
    let tick = addons_sync(cx)?.read(cx).progress()?;
    Some(banner_view(addons_tick_text(tick, has_rows), tick, cx))
}

// Below this the banner's words would wrap into a tall column beside the count.
const TEXT_MIN_WIDTH: Pixels = px(200.);

/// The banner itself: `text`, the tick's count once it has one, and its bar.
pub fn banner_view(text: String, tick: SyncTick, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let banner = v_flex()
        .gap_2()
        .p_4()
        .rounded(theme.radius_lg)
        .border_1()
        .border_color(theme.border)
        .bg(theme.muted.opacity(0.3))
        .child(
            h_flex()
                .flex_wrap()
                .justify_between()
                .gap_x_4()
                .gap_y_1()
                .text_sm()
                // The text takes the row's slack and wraps; the count keeps its width, and moves
                // under the text in a page too narrow for both.
                .child(labelled(
                    div().flex_1().min_w(TEXT_MIN_WIDTH),
                    ids::SYNC_BANNER,
                    text,
                ))
                .children(banner_count(tick).map(|count| {
                    labelled(
                        div().flex_none().text_color(theme.muted_foreground),
                        ids::SYNC_BANNER_COUNT,
                        count,
                    )
                })),
        )
        .child(Progress::new("sync-banner-bar").value(banner_percent(tick)));
    banner.into_any_element()
}
