//! Add-on Store helpers: a seeded GameBanana add-on catalogue and windows over it.

use std::sync::{Arc, Mutex};

use gpui_kit::{AnyWindowHandle, Context, Entity, Render, TestAppContext, Window};
use tf2tools_app::addons_sync::{AddonsRunner, AddonsSync};
use tf2tools_app::pages::addon_store::catalogue_tab::CatalogueTab;
use tf2tools_app::services::{Tf2State, install_tf2_state};
use tf2tools_app::sync::{ProgressSink, SyncSummary, SyncTick};
use tf2tools_app::sync_messages::{SyncFailure, sync_stopped};
use tf2tools_core::{AddonSection, SyncPart, Tf2Install};

/// Synced add-ons (id, section key, category, download rank): named "Addon {id}" by "vex",
/// `id` likes, added at `id`, a GameBanana thumbnail, no tags, neither mature nor obsolete.
pub fn seed_gb_addons(env: &super::Env, rows: &[(i64, &str, Option<u32>, i64)]) {
    let conn = rusqlite::Connection::open(env.data.db_path()).unwrap();
    for (id, section, category, rank) in rows {
        conn.execute(
            "INSERT INTO store_gb_addons (gb_id, section, name, author, thumbnail_url, like_count,
                date_added, category_id, category_name, download_rank, profile_url, tags_json, fetched_at)
             VALUES (?1, ?2, 'Addon ' || ?1, 'vex',
                'https://images.gamebanana.com/img/ss/mods/100-90_' || ?1 || '.jpg', ?1, ?1, ?3,
                CASE WHEN ?3 IS NULL THEN NULL ELSE 'Cat ' || ?3 END, ?4,
                'https://gamebanana.com/mods/' || ?1, '[]', 'x')",
            rusqlite::params![id, section, category, rank],
        )
        .unwrap();
    }
}

/// Category rows (id, name, parent id, section key).
pub fn seed_gb_addon_categories(env: &super::Env, rows: &[(u32, &str, u32, &str)]) {
    let conn = rusqlite::Connection::open(env.data.db_path()).unwrap();
    for (id, name, parent, section) in rows {
        conn.execute(
            "INSERT INTO store_gb_addon_categories (category_id, name, parent_id, section)
             VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![id, name, parent, section],
        )
        .unwrap();
    }
}

/// Marks each section key as having finished a full walk.
pub fn mark_synced(env: &super::Env, sections: &[&str]) {
    let conn = rusqlite::Connection::open(env.data.db_path()).unwrap();
    for key in sections {
        conn.execute(
            "INSERT INTO store_cache_meta (key, value) VALUES (?1, '1700000000')",
            [format!("gb_addons_{key}_last_synced")],
        )
        .unwrap();
    }
}

/// Runs `sql` against the env's database.
pub fn sql(env: &super::Env, sql: &str) {
    rusqlite::Connection::open(env.data.db_path())
        .unwrap()
        .execute_batch(sql)
        .unwrap();
}

/// Services over `env` pointed at `server` with TF2 found, then `seed`, then a 1200x900
/// window on `build`: `store_window` plus the TF2 state the add-on views read.
pub fn addons_window<V: Render>(
    cx: &mut TestAppContext,
    env: &super::Env,
    server: &super::StoreServer,
    seed: impl FnOnce(&super::Env),
    build: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
) -> (AnyWindowHandle, Entity<V>) {
    let found = Tf2State::Found(Tf2Install::from_path(&env.game).unwrap());
    super::store_window(cx, env, server, seed, move |window, cx| {
        install_tf2_state(cx, found);
        build(window, cx)
    })
}

/// A `CatalogueTab` on `section` (a key, or `None` for every section) in a page scroll div
/// alone in a window, returned once its first page landed.
pub fn tab_window(
    cx: &mut TestAppContext,
    env: &super::Env,
    server: &super::StoreServer,
    section: Option<&str>,
    seed: impl FnOnce(&super::Env),
) -> (AnyWindowHandle, Entity<CatalogueTab>) {
    let section = section.map(|key| AddonSection::by_key(key).unwrap());
    let (win, page) = addons_window(cx, env, server, seed, move |window, cx| {
        super::TestPage::around(
            window,
            cx,
            |w, cx| CatalogueTab::new(section, w, cx),
            CatalogueTab::set_page,
        )
    });
    let tab = cx.update(|cx| page.read(cx).child.clone());
    settled(cx, &tab);
    super::settle(cx, win);
    (win, tab)
}

/// Waits until `tab`'s current query has landed its first page.
pub fn settled(cx: &mut TestAppContext, tab: &Entity<CatalogueTab>) {
    super::wait_real(cx, "the add-on page", |cx| {
        cx.update(|cx| tab.read(cx).is_loaded())
    });
}

/// The GameBanana ids of `tab`'s cards, in order.
pub fn shown(cx: &mut TestAppContext, tab: &Entity<CatalogueTab>) -> Vec<u64> {
    cx.update(|cx| {
        tab.read(cx)
            .cards()
            .iter()
            .map(|c| c.card.id.get())
            .collect()
    })
}

use tf2tools_app::ids;
use tf2tools_app::shell::route::Page;

/// An Add-on Store window with TF2 found, `seed` run before the page opens.
pub fn window(
    cx: &mut TestAppContext,
    env: &super::Env,
    server: &super::StoreServer,
    seed: impl FnOnce(&super::Env),
) -> super::AddonStoreWindow {
    let state = Tf2State::Found(Tf2Install::from_path(&env.game).unwrap());
    super::addon_store_window(cx, env, server, state, |env, _| seed(env))
}

