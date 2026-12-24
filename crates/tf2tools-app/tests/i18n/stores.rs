//! The stores, their details windows, the download toasts and the update banner, in Russian.

use std::time::Duration;

// `update_window` is a trait method on the test context.
use gpui_kit::AppContext as _;
use gpui_kit::TestAppContext;
use tf2tools_app::gb_addon_installs::GbAddonOffer;
use tf2tools_app::ids;
use tf2tools_app::pages::addon_store::gamebanana_tab::search_placeholder;
use tf2tools_app::pages::addon_store::model::AddonState;
use tf2tools_app::pages::addon_store::{InfoLink, info_links, info_text};
use tf2tools_app::pages::crosshair_store::CrosshairStorePage;
use tf2tools_app::pages::hud_store::bodies::{curated_body, gamebanana_body};
use tf2tools_app::pages::hud_store::curated::{
    CuratedSort, Facet, sort_label as curated_sort_label,
};
use tf2tools_app::pages::hud_store::{HudStorePage, HudStoreSource};
use tf2tools_app::pages::sound_store::model::{Category, category_label};
use tf2tools_app::services::Tf2State;
use tf2tools_app::shell::route::Page;
use tf2tools_app::store_detail::{DetailItem, open_detail};
use tf2tools_app::store_download::{download_failed_title, downloaded_title, stayed_description};
use tf2tools_app::store_grid::{SEARCH_DEBOUNCE, StoreGridConfig, sort_label};
use tf2tools_app::updater::UpdateState;
use tf2tools_core::{AddonSection, GbId, StoreItemId, StoreKind, StoreSort, Tf2Install};

use crate::LocaleGuard;
use crate::library::{shown_text, text_width};
use crate::support;
use crate::support::addons;
use crate::support::update_fake::{fake_updater, offer, reach_available, wait_state};

// The kit's medium Select trigger around its title: two 1 px borders, 10 px padding a side,
// a 4 px gap and the 16 px caret.
const SELECT_CHROME: gpui_kit::Pixels = gpui_kit::px(42.);

fn missing() -> Tf2State {
    Tf2State::Missing { saved: None }
}

// The widest of `labels` at the Select's text-sm fits the select `id`'s text room.
pub fn assert_rows_fit(
    cx: &mut TestAppContext,
    win: gpui_kit::AnyWindowHandle,
    id: &'static str,
    labels: &[String],
) {
    let select = support::bounds_of(cx, win, id).unwrap().size.width;
    for label in labels {
        let w = text_width(cx, win, label, 0.875, gpui_kit::FontWeight::NORMAL);
        assert!(
            w + SELECT_CHROME <= select,
            "{label:?} is {w:?} in a {select:?} select"
        );
    }
}

fn store_grid_reads_in(cx: &mut TestAppContext, lang: &str) {
    let _guard = LocaleGuard::switch(lang);
    let env = support::env();
    let config = StoreGridConfig::new(StoreKind::Crosshairs);
    let (win, grid) = support::store_grid_window(cx, &env, config, |env| {
        support::seed_crosshairs(env, 1..=3, 0, false)
    });
    support::wait_real(cx, "the grid", |cx| {
        cx.update(|cx| grid.read(cx).is_loaded() && !grid.read(cx).is_loading())
    });
    if lang == "ru" {
        assert_eq!(
            shown_text(cx, win, ids::STORE_SEARCH).as_deref(),
            Some("Поиск прицелов..."),
            "the Russian store search",
        );
        assert_eq!(
            shown_text(cx, win, ids::STORE_SORT).as_deref(),
            Some("Лайки"),
            "the Russian store sort",
        );
        assert_eq!(
            support::label_of(cx, win, ids::STORE_SORT_LABEL).as_deref(),
            Some("Сортировка:"),
            "the Russian store sort label",
        );
    }
    let rows: Vec<String> = [
        StoreSort::MostLiked,
        StoreSort::MostViewed,
        StoreSort::Newest,
    ]
    .map(|s| sort_label(s).to_string())
    .to_vec();
    if lang == "ru" {
        assert_eq!(rows, ["Лайки", "Просмотры", "Новые"], "the Russian rows");
    }
    assert_rows_fit(cx, win, ids::STORE_SORT, &rows);

    cx.update(|cx| grid.update(cx, |g, cx| g.search_typed("zzzq".into(), cx)));
    cx.executor().advance_clock(SEARCH_DEBOUNCE);
    support::wait_real(cx, "the search", |cx| {
        cx.update(|cx| grid.read(cx).shown() == Some(0) && !grid.read(cx).is_loading())
    });
    if lang == "ru" {
        assert_eq!(
            support::label_of(cx, win, ids::STORE_EMPTY).as_deref(),
            Some("Нет прицелов по этому запросу"),
            "the Russian store empty",
        );
        assert_eq!(
            support::label_of(cx, win, ids::STORE_EMPTY_HINT).as_deref(),
            Some("Попробуйте изменить запрос."),
            "the Russian store empty hint",
        );
    }
}

#[gpui_kit::test]
fn the_store_grid_reads_in_russian(cx: &mut TestAppContext) {
    store_grid_reads_in(cx, "ru");
}

#[gpui_kit::test]
fn the_store_grid_fits_in_portuguese(cx: &mut TestAppContext) {
    store_grid_reads_in(cx, "pt-BR");
}

#[gpui_kit::test]
fn the_store_grid_fits_in_spanish(cx: &mut TestAppContext) {
    store_grid_reads_in(cx, "es");
}

#[gpui_kit::test]
fn the_store_grid_fits_in_german(cx: &mut TestAppContext) {
    store_grid_reads_in(cx, "de");
}

#[gpui_kit::test]
fn the_store_grid_fits_in_french(cx: &mut TestAppContext) {
    store_grid_reads_in(cx, "fr");
}

#[gpui_kit::test]
fn the_store_grid_fits_in_chinese(cx: &mut TestAppContext) {
    store_grid_reads_in(cx, "zh-CN");
}

#[gpui_kit::test]
fn an_empty_russian_store_says_it_could_not_load(cx: &mut TestAppContext) {
    let _guard = LocaleGuard::switch("ru");
    let env = support::env();
    let config = StoreGridConfig::new(StoreKind::Sounds);
    let (win, grid) = support::store_grid_window(cx, &env, config, |_| {});
    support::wait_real(cx, "the grid", |cx| {
        cx.update(|cx| grid.read(cx).is_loaded() && !grid.read(cx).is_loading())
    });
    assert_eq!(
        support::label_of(cx, win, ids::STORE_UNLOADED).as_deref(),
        Some("Не удалось загрузить звуки")
    );
    assert_eq!(
        support::label_of(cx, win, ids::STORE_UNLOADED_RETRY).as_deref(),
        Some("Повторить")
    );
}

