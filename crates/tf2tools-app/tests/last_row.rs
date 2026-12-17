//! A player wheeling to the end of a card grid sees its last row whole: inside the window, inside
//! the grid's own box, and clear of the floating sound player on the pages that show it.

use crate::support;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AppContext as _, Bounds, ElementId, Pixels, ScrollDelta, TestAppContext, point, px, size,
};
use tf2tools_app::audio::player::NowPlaying;
use tf2tools_app::ids;
use tf2tools_app::services::Tf2State;
use tf2tools_app::shell::route::Page;
use tf2tools_core::{GbId, Provenance, StoreItemId, StoreKind, Tf2Install};

const W: f32 = 1200.;
const H: f32 = 900.;

fn gb(id: u64) -> StoreItemId {
    StoreItemId::GameBanana(GbId::new(id))
}

// Wheels a notch at a time over `area`, far more notches than any of these grids needs.
fn wheel_to_end(cx: &mut TestAppContext, s: &support::ShellWindow, area: impl Into<ElementId>) {
    let area = area.into();
    for _ in 0..80 {
        let notch = ScrollDelta::Lines(point(0., -3.));
        cx.update_window(s.win, |_, w, cx| w.scroll(area.clone(), notch, cx))
            .unwrap();
        cx.run_until_parked();
    }
    support::settle(cx, s.win);
}

// The lowest bottom edge among the drawn `cards`.
fn last_bottom(
    cx: &mut TestAppContext,
    s: &support::ShellWindow,
    cards: &[ElementId],
) -> Bounds<Pixels> {
    cards
        .iter()
        .filter_map(|id| support::bounds_of(cx, s.win, id.clone()))
        .max_by(|a, b| a.bottom().partial_cmp(&b.bottom()).unwrap())
        .expect("a drawn card")
}

// The last card is drawn, inside the window and `grid`, and above the player when it shows.
fn assert_last_row_whole(
    cx: &mut TestAppContext,
    s: &support::ShellWindow,
    grid: impl Into<ElementId>,
    last: ElementId,
    cards: &[ElementId],
) {
    let grid = support::bounds_of(cx, s.win, grid).expect("the grid");
    let card = support::bounds_of(cx, s.win, last.clone())
        .unwrap_or_else(|| panic!("the last card {last:?} is never drawn"));
    let lowest = last_bottom(cx, s, cards);
    assert_eq!(
        card.bottom(),
        lowest.bottom(),
        "{last:?} is not on the last row"
    );
    assert!(
        card.top() >= grid.top() - px(1.)
            && card.bottom() <= grid.bottom() + px(1.)
            && card.bottom() <= px(H) + px(1.),
        "the last card {card:?} is cut off: grid {grid:?}"
    );
    // The row is full, so a player pinned bottom right would sit over one of its cards.
    if let Some(player) = support::bounds_of(cx, s.win, ids::SOUND_PLAYER) {
        let row: Vec<Bounds<Pixels>> = cards
            .iter()
            .filter_map(|id| support::bounds_of(cx, s.win, id.clone()))
            .filter(|b| b.bottom() == card.bottom())
            .collect();
        assert!(
            row.iter().all(|b| !b.intersects(&player)),
            "the player {player:?} covers a card of the last row {row:?}"
        );
    }
}

fn shell(cx: &mut TestAppContext, env: &support::Env) -> support::ShellWindow {
    let s = support::shell_window(
        cx,
        env,
        Tf2State::Found(Tf2Install::from_path(&env.game).unwrap()),
    );
    cx.simulate_window_resize(s.win, size(px(W), px(H)));
    support::settle(cx, s.win);
    s
}

#[gpui_kit::test]
fn the_sounds_grid_scrolls_its_last_row_into_view(cx: &mut TestAppContext) {
    let env = support::env();
    let s = shell(cx, &env);
    let cards: Vec<ElementId> = (0..36)
        .map(|ix| {
            let path = env.tmp.path().join(format!("s{ix:02}.wav"));
            std::fs::write(&path, support::wav_bytes()).unwrap();
            let sound = s
                .services
                .library
                .import_sound(&path, &format!("Sound {ix:02}"), Provenance::Local)
                .unwrap();
            ids::sound_card(sound.folder_name())
        })
        .collect();
    support::click_id(cx, s.win, ids::nav(Page::Sounds));
    let page = cx.update(|cx| s.shell.read(cx).sounds_page()).unwrap();
    support::wait_real(cx, "Sounds to load", |cx| {
        cx.update(|cx| page.read(cx).is_loaded() && page.read(cx).player().read(cx).is_ready())
    });
    // Sounds shows the player only while something plays, so a sound plays over the grid.
    let player = cx.update(|cx| page.read(cx).player().clone());
    let now = NowPlaying {
        key: "Ding".into(),
        name: "Ding".into(),
        subtitle: "test".into(),
    };
    cx.update(|cx| player.update(cx, |p, cx| p.toggle(now, |_| Ok(vec![1]), cx).detach()));
    support::wait_real(cx, "the open player", |cx| {
        support::present(cx, s.win, ids::SOUND_PLAYER_NAME)
    });
    // Over the page, since the grid block runs past the window and the kit wheels at its centre.
    wheel_to_end(cx, &s, ids::page(Page::Sounds));
    assert!(
        support::present(cx, s.win, ids::SOUND_PLAYER),
        "the page shows the player"
    );
    assert_last_row_whole(cx, &s, ids::SOUNDS_GRID, cards[35].clone(), &cards);
}

