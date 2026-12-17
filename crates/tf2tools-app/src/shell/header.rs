//! v5's Header: the sidebar toggle, the page title and a right-aligned status slot, drawn as
//! the window's title bar with the window controls at its right.

use std::time::Instant;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, Size, TitleBar, h_flex,
};
use gpui_kit::{
    AnyElement, AnyView, App, Context, Div, ElementId, FontWeight, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement as _, Pixels, Role, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div, px, transparent_black,
};

use tf2tools_core::{CatalogueKind, StoreKind};

use super::leave::should_close;
use super::ring_slots::RingSlot;
use super::route::Page;
use super::sidebar::icon as nav_icon;
use super::{HEADER_HEIGHT, Shell};
use crate::i18n::tr;
use crate::ids;
use crate::logs_sync::{ring_fill, try_logs_sync};
use crate::pages::logs_tf::text::ring_label;
use crate::pages::settings::SYNC_CARDS;
use crate::services::{Tf2State, tf2_state};
use crate::sync::{SyncRow, row_progress};
use crate::widgets::Named as _;
use crate::widgets::sync_ring::{RingColors, SyncRing};
use crate::widgets::tip::{tip, tip_box};

/// Steam's link that starts TF2 (app 440).
pub const PLAY_TF2_URL: &str = "steam://run/440";

/// Element `header`, `HEADER_HEIGHT` tall, titled for `page` or showing its `slot` view, inside
/// the kit's title bar.
/// `tf2_running` is the shell's remembered answer, so drawing never scans processes.
pub(super) fn render(
    page: Page,
    slot: Option<AnyView>,
    tf2_running: bool,
    ring_slots: &[(RingSlot, Instant)],
    window_width: Pixels,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let (border, bg) = (cx.theme().border, cx.theme().background);
    // The kit bar moves the window from empty space, maximises on double-click and puts the
    // window controls at the right, restyled flat to keep v5's look. The `header` id wraps the
    // whole bar so it still measures v5's 56 px, border included.
    div().id(ids::HEADER).test_support().flex_none().child(
        TitleBar::new()
            .h(HEADER_HEIGHT)
            .pl_0()
            .bg(bg)
            .border_b_1()
            .border_color(border)
            // Linux's close button otherwise removes the window past the unsaved-work guard.
            .on_close_window(|_, window, cx| {
                if should_close(window, cx) {
                    window.remove_window();
                }
            })
            .child(content(
                page,
                slot,
                tf2_running,
                ring_slots,
                window_width,
                cx,
            )),
    )
}

// v5's header row: the sidebar toggle, the page title and the status slot.
fn content(
    page: Page,
    slot: Option<AnyView>,
    tf2_running: bool,
    ring_slots: &[(RingSlot, Instant)],
    window_width: Pixels,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let title = page.title();
    // A running sync draws its ring; a finished one the shell still holds keeps an empty slot.
    // No wrapper while nothing syncs, so an empty row adds no gap before the badge.
    let held = |slot| ring_slots.iter().any(|(s, _)| *s == slot);
    let mut rings: Vec<AnyElement> = Vec::new();
    for (row, _, _) in SYNC_CARDS {
        match row_ring(row, cx) {
            Some(ring) => rings.push(ring.into_any_element()),
            None if held(RingSlot::Row(row)) => rings.push(held_slot(row.slug())),
            None => {}
        }
    }
    match logs_ring(cx) {
        Some(ring) => rings.push(ring.into_any_element()),
        None if held(RingSlot::LogsTf) => rings.push(held_slot("logs-tf")),
        None => {}
    }
    let rings = (!rings.is_empty()).then(|| h_flex().gap_1p5().children(rings));
    h_flex()
        .id(ids::HEADER_ROW)
        .test_support()
        // The row only grows into the room the window buttons leave, so its content never
        // widens the kit bar past them; the title shrinks first.
        .flex_1()
        .w_0()
        .min_w_0()
        .h_full()
        .px(px(24.))
        .gap_4()
        // The kit button leaves its press unhandled, so the bar would start a window move from it.
        .child(
            div()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    Button::new(ids::SIDEBAR_TOGGLE)
                        .ghost()
                        .icon(IconName::PanelLeft)
                        // v5's `size-7` trigger around a 16 px icon: medium icon, 28 px box.
                        .size(px(28.))
                        .named(tr!("header.sidebar_toggle"))
                        .on_click(
                            cx.listener(|shell, _, window, cx| shell.toggle_sidebar(window, cx)),
                        ),
                ),
        )
        // A page's own header view takes the title's place and the room up to the status group.
        .child(match slot {
            Some(view) => div()
                .id(ids::HEADER_SLOT)
                .test_support()
                .flex_1()
                .min_w_0()
                .child(view)
                .into_any_element(),
            None => div()
                .id(ids::HEADER_TITLE)
                .aria_label(title.clone())
                .test_support()
                .min_w_0()
                .truncate()
                .text_lg()
                .font_weight(FontWeight::SEMIBOLD)
                .child(title)
                .into_any_element(),
        })
        .children((page == Page::DemosTf).then(preview_badge))
        .children((page == Page::HudMaker).then(|| shortcuts_button(cx)))
        // v5's status slot: the rings in their own `gap-1.5` row, then the TF2 badge.
        .child(
            h_flex()
                .flex_none()
                .ml_auto()
                .gap_2()
                .children(rings)
                .children(play_button(tf2_running, window_width < COMPACT_BELOW, cx))
                .children(tf2_badge(cx)),
        )
}