// Stores stay built while another page shows, so the grid's search box and sort Select must
// take the new language when the player switches in Settings and comes back.
#[gpui_kit::test]
fn a_kept_store_grid_follows_a_language_switch(cx: &mut TestAppContext) {
    let _guard = LocaleGuard::hold();
    let env = support::env();
    let s = support::shell_window(cx, &env, missing());
    support::seed_sounds(
        &env,
        &[
            (1, "Ding", "hitsound", None),
            (2, "Boom", "killsound", None),
        ],
    );
    support::click_id(cx, s.win, ids::nav(Page::SoundStore));
    let page = cx
        .update(|cx| s.shell.read(cx).sound_store_page())
        .expect("the Sound Store");
    let grid = cx.update(|cx| page.read(cx).grid().clone());
    support::wait_real(cx, "the grid", |cx| {
        cx.update(|cx| grid.read(cx).is_loaded())
    });
    support::click_id(cx, s.win, ids::STORE_SORT);
    support::click_id(
        cx,
        s.win,
        ids::select_option(ids::STORE_SORT, "Most Viewed"),
    );
    assert_eq!(cx.update(|cx| grid.read(cx).sort()), StoreSort::MostViewed);
    let shown = |cx: &mut TestAppContext| {
        [ids::STORE_SEARCH, ids::STORE_SORT].map(|id| shown_text(cx, s.win, id))
    };
    assert_eq!(
        shown(cx),
        [
            Some("Search sounds...".to_owned()),
            Some("Most Viewed".to_owned())
        ]
    );

    crate::settings::open_settings(cx, &s);
    crate::settings::pick(cx, s.win, "ru");
    support::click_id(cx, s.win, ids::nav(Page::SoundStore));
    assert_eq!(
        shown(cx),
        [
            Some("Поиск звуков...".to_owned()),
            Some("Просмотры".to_owned())
        ]
    );
    assert_eq!(cx.update(|cx| grid.read(cx).sort()), StoreSort::MostViewed);
}

// A kept grid's failed read must be worded when it is drawn, not when it failed.
#[gpui_kit::test]
fn a_kept_store_grid_error_follows_a_language_switch(cx: &mut TestAppContext) {
    let _guard = LocaleGuard::hold();
    let env = support::env();
    let s = support::shell_window(cx, &env, missing());
    rusqlite::Connection::open(env.data.db_path())
        .unwrap()
        .execute_batch("ALTER TABLE store_sounds RENAME TO store_sounds_hidden")
        .unwrap();
    support::click_id(cx, s.win, ids::nav(Page::SoundStore));
    let page = cx
        .update(|cx| s.shell.read(cx).sound_store_page())
        .expect("the Sound Store");
    let grid = cx.update(|cx| page.read(cx).grid().clone());
    support::wait_real(cx, "the error", |cx| {
        cx.update(|cx| grid.read(cx).error().is_some())
    });
    support::settle(cx, s.win);
    assert_eq!(
        support::label_of(cx, s.win, ids::STORE_ERROR).as_deref(),
        Some("TF2Tools couldn't read the store. Restart TF2Tools and try again.")
    );

    crate::settings::open_settings(cx, &s);
    crate::settings::pick(cx, s.win, "ru");
    support::click_id(cx, s.win, ids::nav(Page::SoundStore));
    assert_eq!(
        support::label_of(cx, s.win, ids::STORE_ERROR).as_deref(),
        Some(
            "TF2Tools не удалось прочитать данные магазина. Перезапустите TF2Tools и попробуйте снова."
        )
    );
}

// The same for the Add-on Store's GameBanana tab, whose synced catalogue cannot be read.
#[gpui_kit::test]
fn a_kept_addon_gamebanana_error_follows_a_language_switch(cx: &mut TestAppContext) {
    let _guard = LocaleGuard::hold();
    let env = support::env();
    let s = support::shell_window(
        cx,
        &env,
        Tf2State::Found(Tf2Install::from_path(&env.game).unwrap()),
    );
    support::addons::sql(
        &env,
        "ALTER TABLE store_gb_addons RENAME TO store_gb_addons_hidden",
    );
    support::click_id(cx, s.win, ids::nav(Page::AddonStore));
    support::click_id(
        cx,
        s.win,
        ids::store_source_chip(Page::AddonStore, "gamebanana"),
    );
    let page = cx
        .update(|cx| s.shell.read(cx).addon_store_page())
        .expect("the Add-on Store");
    let tab = cx
        .update(|cx| page.read(cx).gamebanana())
        .expect("the GameBanana tab");
    support::wait_real(cx, "the failed read", |cx| {
        cx.update(|cx| tab.read(cx).error().is_some())
    });
    support::settle(cx, s.win);
    assert_eq!(
        support::label_of(cx, s.win, ids::STORE_ERROR).as_deref(),
        Some("TF2Tools couldn't read the store. Restart TF2Tools and try again.")
    );

    crate::settings::open_settings(cx, &s);
    crate::settings::pick(cx, s.win, "ru");
    support::click_id(cx, s.win, ids::nav(Page::AddonStore));
    assert_eq!(
        support::label_of(cx, s.win, ids::STORE_ERROR).as_deref(),
        Some(
            "TF2Tools не удалось прочитать данные магазина. Перезапустите TF2Tools и попробуйте снова."
        )
    );
}

fn gb(id: u64) -> StoreItemId {
    StoreItemId::GameBanana(GbId::new(id))
}

// budhud on every OS, so the running OS's preset filter keeps it; FlawHUD (7) on GameBanana.
fn hud_store(
    cx: &mut TestAppContext,
    env: &support::Env,
    server: &support::StoreServer,
) -> (gpui_kit::AnyWindowHandle, gpui_kit::Entity<HudStorePage>) {
    let all_os = r#"{"flags":["menus"],"traits":{"os":["windows","mac","linux"]}}"#;
    let (win, page) = support::store_window(
        cx,
        env,
        server,
        |env| {
            support::seed_curated(env, "budhud", "budhud", "Whisker", None, all_os);
            support::seed_gb_huds(env, &[(7, "FlawHUD")]);
        },
        |w, cx| HudStorePage::showing(HudStoreSource::Curated, w, cx),
    );
    let curated = cx
        .update(|cx| page.read(cx).curated())
        .expect("the curated tab");
    support::wait_real(cx, "the curated list", |cx| {
        cx.update(|cx| curated.read(cx).is_loaded())
    });
    (win, page)
}

#[gpui_kit::test]
fn the_hud_store_reads_in_russian(cx: &mut TestAppContext) {
    let _guard = LocaleGuard::switch("ru");
    let (env, server) = (support::env(), support::StoreServer::start());
    let (win, page) = hud_store(cx, &env, &server);
    let texts = [
        (
            ids::store_source_chip(Page::HudStore, "curated"),
            "Подборка",
        ),
        (
            ids::store_source_chip(Page::HudStore, "gamebanana"),
            "GameBanana",
        ),
        (
            ids::HUD_STORE_CURATED_SOURCE.into(),
            "Подборка HUD из hud-db.",
        ),
        (ids::STORE_FILTER_OS_LABEL.into(), "ОС:"),
        (ids::STORE_FILTER_MORE.into(), "Ещё фильтры"),
    ];
    for (id, text) in texts {
        assert_eq!(
            support::label_of(cx, win, id.clone()).as_deref(),
            Some(text),
            "{id}"
        );
    }
    assert_eq!(
        shown_text(cx, win, ids::STORE_SEARCH).as_deref(),
        Some("Поиск HUD...")
    );
    let budhud = StoreItemId::Curated("budhud".into());
    assert_eq!(
        support::label_of(
            cx,
            win,
            ids::store_download(StoreKind::CuratedHuds, &budhud)
        )
        .as_deref(),
        Some("Скачать")
    );

    support::click_id(
        cx,
        win,
        ids::store_source_chip(Page::HudStore, "gamebanana"),
    );
    let tab = cx
        .update(|cx| page.read(cx).gamebanana())
        .expect("the GameBanana tab");
    support::wait_real(cx, "the grid", |cx| {
        cx.update(|cx| tab.read(cx).grid().read(cx).is_loaded())
    });
    assert_eq!(
        support::label_of(
            cx,
            win,
            ids::store_download(StoreKind::GameBananaHuds, &gb(7))
        )
        .as_deref(),
        Some("Скачать")
    );
    assert_eq!(
        shown_text(cx, win, ids::STORE_SORT).as_deref(),
        Some("Лайки")
    );
}

