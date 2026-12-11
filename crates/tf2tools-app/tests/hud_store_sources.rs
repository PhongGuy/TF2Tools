use crate::support;

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{Context, Entity, TestAppContext, Window, div};
use tf2tools_app::pages::hud_store::curated_tab::CuratedTab;
use tf2tools_app::store_grid::{CardRenderer, StoreGrid, StoreGridConfig};
use tf2tools_core::StoreKind;

fn seed_three(env: &support::Env) {
    support::seed_curated(
        env,
        "budhud",
        "budhud",
        "Whisker",
        None,
        r#"{"traits":{"os":["windows"]}}"#,
    );
    support::seed_curated(
        env,
        "prehud",
        "prehud",
        "Pre",
        None,
        r#"{"prerelease":true,"traits":{"os":["windows","linux"]}}"#,
    );
    support::seed_curated(
        env,
        "rayshud",
        "rayshud",
        "raysfire",
        None,
        r#"{"traits":{"os":["windows","mac","linux"]}}"#,
    );
}

#[gpui_kit::test]
fn the_all_view_curated_list_skips_the_os_preset_but_hides_prereleases(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let (_win, tab) = support::store_window(cx, &env, &server, seed_three, CuratedTab::for_all);
    support::wait_real(cx, "the curated list", |cx| {
        cx.update(|cx| tab.read(cx).is_loaded())
    });
    assert_eq!(
        cx.update(|cx| tab.read(cx).shown_ids()),
        ["budhud", "rayshud"]
    );
    assert_eq!(cx.update(|cx| tab.read(cx).cards().len()), 2);
    assert!(cx.update(|cx| tab.read(cx).filter().os.is_empty()));
}

// Holds a StoreGrid it never draws, as the All view does.
struct Holder {
    grid: Entity<StoreGrid>,
}

impl Render for Holder {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

#[gpui_kit::test]
fn load_more_pages_a_grid_nothing_draws(cx: &mut TestAppContext) {
    let env = support::env();
    let server = support::StoreServer::start();
    let names: Vec<String> = (1..=130).map(|i| format!("Hud {i:03}")).collect();
    let rows: Vec<(i64, &str)> = names
        .iter()
        .enumerate()
        .map(|(i, n)| (i as i64 + 1, n.as_str()))
        .collect();
    let render: CardRenderer = Rc::new(|_, _, _, _| div().into_any_element());
    let (_win, holder) = support::store_window(
        cx,
        &env,
        &server,
        |env| support::seed_gb_huds(env, &rows),
        move |window, cx: &mut Context<Holder>| Holder {
            grid: cx.new(|cx| {
                StoreGrid::new(
                    StoreGridConfig::new(StoreKind::GameBananaHuds),
                    render,
                    window,
                    cx,
                )
            }),
        },
    );
    let grid = cx.update(|cx| holder.read(cx).grid.clone());
    support::wait_real(cx, "the first page", |cx| {
        cx.update(|cx| grid.read(cx).is_loaded())
    });
    assert_eq!(cx.update(|cx| grid.read(cx).cards().len()), 60);
    let generation = cx.update(|cx| grid.read(cx).generation());
    cx.update(|cx| grid.update(cx, |g, cx| g.load_more(cx)));
    support::wait_real(cx, "the second page", |cx| {
        cx.update(|cx| grid.read(cx).cards().len() == 120)
    });
    cx.update(|cx| grid.update(cx, |g, cx| g.load_more(cx)));
    support::wait_real(cx, "the last page", |cx| {
        cx.update(|cx| grid.read(cx).cards().len() == 130)
    });
    // The feed ends on an empty page, so one more read after the short last page ends it.
    cx.update(|cx| grid.update(cx, |g, cx| g.load_more(cx)));
    support::wait_real(cx, "the end of the feed", |cx| {
        cx.update(|cx| grid.read(cx).is_end())
    });
    assert_eq!(cx.update(|cx| grid.read(cx).cards().len()), 130);
    cx.update(|cx| grid.update(cx, |g, cx| g.load_more(cx)));
    cx.run_until_parked();
    assert_eq!(cx.update(|cx| grid.read(cx).cards().len()), 130);
    assert_eq!(cx.update(|cx| grid.read(cx).generation()), generation);
}