// The Demos.tf page's "Preview" pill beside its title, in the TF2 badge's shape.
fn preview_badge() -> impl IntoElement + use<> {
    let text = tr!("demos_tf.preview");
    div()
        .id(ids::DEMOS_TF_PREVIEW_BADGE)
        .flex_none()
        .role(Role::Status)
        .aria_label(text.clone())
        .test_support()
        .child(
            Tag::secondary()
                .rounded_full()
                .border_color(transparent_black())
                .px_2()
                .py_0p5()
                .font_weight(FontWeight::MEDIUM)
                .child(text),
        )
}

// The HUD Maker's "?" beside its title, which opens the keyboard shortcuts sheet. It sits up
// here because the maker's own toolbar has no room left at small window sizes.
fn shortcuts_button(cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    div()
        .flex_none()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            Button::new(ids::HUD_MAKER_SHORTCUTS)
                .ghost()
                .small()
                .icon(IconName::CircleQuestionMark)
                .tooltip(tr!("header.shortcuts.tooltip"))
                .accessibility_label(tr!("header.shortcuts.name"))
                .on_click(cx.listener(|shell, _, window, cx| {
                    if let Some(page) = shell.hud_maker_page() {
                        page.update(cx, |page, cx| page.show_shortcuts(window, cx));
                    }
                })),
        )
}

// Below this window width a full header (several sync rings, a long title) would push the window
// buttons off the edge, so "Play TF2" keeps only its icon.
const COMPACT_BELOW: Pixels = px(1024.);

// Starts TF2 through Steam; only while TF2 is found, and waiting while it already runs.
fn play_button(tf2_running: bool, compact: bool, cx: &App) -> Option<impl IntoElement + use<>> {
    tf2_state(cx).read(cx).install()?;
    let play = tr!("header.play");
    let button = Button::new(ids::PLAY_TF2)
        .primary()
        .small()
        .icon(IconName::Play)
        .accessibility_label(play.clone())
        .disabled(tf2_running)
        .on_click(|_, _, cx| cx.open_url(PLAY_TF2_URL));
    let button = match (tf2_running, compact) {
        (true, _) => button.tooltip(tr!("header.tf2_running")),
        (false, true) => button.tooltip(play.clone()),
        (false, false) => button,
    };
    let button = if compact { button } else { button.label(play) };
    // Like the sidebar toggle, a press on the button must not start a window move.
    Some(
        div()
            .flex_none()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(button),
    )
}

// v5's rendered "TF2 Connected" width; GPUI's Inter shapes it 4 px narrower than WebKit.
const TF2_BADGE_MIN_WIDTH: Pixels = px(111.);