// German has the longest labels: the badge, Show in library and Install to TF2 stay inside the
// dialog and clear of each other, beside a short name and under a long one.
#[gpui_kit::test]
fn the_hud_detail_actions_fit_in_german(cx: &mut TestAppContext) {
    let _guard = LocaleGuard::switch("de");
    let (env, server) = (support::env(), support::StoreServer::start());
    let (win, _) = support::store_window(
        cx,
        &env,
        &server,
        |env| support::seed_gb_huds(env, &[(7, "FlawHUD")]),
        |_, _| support::Blank,
    );
    let services = cx.update(|cx| cx.global::<tf2tools_app::services::Services>().clone());
    let path = env.tmp.path().join("flawhud.zip");
    std::fs::write(&path, support::hud_zip_bytes("flawhud")).unwrap();
    let provenance = tf2tools_core::Provenance::GameBanana {
        gb_id: GbId::new(7),
        author: "vex".into(),
    };
    services.library.import_hud(&path, provenance).unwrap();
    for name in [
        "FlawHUD",
        "Paysus' Engineer First Person Animation Overhaul",
    ] {
        let item = DetailItem {
            kind: StoreKind::GameBananaHuds,
            id: gb(7),
            name: name.into(),
            in_library: true,
        };
        cx.update_window(win, |_, w, cx| {
            open_detail(item, gamebanana_body(None), w, cx)
        })
        .unwrap();
        support::wait_real(cx, "the install button", |cx| {
            support::present(cx, win, ids::STORE_DETAIL_INSTALL)
        });
        assert_eq!(
            support::label_of(cx, win, ids::STORE_DETAIL_INSTALL).as_deref(),
            Some("In TF2 installieren")
        );
        let dialog = support::dialog_box(cx, win);
        let right = dialog.origin.x + dialog.size.width;
        let boxes = [
            ids::STORE_DETAIL_BADGE,
            ids::STORE_DETAIL_SHOW,
            ids::STORE_DETAIL_INSTALL,
        ]
        .map(|id| support::bounds_of(cx, win, id).unwrap());
        for (i, b) in boxes.iter().enumerate() {
            // The app's font runs about a tenth wider than the test font.
            let end = b.origin.x + b.size.width * 1.1;
            assert!(
                b.origin.x >= dialog.origin.x && end <= right,
                "{name}: {b:?} in {dialog:?}"
            );
            for other in &boxes[i + 1..] {
                let same_line = other.origin.y < b.origin.y + b.size.height
                    && b.origin.y < other.origin.y + other.size.height;
                assert!(
                    !same_line || other.origin.x >= b.origin.x + b.size.width,
                    "{name}: {other:?} overlaps {b:?}"
                );
            }
        }
        cx.update_window(win, |_, w, cx| {
            gpui_kit::component::WindowExt::close_dialog(w, cx)
        })
        .unwrap();
        support::settle(cx, win);
    }
}

// The curated tab is kept with the HUD Store, so its search box retitles after a switch.
#[gpui_kit::test]
fn the_curated_search_follows_a_language_switch(cx: &mut TestAppContext) {
    let _guard = LocaleGuard::hold();
    let (env, server) = (support::env(), support::StoreServer::start());
    let (win, _page) = hud_store(cx, &env, &server);
    assert_eq!(
        shown_text(cx, win, ids::STORE_SEARCH).as_deref(),
        Some("Search HUDs...")
    );
    tf2tools_app::i18n::apply("ru");
    cx.update(|cx| cx.refresh_windows());
    assert_eq!(
        shown_text(cx, win, ids::STORE_SEARCH).as_deref(),
        Some("Поиск HUD...")
    );
}

// The curated Sort select is kept with the tab, so its rows retitle after a switch and the
// chosen sort stays.
#[gpui_kit::test]
fn the_curated_sort_follows_a_language_switch(cx: &mut TestAppContext) {
    let _guard = LocaleGuard::hold();
    let (env, server) = (support::env(), support::StoreServer::start());
    let (win, page) = hud_store(cx, &env, &server);
    let tab = cx.update(|cx| page.read(cx).curated()).unwrap();
    assert_eq!(
        shown_text(cx, win, ids::STORE_SORT).as_deref(),
        Some("Name")
    );
    support::click_id(cx, win, ids::STORE_SORT);
    support::click_id(cx, win, ids::select_option(ids::STORE_SORT, "Newest"));
    assert_eq!(
        shown_text(cx, win, ids::STORE_SORT).as_deref(),
        Some("Newest")
    );
    tf2tools_app::i18n::apply("ru");
    cx.update(|cx| cx.refresh_windows());
    assert_eq!(
        shown_text(cx, win, ids::STORE_SORT).as_deref(),
        Some("Новые")
    );
    assert_eq!(
        support::label_of(cx, win, ids::STORE_SORT_LABEL).as_deref(),
        Some("Сортировка:")
    );
    assert_eq!(cx.update(|cx| tab.read(cx).sort()), CuratedSort::Newest);
}

// At 800 px the curated header keeps every control inside it in each language, a facet chip
// and Clear included, and each sort row fits its select. The test font runs about a tenth
// narrower than the app's, so the rows must leave that much room.
#[gpui_kit::test]
fn the_curated_header_fits_at_800_in_every_language(cx: &mut TestAppContext) {
    let _guard = LocaleGuard::hold();
    let (env, server) = (support::env(), support::StoreServer::start());
    let (win, page) = hud_store(cx, &env, &server);
    let tab = cx.update(|cx| page.read(cx).curated()).unwrap();
    cx.update(|cx| tab.update(cx, |t, cx| t.select_facet(Facet::Flag, "menus", cx)));
    cx.simulate_window_resize(win, gpui_kit::size(gpui_kit::px(800.), gpui_kit::px(600.)));
    for lang in tf2tools_app::i18n::LANGUAGES.iter().map(|l| l.code) {
        tf2tools_app::i18n::apply(lang);
        cx.update(|cx| cx.refresh_windows());
        support::settle(cx, win);
        let header = support::bounds_of(cx, win, ids::STORE_HEADER).unwrap();
        let controls: [gpui_kit::ElementId; 9] = [
            ids::STORE_SEARCH.into(),
            ids::store_favorites_filter(StoreKind::CuratedHuds),
            ids::store_facet_chip(Facet::Flag.key(), "menus"),
            ids::STORE_FILTER_OS_LABEL.into(),
            ids::STORE_FILTER_PRERELEASE.into(),
            ids::STORE_SORT_LABEL.into(),
            ids::STORE_SORT.into(),
            ids::STORE_FILTER_CLEAR.into(),
            ids::STORE_FILTER_MORE.into(),
        ];
        // Sort, Clear and More filters stay one group; a tenth wider it must still fit.
        let label = support::bounds_of(cx, win, ids::STORE_SORT_LABEL).unwrap();
        let more = support::bounds_of(cx, win, ids::STORE_FILTER_MORE).unwrap();
        assert!(
            (label.center().y - more.center().y).abs() <= gpui_kit::px(1.),
            "{label:?} and {more:?} share a row in {lang}"
        );
        let group = more.right() - label.left();
        assert!(
            group * 1.1 <= header.size.width,
            "the {group:?} sort group in a {:?} header in {lang}",
            header.size.width
        );
        for id in controls {
            let b = support::bounds_of(cx, win, id.clone())
                .unwrap_or_else(|| panic!("{id:?} is not drawn in {lang}"));
            assert!(
                b.left() >= header.left() && b.right() <= header.right(),
                "{id:?} {b:?} leaves {header:?} in {lang}"
            );
        }
        let rows: Vec<String> = [CuratedSort::Name, CuratedSort::Newest]
            .map(|s| curated_sort_label(s).to_string())
            .to_vec();
        let select = support::bounds_of(cx, win, ids::STORE_SORT)
            .unwrap()
            .size
            .width;
        for row in &rows {
            let w = text_width(cx, win, row, 0.875, gpui_kit::FontWeight::NORMAL);
            assert!(
                w * 1.1 + SELECT_CHROME <= select,
                "{row:?} is {w:?} in a {select:?} select in {lang}"
            );
        }
    }
}