#[gpui_kit::test]
fn the_sound_store_grid_scrolls_its_last_row_into_view(cx: &mut TestAppContext) {
    let env = support::env();
    let (s, _runs) = support::store_shell_window(cx, &env, |env| support::seed_n_sounds(env, 36));
    cx.simulate_window_resize(s.win, size(px(W), px(H)));
    support::click_id(cx, s.win, ids::nav(Page::SoundStore));
    let page = cx.update(|cx| s.shell.read(cx).sound_store_page()).unwrap();
    support::wait_real(cx, "the Sound Store", |cx| {
        cx.update(|cx| page.read(cx).grid().read(cx).is_loaded())
    });
    let cards: Vec<ElementId> = (1..=36)
        .map(|n| ids::store_card(StoreKind::Sounds, &gb(n)))
        .collect();
    // Over the page, since the grid block runs past the window and the kit wheels at its centre.
    wheel_to_end(cx, &s, ids::page(Page::SoundStore));
    // The store lists the newest first, so Sound 36 leads and Sound 1 ends the grid.
    assert!(
        support::present(cx, s.win, ids::SOUND_PLAYER),
        "the page shows the player"
    );
    assert_last_row_whole(cx, &s, ids::STORE_GRID, cards[0].clone(), &cards);
}

#[gpui_kit::test]
fn the_crosshair_store_grid_scrolls_its_last_row_into_view(cx: &mut TestAppContext) {
    let env = support::env();
    let (s, _runs) = support::store_shell_window(cx, &env, |env| {
        support::seed_crosshairs(env, 1..=36, 0, false)
    });
    cx.simulate_window_resize(s.win, size(px(W), px(H)));
    support::click_id(cx, s.win, ids::nav(Page::CrosshairStore));
    let page = cx
        .update(|cx| s.shell.read(cx).crosshair_store_page())
        .unwrap();
    support::wait_real(cx, "the Crosshair Store", |cx| {
        cx.update(|cx| page.read(cx).grid().read(cx).is_loaded())
    });
    let cards: Vec<ElementId> = (1..=36)
        .map(|n| ids::store_card(StoreKind::Crosshairs, &gb(n)))
        .collect();
    // Over the page, since the grid block runs past the window and the kit wheels at its centre.
    wheel_to_end(cx, &s, ids::page(Page::CrosshairStore));
    let last = (1..=36)
        .map(|n| ids::store_card(StoreKind::Crosshairs, &gb(n)))
        .max_by(|a, b| {
            let (a, b) = (
                support::bounds_of(cx, s.win, a.clone()).map(|b| b.bottom()),
                support::bounds_of(cx, s.win, b.clone()).map(|b| b.bottom()),
            );
            a.partial_cmp(&b).unwrap()
        })
        .unwrap();
    assert_last_row_whole(cx, &s, ids::STORE_GRID, last, &cards);
}

#[gpui_kit::test]
fn the_crosshairs_gallery_scrolls_its_last_row_into_view(cx: &mut TestAppContext) {
    let env = support::env();
    let s = shell(cx, &env);
    for ix in 0..12 {
        support::seed_crosshair(&s.services, &env, &format!("Mine {ix:02}"));
    }
    // The player's own crosshairs lead, so the bundled ones end the gallery.
    let cards: Vec<ElementId> = s
        .services
        .builtins
        .all()
        .iter()
        .map(|b| ids::crosshair_builtin(b.name()))
        .collect();
    let last = cards.last().unwrap().clone();
    support::click_id(cx, s.win, ids::nav(Page::Crosshairs));
    support::settle(cx, s.win);
    for _ in 0..10 {
        wheel_to_end(cx, &s, ids::CROSSHAIRS_LIST);
    }
    wheel_to_end(cx, &s, ids::page(Page::Crosshairs));
    assert_last_row_whole(cx, &s, ids::CROSSHAIRS_LIST, last, &cards);
}