// v5's badge: "TF2 Connected" or "TF2 Not Found"; none while detection runs, so it never flickers.
fn tf2_badge(cx: &App) -> Option<impl IntoElement + use<>> {
    // The tooltip says where TF2 is, or what to do when it is not found.
    let (tag, text, explain) = match tf2_state(cx).read(cx) {
        Tf2State::Detecting => return None,
        Tf2State::Found(install) => (
            Tag::secondary().min_w(TF2_BADGE_MIN_WIDTH).justify_center(),
            tr!("header.badge.connected"),
            tr!(
                "header.badge.connected_tip",
                path = install.game_dir().display().to_string()
            ),
        ),
        Tf2State::Missing { .. } => (
            Tag::danger(),
            tr!("header.badge.missing"),
            tr!("header.badge.missing_tip"),
        ),
    };
    Some(
        div()
            .id(ids::TF2_BADGE)
            .role(Role::Status)
            .aria_label(text.clone())
            .test_support()
            .tooltip(tip(ids::TF2_BADGE_TIP, explain))
            // shadcn's Badge: a borderless pill, `px-2 py-0.5 text-xs font-medium`.
            .child(
                tag.rounded_full()
                    .border_color(transparent_black())
                    .px_2()
                    .py_0p5()
                    .font_weight(FontWeight::MEDIUM)
                    .child(text),
            ),
    )
}

/// The icon a store's sync ring shows: the sidebar icon of its store page, so Curated HUDs
/// shares the HUD Store's.
pub fn ring_icon(kind: StoreKind) -> IconName {
    nav_icon(match kind {
        StoreKind::Sounds => Page::SoundStore,
        StoreKind::Crosshairs => Page::CrosshairStore,
        StoreKind::Addons => Page::AddonStore,
        StoreKind::CuratedHuds | StoreKind::GameBananaHuds | _ => Page::HudStore,
    })
}

/// The icon a Stores card row's ring shows: its store's, or the page its catalogue fills, so
/// GameBanana Add-ons shares the Add-on Store's.
fn row_ring_icon(row: SyncRow) -> IconName {
    match row {
        SyncRow::Store(kind) => ring_icon(kind),
        SyncRow::Catalogue(CatalogueKind::GameBananaMaps) => nav_icon(Page::Maps),
        SyncRow::Catalogue(_) => nav_icon(Page::AddonStore),
    }
}

// Fits inside the ring's 3 px stroke with a little air around it.
const RING_ICON: Pixels = px(12.);

// v5's SyncIndicator: a running Stores card row's 24 px arc, with the row's icon centred where
// v5 had its letter. Before a sync knows its total the ring spins with a count-less label, so it
// never reads "0 / 0".
fn row_ring(row: SyncRow, cx: &App) -> Option<impl IntoElement + use<>> {
    let tick = row_progress(row, cx)?;
    let counting = tick.total > 0;
    let label = if counting {
        ring_count_label(row, tick.fetched, tick.total)
    } else {
        ring_start_label(row)
    };
    let value = if counting {
        tick.fetched as f32 / tick.total as f32 * 100.
    } else {
        0.
    };
    Some(
        ring(
            Ring {
                id: ids::sync_row_ring(row),
                slug: row.slug(),
                label,
                value,
                spinning: !counting,
                icon: row_ring_icon(row),
            },
            cx,
        )
        .test_support(),
    )
}

// The ring-sized gap a finished sync leaves while others run; it has nothing to tell, so no tip.
fn held_slot(slug: &'static str) -> AnyElement {
    div()
        .id(ids::keyed("sync-ring-slot", slug))
        .test_support()
        .flex_none()
        .size(px(24.))
        .into_any_element()
}