// The Crosshair Store's search box speaks each language, not English.
#[gpui_kit::test]
fn the_crosshair_search_reads_in_every_language(cx: &mut TestAppContext) {
    let _guard = LocaleGuard::hold();
    let (env, server) = (support::env(), support::StoreServer::start());
    let (win, page) = support::store_window(
        cx,
        &env,
        &server,
        |env| support::seed_crosshairs(env, 1..=3, 0, false),
        CrosshairStorePage::new,
    );
    support::wait_real(cx, "the grid", |cx| {
        cx.update(|cx| page.read(cx).grid().read(cx).is_loaded())
    });
    let english = shown_text(cx, win, ids::STORE_SEARCH);
    assert_eq!(english.as_deref(), Some("Search crosshairs..."));
    for lang in ["ru", "pt-BR", "es", "de", "fr", "zh-CN"] {
        tf2tools_app::i18n::apply(lang);
        cx.update(|cx| cx.refresh_windows());
        let text = shown_text(cx, win, ids::STORE_SEARCH);
        assert!(
            text.as_deref().is_some_and(|t| !t.trim().is_empty()),
            "{lang}: {text:?}"
        );
        assert_ne!(text, english, "{lang}");
    }
}

#[gpui_kit::test]
fn the_sound_store_reads_in_russian(cx: &mut TestAppContext) {
    let _guard = LocaleGuard::switch("ru");
    let env = support::env();
    let s = support::shell_window(cx, &env, missing());
    support::seed_sounds(
        &env,
        &[(1, "Ding", "hitsound", Some("https://x.invalid/1.mp3"))],
    );
    support::click_id(cx, s.win, ids::nav(Page::SoundStore));
    let page = cx
        .update(|cx| s.shell.read(cx).sound_store_page())
        .expect("the Sound Store");
    let grid = cx.update(|cx| page.read(cx).grid().clone());
    support::wait_real(cx, "the grid", |cx| {
        cx.update(|cx| grid.read(cx).is_loaded())
    });
    assert_eq!(
        support::label_of(cx, s.win, ids::HEADER_TITLE).as_deref(),
        Some("Магазин звуков")
    );
    assert_eq!(
        support::label_of(cx, s.win, ids::SOUND_STORE_SOURCE).as_deref(),
        Some("Хитсаунды и килсаунды с GameBanana.")
    );
    assert_eq!(
        shown_text(cx, s.win, ids::STORE_SEARCH).as_deref(),
        Some("Поиск звуков...")
    );
    assert_eq!(
        support::label_of(cx, s.win, ids::store_download(StoreKind::Sounds, &gb(1))).as_deref(),
        Some("Скачать")
    );
    assert_eq!(
        support::label_of(cx, s.win, ids::store_play(StoreKind::Sounds, &gb(1))).as_deref(),
        Some("Воспроизвести")
    );
}

#[test]
fn sound_store_labels_read_in_russian() {
    let _guard = LocaleGuard::switch("ru");
    let pills: Vec<String> = Category::ALL
        .iter()
        .map(|c| c.label().to_string())
        .collect();
    assert_eq!(pills, ["Все", "Хитсаунды", "Килсаунды"]);
    assert_eq!(
        category_label(Some("hitsound")).as_deref(),
        Some("Хитсаунд")
    );
    assert_eq!(
        category_label(Some("killsound")).as_deref(),
        Some("Килсаунд")
    );
    assert_eq!(category_label(None), None);
}

fn addon_store_reads_in(cx: &mut TestAppContext, lang: &str) {
    let _guard = LocaleGuard::switch(lang);
    let (env, server) = (support::env(), support::StoreServer::start());
    // The only GUI is a HUD, which the GUIs tab leaves out, so the listing ends empty.
    let w = addons::window(cx, &env, &server, |env| {
        addons::seed_gb_addon_categories(env, &[(1649, "HUDs", 1644, "guis")]);
        addons::seed_gb_addons(env, &[(1, "guis", Some(1649), 1)]);
        addons::mark_synced(env, &["guis"]);
    });
    if lang == "ru" {
        assert_eq!(
            support::label_of(cx, w.win, ids::STORE_EMPTY).as_deref(),
            Some("Не удалось загрузить дополнения"),
            "the Russian store empty",
        );
        assert_eq!(
            support::label_of(cx, w.win, ids::STORE_REFRESH).as_deref(),
            Some("Обновить"),
            "the Russian store refresh",
        );
        let chip = |key| ids::store_source_chip(Page::AddonStore, key);
        assert_eq!(
            support::label_of(cx, w.win, chip("all")).as_deref(),
            Some("Все"),
            "the Russian addon store chip all",
        );
        assert_eq!(
            support::label_of(cx, w.win, chip("mastercomfig")).as_deref(),
            Some("mastercomfig"),
            "the Russian addon store chip mastercomfig",
        );
        assert_eq!(
            support::label_of(cx, w.win, chip("gamebanana")).as_deref(),
            Some("GameBanana"),
            "the Russian addon store chip gamebanana",
        );
        support::click_id(cx, w.win, chip("gamebanana"));
        let tab = cx.update(|cx| w.page.read(cx).gamebanana()).unwrap();
        addons::settled(cx, &tab);
        support::settle(cx, w.win);
        // The Skins row's title is what the Select shows once it is picked.
        support::click_id(cx, w.win, ids::ADDON_SECTION);
        support::click_id(cx, w.win, ids::select_option(ids::ADDON_SECTION, "skins"));
        assert_eq!(
            shown_text(cx, w.win, ids::ADDON_SECTION).as_deref(),
            Some("Скины"),
            "the Russian addon store section skins",
        );
    }

    let tab = addons::open_section(cx, &w, "guis");
    support::wait_real(cx, "the end", |cx| cx.update(|cx| tab.read(cx).is_end()));
    support::settle(cx, w.win);
    if lang == "ru" {
        assert_eq!(
            shown_text(cx, w.win, ids::ADDON_SEARCH).as_deref(),
            Some("Поиск интерфейсов..."),
            "the Russian addon search",
        );
        assert_eq!(
            shown_text(cx, w.win, ids::ADDON_SORT).as_deref(),
            Some("Популярные"),
            "the Russian addon sort",
        );
        assert_eq!(
            shown_text(cx, w.win, ids::ADDON_CATEGORY).as_deref(),
            Some("Все"),
            "the Russian addon category",
        );
        assert_eq!(
            support::label_of(cx, w.win, ids::ADDON_SORT_LABEL).as_deref(),
            Some("Сортировка:"),
            "the Russian addon sort label",
        );
        assert_eq!(
            support::label_of(cx, w.win, ids::ADDON_EMPTY).as_deref(),
            Some("Дополнения не найдены"),
            "the Russian addon empty",
        );
        assert_eq!(
            support::label_of(cx, w.win, ids::STORE_EMPTY_HINT).as_deref(),
            Some("Попробуйте другую категорию."),
            "the Russian store empty hint",
        );
    }
    let rows: Vec<String> = ["most_downloaded", "newest"]
        .map(|k| {
            tf2tools_app::_rust_i18n_try_translate(lang, format!("addon_store.sort.{k}"))
                .unwrap()
                .into_owned()
        })
        .to_vec();
    if lang == "ru" {
        assert_eq!(rows, ["Популярные", "Новые"], "the Russian rows");
    }
    assert_rows_fit(cx, w.win, ids::ADDON_SORT, &rows);
}