/// Shows the GameBanana chip narrowed to section `key` and returns its tab once that
/// section's first page landed.
pub fn open_section(
    cx: &mut TestAppContext,
    w: &super::AddonStoreWindow,
    key: &str,
) -> Entity<CatalogueTab> {
    let chip = ids::store_source_chip(Page::AddonStore, "gamebanana");
    super::click_id(cx, w.win, chip.clone());
    let tab = cx
        .update(|cx| w.page.read(cx).gamebanana())
        .expect("the tab is built on first show");
    settled(cx, &tab);
    super::settle(cx, w.win);
    super::click_id(cx, w.win, ids::ADDON_SECTION);
    super::click_id(cx, w.win, ids::select_option(ids::ADDON_SECTION, key));
    // The picked row closes over the cards; rest the pointer back on the chip, where a tab
    // click used to leave it, so no test starts under a pointer hold.
    let rest = super::bounds_of(cx, w.win, chip).unwrap().center();
    super::point_at(cx, w.win, rest);
    super::wait_real(cx, "the section", |cx| {
        cx.update(|cx| {
            tab.read(cx).section().map(|s| s.key()) == Some(key) && tab.read(cx).is_loaded()
        })
    });
    super::settle(cx, w.win);
    tab
}

/// A view that draws one card of `tab` through `CatalogueTab::card_cell`, as All draws them.
pub struct CellHost {
    tab: Entity<CatalogueTab>,
    ix: usize,
    _observe: gpui_kit::Subscription,
}

impl CellHost {
    pub fn new(tab: Entity<CatalogueTab>, ix: usize, cx: &mut gpui_kit::Context<Self>) -> Self {
        let _observe = cx.observe(&tab, |_, _, cx| cx.notify());
        Self { tab, ix, _observe }
    }

    pub fn tab(&self) -> &Entity<CatalogueTab> {
        &self.tab
    }
}

impl gpui_kit::Render for CellHost {
    fn render(
        &mut self,
        window: &mut gpui_kit::Window,
        cx: &mut gpui_kit::Context<Self>,
    ) -> impl gpui_kit::IntoElement {
        use gpui_kit::{ParentElement as _, Styled as _};
        let drawn = self.tab.read(cx).cards().len() > self.ix;
        gpui_kit::div()
            .w(gpui_kit::px(320.))
            .children(drawn.then(|| CatalogueTab::card_cell(&self.tab, self.ix, window, cx)))
    }
}

/// One add-ons sync the fake runner was asked for; the test reports progress and ends it.
pub struct FakeAddonsRun {
    pub force: bool,
    sink: Option<ProgressSink>,
    finish: Option<tokio::sync::oneshot::Sender<Result<SyncSummary, SyncFailure>>>,
}

impl FakeAddonsRun {
    pub fn report(&self, fetched: u32, total: u32) {
        self.sink
            .as_ref()
            .expect("a live run")
            .report(fetched, total);
    }

    /// Reports a tick that counts one part of a multi-part sync.
    pub fn report_part(&self, fetched: u32, total: u32, part: SyncPart) {
        self.sink
            .as_ref()
            .expect("a live run")
            .report_tick(SyncTick {
                fetched,
                total,
                part: Some(part),
            });
    }

    /// Drops the progress sink first, as a finished sync future does, then answers.
    pub fn finish(mut self, result: Result<SyncSummary, SyncFailure>) {
        self.sink.take();
        let _ = self.finish.take().expect("a live run").send(result);
    }
}

/// Installs an add-ons sync whose runs the test drives; runs cross tokio, so parking is allowed.
pub fn fake_addons_sync(
    cx: &mut TestAppContext,
) -> (Entity<AddonsSync>, std::sync::mpsc::Receiver<FakeAddonsRun>) {
    cx.executor().allow_parking();
    let (tx, rx) = std::sync::mpsc::channel();
    let tx = Mutex::new(tx);
    let runner: AddonsRunner = Arc::new(move |force, sink| {
        let (finish, done) = tokio::sync::oneshot::channel();
        let _ = tx.lock().unwrap().send(FakeAddonsRun {
            force,
            sink: Some(sink),
            finish: Some(finish),
        });
        Box::pin(async move {
            done.await
                .unwrap_or_else(|_| Err(sync_stopped("the test dropped the run".to_owned())))
        })
    });
    let sync = cx.update(|cx| AddonsSync::install(cx, runner));
    (sync, rx)
}

use tf2tools_app::pages::addon_store::mastercomfig_tab::MastercomfigTab;

/// Draws `tab`'s first card through `MastercomfigTab::card_cell` in a 320 px column.
pub struct McCellHost {
    tab: Entity<MastercomfigTab>,
    _observe: gpui_kit::Subscription,
}

impl McCellHost {
    pub fn new(tab: Entity<MastercomfigTab>, cx: &mut gpui_kit::Context<Self>) -> Self {
        let _observe = cx.observe(&tab, |_, _, cx| cx.notify());
        Self { tab, _observe }
    }

    pub fn tab(&self) -> &Entity<MastercomfigTab> {
        &self.tab
    }
}

impl gpui_kit::Render for McCellHost {
    fn render(
        &mut self,
        _: &mut gpui_kit::Window,
        cx: &mut gpui_kit::Context<Self>,
    ) -> impl gpui_kit::IntoElement {
        use gpui_kit::{ParentElement as _, Styled as _};
        let loaded = !self.tab.read(cx).items().is_empty();
        gpui_kit::div()
            .w(gpui_kit::px(320.))
            .children(loaded.then(|| MastercomfigTab::card_cell(&self.tab, 0, cx)))
    }
}