// One whole sentence per row, so each language words its own store name.
fn ring_start_label(row: SyncRow) -> SharedString {
    match row {
        SyncRow::Store(StoreKind::Sounds) => tr!("header.sync.starting.sounds"),
        SyncRow::Store(StoreKind::Crosshairs) => tr!("header.sync.starting.crosshairs"),
        SyncRow::Store(StoreKind::GameBananaHuds) => tr!("header.sync.starting.gamebanana_huds"),
        SyncRow::Store(StoreKind::Addons) => tr!("header.sync.starting.addons"),
        SyncRow::Catalogue(CatalogueKind::GameBananaAddons) => {
            tr!("header.sync.starting.gamebanana_addons")
        }
        SyncRow::Catalogue(CatalogueKind::GameBananaMaps) => {
            tr!("header.sync.starting.gamebanana_maps")
        }
        SyncRow::Store(_) | SyncRow::Catalogue(_) => tr!("header.sync.curated"),
    }
}

// The counting sentence; the counts stay plain digits to match the logs.tf ring. Curated HUDs
// never learns a total, so it keeps its count-less label.
fn ring_count_label(row: SyncRow, done: u32, total: u32) -> SharedString {
    let (done, total) = (done.to_string(), total.to_string());
    match row {
        SyncRow::Store(StoreKind::Sounds) => {
            tr!("header.sync.progress.sounds", done = done, total = total)
        }
        SyncRow::Store(StoreKind::Crosshairs) => {
            tr!(
                "header.sync.progress.crosshairs",
                done = done,
                total = total
            )
        }
        SyncRow::Store(StoreKind::GameBananaHuds) => {
            tr!(
                "header.sync.progress.gamebanana_huds",
                done = done,
                total = total
            )
        }
        SyncRow::Store(StoreKind::Addons) => {
            tr!("header.sync.progress.addons", done = done, total = total)
        }
        SyncRow::Catalogue(CatalogueKind::GameBananaAddons) => {
            tr!(
                "header.sync.progress.gamebanana_addons",
                done = done,
                total = total
            )
        }
        SyncRow::Catalogue(CatalogueKind::GameBananaMaps) => {
            tr!(
                "header.sync.progress.gamebanana_maps",
                done = done,
                total = total
            )
        }
        SyncRow::Store(_) | SyncRow::Catalogue(_) => tr!("header.sync.curated"),
    }
}

// The logs.tf sync's ring after the store rings: counts while logs download, spinning while
// the list is read. Unlike the store rings it opens its page, through the shell's leave guard.
fn logs_ring(cx: &mut Context<Shell>) -> Option<impl IntoElement + use<>> {
    let sync = try_logs_sync(cx)?;
    let sync = sync.read(cx);
    sync.running()?;
    let progress = sync.progress();
    let fill = ring_fill(progress);
    let ring = ring(
        Ring {
            id: ids::logstf_sync_ring(),
            slug: "logs-tf",
            label: ring_label(progress).into(),
            value: fill.unwrap_or_default(),
            spinning: fill.is_none(),
            icon: nav_icon(Page::LogsTf),
        },
        cx,
    );
    // Like the sidebar toggle, a press on the ring must not start a window move.
    Some(
        ring.cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|shell, _, window, cx| {
                shell.request_navigate(Page::LogsTf, window, cx);
            }))
            .test_support(),
    )
}

// What one header ring shows; `slug` keys its arc and icon ids.
struct Ring {
    id: ElementId,
    slug: &'static str,
    label: SharedString,
    value: f32,
    spinning: bool,
    icon: IconName,
}

// v5's 24 px ring with its tooltip and the page's icon centred in the arc. Callers add
// `test_support` last, since the observed wrapper takes no more listeners.
fn ring(ring: Ring, cx: &App) -> Stateful<Div> {
    let (colors, muted) = (RingColors::of(cx.theme()), cx.theme().muted_foreground);
    let tip = ring.label.clone();
    div()
        .id(ring.id)
        .aria_label(ring.label)
        .flex_none()
        .size(px(24.))
        .tooltip(move |window, cx| tip_box(tip.clone()).build(window, cx))
        .child(
            SyncRing::new(ids::keyed("sync-ring-arc", ring.slug), colors)
                .value(ring.value)
                .spinning(ring.spinning)
                .child(
                    div()
                        .id(ids::keyed("sync-ring-icon", ring.slug))
                        .test_support()
                        .flex_none()
                        .child(
                            Icon::new(ring.icon)
                                .with_size(Size::Size(RING_ICON))
                                .text_color(muted),
                        ),
                ),
        )
}