#[gpui_kit::test]
fn the_addon_store_reads_in_russian(cx: &mut TestAppContext) {
    addon_store_reads_in(cx, "ru");
}

#[gpui_kit::test]
fn the_addon_store_fits_in_portuguese(cx: &mut TestAppContext) {
    addon_store_reads_in(cx, "pt-BR");
}

#[gpui_kit::test]
fn the_addon_store_fits_in_spanish(cx: &mut TestAppContext) {
    addon_store_reads_in(cx, "es");
}

#[gpui_kit::test]
fn the_addon_store_fits_in_german(cx: &mut TestAppContext) {
    addon_store_reads_in(cx, "de");
}

#[gpui_kit::test]
fn the_addon_store_fits_in_french(cx: &mut TestAppContext) {
    addon_store_reads_in(cx, "fr");
}

#[gpui_kit::test]
fn the_addon_store_fits_in_chinese(cx: &mut TestAppContext) {
    addon_store_reads_in(cx, "zh-CN");
}

#[test]
fn addon_store_labels_read_in_russian() {
    let _guard = LocaleGuard::switch("ru");
    let states = [
        AddonState::Download,
        AddonState::InLibrary,
        AddonState::Installed,
        AddonState::Update,
    ]
    .map(|s| s.label().to_string());
    assert_eq!(states, ["Скачать", "В библиотеке", "В TF2", "Обновить"]);
    let offers = [
        GbAddonOffer::Install,
        GbAddonOffer::Update,
        GbAddonOffer::InstallAgain,
        GbAddonOffer::Installed,
    ]
    .map(|o| o.label().to_string());
    assert_eq!(
        offers,
        ["Установить", "Обновить", "Установить снова", "В TF2"]
    );
    assert_eq!(GbAddonOffer::Update.badge().as_deref(), Some("Обновление"));
    assert_eq!(GbAddonOffer::Installed.badge().as_deref(), Some("В TF2"));
    assert_eq!(GbAddonOffer::Install.badge(), None);
    let placeholders: Vec<String> = AddonSection::ALL
        .iter()
        .map(|s| search_placeholder(*s).to_string())
        .collect();
    assert_eq!(
        placeholders,
        [
            "Поиск скинов...",
            "Поиск эффектов...",
            "Поиск интерфейсов...",
            "Поиск текстур...",
            "Поиск файлов игры..."
        ]
    );
    // Each underlined word must occur in the translated sentence, or it loses its link.
    let text = info_text();
    for link in [InfoLink::Mastercomfig, InfoLink::Addons] {
        assert!(
            text.contains(&*link.word()),
            "{text} lacks {:?}",
            link.word()
        );
    }
}

// StyledText takes its underlines in order and apart, or the app panics laying the box out; the
// Addons link lands on the page name, the word's last use, in every language.
#[test]
fn the_info_links_are_ordered_in_every_language() {
    for lang in tf2tools_app::i18n::LANGUAGES {
        let _guard = LocaleGuard::switch(lang.code);
        let text = info_text();
        let links = info_links(&text);
        assert_eq!(links.len(), 2, "{}: {links:?}", lang.code);
        for pair in links.windows(2) {
            assert!(
                pair[0].1.end <= pair[1].1.start,
                "{}: unordered or overlapping {links:?}",
                lang.code
            );
        }
        let word = InfoLink::Addons.word();
        let page = text.rfind(&*word).unwrap();
        assert!(
            links.contains(&(InfoLink::Addons, page..page + word.len())),
            "{}: the Addons link misses the page name in {text}",
            lang.code
        );
    }
}

// English and French link exactly the mastercomfig name and the add-ons page name.
#[test]
fn the_english_and_french_info_links_keep_their_ranges() {
    let _guard = LocaleGuard::hold();
    assert_eq!(
        info_links(&info_text()),
        [
            (InfoLink::Mastercomfig, 31..43),
            (InfoLink::Addons, 123..130)
        ]
    );
    tf2tools_app::i18n::apply("fr");
    assert_eq!(
        info_links(&info_text()),
        [
            (InfoLink::Mastercomfig, 52..64),
            (InfoLink::Addons, 162..169)
        ]
    );
}

// The add-on tab is kept with the Add-on Store, so its search box and Selects retitle after a
// switch and the chosen sort stays.
#[gpui_kit::test]
fn the_addon_tab_follows_a_language_switch(cx: &mut TestAppContext) {
    let _guard = LocaleGuard::hold();
    let (env, server) = (support::env(), support::StoreServer::start());
    let w = addons::window(cx, &env, &server, |env| {
        addons::seed_gb_addons(env, &[(1, "gamefiles", None, 1), (2, "gamefiles", None, 2)]);
        addons::mark_synced(env, &["gamefiles"]);
    });
    let tab = addons::open_section(cx, &w, "gamefiles");
    support::click_id(cx, w.win, ids::ADDON_SORT);
    support::click_id(cx, w.win, ids::select_option(ids::ADDON_SORT, "Newest"));
    support::wait_real(cx, "the newest page", |cx| {
        addons::shown(cx, &tab).first() == Some(&2)
    });
    let shown = |cx: &mut TestAppContext| {
        [ids::ADDON_SEARCH, ids::ADDON_SORT, ids::ADDON_CATEGORY]
            .map(|id| shown_text(cx, w.win, id))
    };
    let some = |t: [&str; 3]| t.map(|t| Some(t.to_owned()));
    assert_eq!(shown(cx), some(["Search Game files...", "Newest", "All"]));
    tf2tools_app::i18n::apply("ru");
    cx.update(|cx| cx.refresh_windows());
    assert_eq!(shown(cx), some(["Поиск файлов игры...", "Новые", "Все"]));
    assert_eq!(
        cx.update(|cx| tab.read(cx).sort()),
        tf2tools_core::GbAddonSort::Newest
    );
}

// Retitling the "All" rows rebuilds both Selects, so the chosen class and weapon and the
// served rows must survive the switch, not reset to an empty list.
#[gpui_kit::test]
fn the_addon_tab_keeps_its_class_and_weapon_across_a_language_switch(cx: &mut TestAppContext) {
    let _guard = LocaleGuard::hold();
    let (env, server) = (support::env(), support::StoreServer::start());
    let w = addons::window(cx, &env, &server, |env| {
        addons::seed_gb_addon_categories(
            env,
            &[
                (7962, "The Scout", 7951, "skins"),
                (27900, "Packs", 7951, "skins"),
                (7972, "Scattergun", 7962, "skins"),
            ],
        );
        addons::seed_gb_addons(
            env,
            &[
                (1, "skins", Some(27900), 1),
                (2, "skins", Some(7962), 2),
                (3, "skins", Some(7972), 3),
            ],
        );
        addons::mark_synced(env, &["skins"]);
    });
    let tab = addons::open_section(cx, &w, "skins");
    support::wait_real(cx, "the classes", |cx| {
        cx.update(|cx| tab.read(cx).categories().len() == 2)
    });
    support::click_id(cx, w.win, ids::ADDON_CATEGORY);
    support::click_id(cx, w.win, ids::select_option(ids::ADDON_CATEGORY, "7962"));
    support::wait_real(cx, "the weapon list", |cx| {
        cx.update(|cx| tab.read(cx).weapons().len() == 1)
            && support::present(cx, w.win, ids::ADDON_WEAPON)
    });
    support::click_id(cx, w.win, ids::ADDON_WEAPON);
    support::click_id(cx, w.win, ids::select_option(ids::ADDON_WEAPON, "7972"));
    support::wait_real(cx, "the scattergun", |cx| addons::shown(cx, &tab) == [3]);
    tf2tools_app::i18n::apply("ru");
    cx.update(|cx| cx.refresh_windows());
    let chosen = |cx: &mut TestAppContext| {
        [ids::ADDON_CATEGORY, ids::ADDON_WEAPON].map(|id| shown_text(cx, w.win, id))
    };
    let some = |t: [&str; 2]| t.map(|t| Some(t.to_owned()));
    assert_eq!(chosen(cx), some(["The Scout", "Scattergun"]));
    cx.update(|cx| {
        assert_eq!(tab.read(cx).category(), Some(7962));
        assert_eq!(tab.read(cx).weapon(), Some(7972));
    });
    // Each Select still lists its served rows under a Russian "All" row.
    let rows = [
        (ids::ADDON_CATEGORY, ["7962", "27900"].as_slice(), "Все"),
        (ids::ADDON_WEAPON, ["7972"].as_slice(), "Всё оружие"),
    ];
    for (select, served, all) in rows {
        support::click_id(cx, w.win, select);
        let all_row = support::label_of(cx, w.win, ids::select_option(select, "all"));
        assert_eq!(all_row.as_deref(), Some(all), "{select}");
        for value in served {
            let row = ids::select_option(select, value);
            assert!(
                support::present(cx, w.win, row),
                "{select} lost row {value}"
            );
        }
        support::click_id(cx, w.win, select);
    }
}

#[gpui_kit::test]
fn the_details_window_reads_in_russian(cx: &mut TestAppContext) {
    let _guard = LocaleGuard::switch("ru");
    let (env, server) = (support::env(), support::StoreServer::start());
    server.mount_gb_files(
        7,
        &[("flawhud.zip", support::hud_zip_bytes("flawhud"))],
        Duration::ZERO,
    );
    let (win, _) = support::store_window(
        cx,
        &env,
        &server,
        |env| {
            support::seed_gb_huds(env, &[(7, "FlawHUD")]);
            // The GameBanana header button shows only for a row that has a profile page.
            rusqlite::Connection::open(env.data.db_path())
                .unwrap()
                .execute(
                    "UPDATE store_huds_gb SET profile_url = 'https://gamebanana.com/mods/7' WHERE gb_id = 7",
                    (),
                )
                .unwrap();
        },
        |_, _| support::Blank,
    );
    let item = DetailItem {
        kind: StoreKind::GameBananaHuds,
        id: gb(7),
        name: "FlawHUD".into(),
        in_library: false,
    };
    cx.update_window(win, |_, window, cx| {
        open_detail(item, gamebanana_body(None), window, cx)
    })
    .unwrap();
    support::wait_real(cx, "the files and the link", |cx| {
        support::present(cx, win, ids::store_file(0))
            && support::present(cx, win, ids::store_detail_link("gamebanana"))
    });
    assert_eq!(
        support::label_of(cx, win, ids::store_file(0)).as_deref(),
        Some("Скачать")
    );
    assert_eq!(
        support::label_of(cx, win, ids::store_detail_link("gamebanana")).as_deref(),
        Some("Открыть на GameBanana")
    );
}

#[gpui_kit::test]
fn a_curated_detail_in_the_library_reads_in_russian(cx: &mut TestAppContext) {
    let _guard = LocaleGuard::switch("ru");
    let (env, server) = (support::env(), support::StoreServer::start());
    let repo = "https://github.com/raysfire/rayshud".to_owned();
    let json = r#"{"flags":["minmode"],"traits":{"os":["linux"]},"resources":["banner"]}"#;
    let (win, _) = support::store_window(
        cx,
        &env,
        &server,
        move |env| support::seed_curated(env, "rayshud", "rayshud", "raysfire", Some(&repo), json),
        |_, _| support::Blank,
    );
    let item = DetailItem {
        kind: StoreKind::CuratedHuds,
        id: StoreItemId::Curated("rayshud".into()),
        name: "rayshud".into(),
        in_library: true,
    };
    cx.update_window(win, |_, window, cx| {
        open_detail(item, curated_body(None), window, cx)
    })
    .unwrap();
    support::wait_real(cx, "the archive and the link", |cx| {
        support::present(cx, win, ids::store_file(0))
            && support::present(cx, win, ids::store_detail_link("repo"))
    });
    assert_eq!(
        support::label_of(cx, win, ids::STORE_DETAIL_BADGE).as_deref(),
        Some("В библиотеке")
    );
    assert_eq!(
        support::label_of(cx, win, ids::store_file(0)).as_deref(),
        Some("Скачать снова")
    );
    assert_eq!(
        support::label_of(cx, win, ids::store_detail_link("repo")).as_deref(),
        Some("Репозиторий")
    );
}

// Opens a curated HUD carrying `support`, `discord` and `steam_group` socials and reads their
// labels. The button's accessible name is the same string its visible label child draws.
fn curated_social_labels(
    cx: &mut TestAppContext,
) -> (Option<String>, Option<String>, Option<String>) {
    let (env, server) = (support::env(), support::StoreServer::start());
    let repo = server.mount_curated("rayshud", support::hud_zip_bytes("rayshud"), Duration::ZERO);
    let json = r#"{"social":{"support":"https://example.invalid/s","discord":"https://example.invalid/d","steam_group":"rayshud"}}"#;
    let (win, _) = support::store_window(
        cx,
        &env,
        &server,
        move |env| support::seed_curated(env, "rayshud", "rayshud", "raysfire", Some(&repo), json),
        |_, _| support::Blank,
    );
    let item = DetailItem {
        kind: StoreKind::CuratedHuds,
        id: StoreItemId::Curated("rayshud".into()),
        name: "rayshud".into(),
        in_library: false,
    };
    cx.update_window(win, |_, window, cx| {
        open_detail(item, curated_body(None), window, cx)
    })
    .unwrap();
    support::wait_real(cx, "the socials", |cx| {
        support::present(cx, win, ids::store_detail_social_label("support"))
    });
    (
        support::label_of(cx, win, ids::store_detail_link("social:support")),
        support::label_of(cx, win, ids::store_detail_link("social:discord")),
        support::label_of(cx, win, ids::store_detail_link("social:steam_group")),
    )
}

// Support is player text and follows the language; Discord is a brand and keeps its name.
#[gpui_kit::test]
fn the_curated_support_social_reads_in_russian(cx: &mut TestAppContext) {
    let _guard = LocaleGuard::switch("ru");
    let (help, discord, group) = curated_social_labels(cx);
    assert_eq!(help.as_deref(), Some("Поддержка"));
    assert_eq!(discord.as_deref(), Some("Discord"));
    assert_eq!(group.as_deref(), Some("Группа Steam"));
}

#[gpui_kit::test]
fn the_curated_support_social_reads_in_english(cx: &mut TestAppContext) {
    let _guard = LocaleGuard::switch("en");
    let (help, discord, group) = curated_social_labels(cx);
    assert_eq!(help.as_deref(), Some("Support"));
    assert_eq!(discord.as_deref(), Some("Discord"));
    assert_eq!(group.as_deref(), Some("Steam group"));
}

#[test]
fn download_toasts_read_in_russian() {
    let _guard = LocaleGuard::switch("ru");
    let kinds = [
        StoreKind::GameBananaHuds,
        StoreKind::Sounds,
        StoreKind::Crosshairs,
        StoreKind::Addons,
    ];
    assert_eq!(
        kinds.map(|k| downloaded_title(k, 1).to_string()),
        [
            "HUD скачан",
            "Звук скачан",
            "Прицел скачан",
            "Дополнение скачано"
        ]
    );
    assert_eq!(
        [3, 5, 21].map(|n| downloaded_title(StoreKind::Sounds, n).to_string()),
        ["3 звука скачано", "5 звуков скачано", "21 звук скачан"]
    );
    assert_eq!(
        kinds.map(|k| download_failed_title(k).to_string()),
        [
            "Не удалось скачать HUD",
            "Не удалось скачать звук",
            "Не удалось скачать прицел",
            "Не удалось скачать дополнение"
        ]
    );
    assert_eq!(
        stayed_description("Попробуйте снова.", &["a".into(), "b".into()]),
        "Попробуйте снова. Всё ещё в библиотеке: a, b."
    );
}

#[gpui_kit::test]
fn the_addon_detail_reads_in_russian(cx: &mut TestAppContext) {
    let _guard = LocaleGuard::switch("ru");
    let (env, server) = (support::env(), support::StoreServer::start());
    server.mount_gb_profile(
        8,
        serde_json::json!({
            "_idRow": 8, "_sName": "Addon 8", "_sText": "<p>Hello</p>", "_nDownloadCount": 12, "_bIsObsolete": true,
            "_aSubmitter": {"_sName": "vex"}, "_sProfileUrl": "https://gamebanana.com/mods/8",
            "_aContentRatings": {"sa": "Skimpy Attire"},
            "_aFiles": [{"_idRow": 2, "_sFile": "new.zip", "_nFilesize": 2048, "_tsDateAdded": 200, "_sAvResult": "clean", "_sDownloadUrl": "https://gamebanana.com/dl/2"}]
        }),
    );
    let w = addons::window(cx, &env, &server, |env| {
        addons::seed_gb_addons(env, &[(8, "textures", None, 1)]);
        addons::mark_synced(env, &["textures"]);
    });
    cx.update(|cx| tf2tools_app::pages::profiles::probe::Tf2Probe::install(cx, || false));
    addons::open_section(cx, &w, "textures");
    support::click_id(cx, w.win, ids::addon_gb_card("textures", GbId::new(8)));
    support::wait_real(cx, "the profile", |cx| {
        support::present(cx, w.win, ids::ADDON_DETAIL_DOWNLOADS)
    });
    assert_eq!(
        support::label_of(cx, w.win, ids::ADDON_DETAIL_RATINGS).as_deref(),
        Some("Для взрослых: Skimpy Attire")
    );
    assert_eq!(
        support::label_of(cx, w.win, ids::ADDON_DETAIL_OUTDATED).as_deref(),
        Some("Устарело")
    );
    assert_eq!(
        support::label_of(cx, w.win, ids::ADDON_DETAIL_INSTALL).as_deref(),
        Some("Установить")
    );
    assert_eq!(
        support::label_of(cx, w.win, ids::store_detail_link("gamebanana")).as_deref(),
        Some("Открыть на GameBanana")
    );
}

// The detail dialogs are dropped on close, so the language switches in place while the error shows.
#[gpui_kit::test]
fn a_kept_files_error_follows_a_language_switch(cx: &mut TestAppContext) {
    let _guard = LocaleGuard::hold();
    let (env, server) = (support::env(), support::StoreServer::start());
    server.mount_status("/apiv11/Mod/9", 503);
    let (win, _) = support::store_window(
        cx,
        &env,
        &server,
        |env| support::seed_gb_huds(env, &[(9, "Down")]),
        |_, _| support::Blank,
    );
    let item = DetailItem {
        kind: StoreKind::GameBananaHuds,
        id: gb(9),
        name: "Down".into(),
        in_library: false,
    };
    cx.update_window(win, |_, window, cx| {
        open_detail(item, gamebanana_body(None), window, cx)
    })
    .unwrap();
    support::wait_real(cx, "the inline error", |cx| {
        support::present(cx, win, ids::STORE_FILES_ERROR)
    });
    assert_eq!(
        support::label_of(cx, win, ids::STORE_FILES_ERROR).as_deref(),
        Some("GameBanana is having problems right now. Try again later.")
    );

    tf2tools_app::i18n::apply("ru");
    cx.update(|cx| cx.refresh_windows());
    support::settle(cx, win);
    assert_eq!(
        support::label_of(cx, win, ids::STORE_FILES_ERROR).as_deref(),
        Some("На сайте GameBanana сейчас неполадки. Попробуйте позже.")
    );
}

#[gpui_kit::test]
fn a_kept_addon_profile_error_follows_a_language_switch(cx: &mut TestAppContext) {
    let _guard = LocaleGuard::hold();
    let (env, server) = (support::env(), support::StoreServer::start());
    server.mount_status("/apiv11/Mod/8/ProfilePage", 503);
    let w = addons::window(cx, &env, &server, |env| {
        addons::seed_gb_addons(env, &[(8, "textures", None, 1)]);
        addons::mark_synced(env, &["textures"]);
    });
    addons::open_section(cx, &w, "textures");
    support::click_id(cx, w.win, ids::addon_gb_card("textures", GbId::new(8)));
    support::wait_real(cx, "the failure", |cx| {
        support::present(cx, w.win, ids::ADDON_DETAIL_ERROR)
    });
    assert_eq!(
        support::label_of(cx, w.win, ids::ADDON_DETAIL_ERROR).as_deref(),
        Some("GameBanana is having problems right now. Try again later.")
    );

    tf2tools_app::i18n::apply("ru");
    cx.update(|cx| cx.refresh_windows());
    support::settle(cx, w.win);
    assert_eq!(
        support::label_of(cx, w.win, ids::ADDON_DETAIL_ERROR).as_deref(),
        Some("На сайте GameBanana сейчас неполадки. Попробуйте позже.")
    );
}

#[gpui_kit::test]
fn the_update_banner_states_read_in_russian(cx: &mut TestAppContext) {
    let _guard = LocaleGuard::switch("ru");
    let env = support::env();
    let (u, fake) = fake_updater(cx, true);
    let s = support::shell_window(cx, &env, missing());
    let label = |cx: &mut TestAppContext, id: &'static str| support::label_of(cx, s.win, id);
    reach_available(cx, &u, &fake, offer("6.0.1", true));
    assert_eq!(
        label(cx, ids::UPDATE_BANNER_TEXT).as_deref(),
        Some("Доступно обновление v6.0.1")
    );
    assert_eq!(
        label(cx, ids::UPDATE_BANNER_ACTION).as_deref(),
        Some("Обновить")
    );
    support::click_id(cx, s.win, ids::UPDATE_BANNER_ACTION);
    let (sink, reply) = fake.next_download(cx);
    sink.report(42, 100);
    support::next_repaint(cx);
    assert_eq!(
        label(cx, ids::UPDATE_BANNER_TEXT).as_deref(),
        Some("Загрузка...")
    );
    drop(sink);
    reply.send(Ok(())).unwrap();
    wait_state(cx, &u, "Ready", |st| matches!(st, UpdateState::Ready(_)));
    assert_eq!(
        label(cx, ids::UPDATE_BANNER_TEXT).as_deref(),
        Some("Обновление готово — перезапустите, чтобы применить")
    );
    assert_eq!(
        label(cx, ids::UPDATE_BANNER_ACTION).as_deref(),
        Some("Перезапустить")
    );
}

// One sound (seed_sounds tags it "Mood: Fun"), so the unmatched tag "Pack" shows the
// no-match card; an empty store would show "could not load" instead.
fn tag_chip_reads_in(cx: &mut TestAppContext, lang: &str, chip: &str, clear: &str) {
    let _guard = LocaleGuard::switch(lang);
    let env = support::env();
    let config = StoreGridConfig::new(StoreKind::Sounds);
    let (win, grid) = support::store_grid_window(cx, &env, config, |env| {
        support::seed_sounds(env, &[(1, "Ding", "hitsound", None)])
    });
    support::wait_real(cx, "the grid", |cx| {
        cx.update(|cx| grid.read(cx).is_loaded() && !grid.read(cx).is_loading())
    });
    cx.update(|cx| grid.update(cx, |g, cx| g.set_tag(Some("Pack".into()), cx)));
    support::wait_real(cx, "the tag filter", |cx| {
        cx.update(|cx| grid.read(cx).shown() == Some(0) && !grid.read(cx).is_loading())
    });
    assert_eq!(
        support::label_of(cx, win, ids::store_tag_filter(StoreKind::Sounds)).as_deref(),
        Some(chip),
        "{lang}"
    );
    assert_eq!(
        support::label_of(cx, win, ids::STORE_EMPTY_CLEAR).as_deref(),
        Some(clear),
        "{lang}"
    );
}

#[gpui_kit::test]
fn the_tag_chip_reads_in_english(cx: &mut TestAppContext) {
    tag_chip_reads_in(cx, "en", "Tag: Pack", "Clear tag");
}

#[gpui_kit::test]
fn the_tag_chip_reads_in_german(cx: &mut TestAppContext) {
    tag_chip_reads_in(cx, "de", "Tag: Pack", "Tag entfernen");
}

#[gpui_kit::test]
fn the_tag_chip_reads_in_spanish(cx: &mut TestAppContext) {
    tag_chip_reads_in(cx, "es", "Etiqueta: Pack", "Quitar etiqueta");
}

#[gpui_kit::test]
fn the_tag_chip_reads_in_french(cx: &mut TestAppContext) {
    tag_chip_reads_in(cx, "fr", "Tag\u{a0}: Pack", "Retirer le tag");
}

#[gpui_kit::test]
fn the_tag_chip_reads_in_brazilian_portuguese(cx: &mut TestAppContext) {
    tag_chip_reads_in(cx, "pt-BR", "Tag: Pack", "Limpar tag");
}

#[gpui_kit::test]
fn the_tag_chip_reads_in_russian(cx: &mut TestAppContext) {
    tag_chip_reads_in(cx, "ru", "Тег: Pack", "Сбросить тег");
}

#[gpui_kit::test]
fn the_tag_chip_reads_in_chinese(cx: &mut TestAppContext) {
    tag_chip_reads_in(cx, "zh-CN", "标签：Pack", "清除标签");
}

#[gpui_kit::test]
fn the_favorites_toggle_reads_in_russian(cx: &mut TestAppContext) {
    let _guard = LocaleGuard::hold();
    let env = support::env();
    let (win, _grid) =
        support::store_grid_window(cx, &env, StoreGridConfig::new(StoreKind::Sounds), |_| {});
    tf2tools_app::i18n::apply("ru");
    cx.update(|cx| cx.refresh_windows());
    assert_eq!(
        support::label_of(cx, win, ids::store_favorites_filter(StoreKind::Sounds)).as_deref(),
        Some("Избранное")
    );
}

// A list never loaded says so and offers to load it, the sentence and button whole inside the
// narrowest window.
fn a_store_never_loaded_offers_to_load_in(cx: &mut TestAppContext, lang: &str, button: &str) {
    let _guard = LocaleGuard::switch(lang);
    let small = gpui_kit::size(gpui_kit::px(800.), gpui_kit::px(600.));
    let check = |cx: &mut TestAppContext, win, page| {
        let empty = ids::store_section_empty(page, "gamebanana");
        let load = ids::store_section_retry(page, "gamebanana");
        let text = support::label_of(cx, win, empty.clone()).expect("the line");
        assert_ne!(text, "This list hasn't been loaded yet.", "not translated");
        assert_eq!(
            support::label_of(cx, win, load.clone()).as_deref(),
            Some(button),
            "the button in {lang}"
        );
        let line = support::bounds_of(cx, win, empty).unwrap();
        let load = support::bounds_of(cx, win, load).unwrap();
        assert!(line.right() <= load.left(), "{line:?} under {load:?}");
        assert!(load.right() <= gpui_kit::px(800.), "{load:?} runs out");
    };
    {
        let (env, server) = (support::env(), support::StoreServer::start());
        let w = addons::window(cx, &env, &server, |_| {});
        cx.simulate_window_resize(w.win, small);
        let all = ids::store_source_chip(Page::AddonStore, "all");
        support::click_id(cx, w.win, all);
        support::wait_real(cx, "the add-ons line", |cx| {
            support::present(
                cx,
                w.win,
                ids::store_section_retry(Page::AddonStore, "gamebanana"),
            )
        });
        support::settle(cx, w.win);
        check(cx, w.win, Page::AddonStore);
    }
    let (env, server) = (support::env(), support::StoreServer::start());
    let s = support::maps::maps_shell(cx, &env, &server);
    let page = support::maps::open_maps(cx, &s);
    support::maps::open_all(cx, &s, &page);
    cx.simulate_window_resize(s.win, small);
    support::settle(cx, s.win);
    check(cx, s.win, Page::Maps);
}

#[gpui_kit::test]
fn a_store_never_loaded_offers_to_load_in_german(cx: &mut TestAppContext) {
    a_store_never_loaded_offers_to_load_in(cx, "de", "Jetzt laden");
}

#[gpui_kit::test]
fn a_store_never_loaded_offers_to_load_in_french(cx: &mut TestAppContext) {
    a_store_never_loaded_offers_to_load_in(cx, "fr", "Charger maintenant");
}
