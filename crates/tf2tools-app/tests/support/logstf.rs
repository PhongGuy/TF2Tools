//! Shared logs.tf helpers: a shell over a mock logs.tf, its fixtures and page lookups.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use gpui_kit::{Entity, TestAppContext};
use serde_json::json;
use tf2tools_app::ids;
use tf2tools_app::kill_icons::{KillIconImages, LoadedKillIcons};
use tf2tools_app::pages::logs_tf::LogsTfPage;
use tf2tools_app::picker::ScriptedPicker;
use tf2tools_app::services::{Services, Tf2State};
use tf2tools_app::shell::route::Page;
use tf2tools_app::weapon_names::LoadedWeaponNames;
use tf2tools_core::{
    DemosClient, DemosEndpoints, LogsCache, LogsClient, LogsEndpoints, STEAM_ID64_BASE, SteamId,
    StoreConfig, TrackedPlayer, WeaponNames,
};

use crate::support;

pub fn sid(account: u64) -> SteamId {
    SteamId::from_id64(STEAM_ID64_BASE + account).unwrap()
}

/// Opens logs.tf through the sidebar and waits for its first load and any sync to finish.
pub fn open_page(cx: &mut TestAppContext, s: &support::ShellWindow) -> Entity<LogsTfPage> {
    support::click_id(cx, s.win, ids::nav(Page::LogsTf));
    let page = cx
        .update(|cx| s.shell.read(cx).logs_tf_page())
        .expect("a logs.tf page");
    support::wait_real(cx, "the logs.tf page", |cx| {
        cx.update(|cx| {
            let p = page.read(cx);
            p.is_loaded() && !p.is_syncing(cx)
        })
    });
    support::settle(cx, s.win);
    page
}

/// A logs client on `base` with no request spacing, over the services' own database.
pub fn logs_client(services: &Services, base: &str) -> LogsClient {
    LogsClient::new(
        LogsCache::new(services.db.clone()),
        LogsEndpoints::loopback(base),
    )
    .with_config(
        StoreConfig::default()
            .with_request_spacing(Duration::ZERO)
            .with_retry_backoff(Duration::from_millis(1)),
    )
}

/// A shell whose logs client talks to `base`, with `players` (account, name) tracked in order.
pub fn shell(
    cx: &mut TestAppContext,
    env: &support::Env,
    base: &str,
    players: &[(u64, &'static str)],
) -> support::ShellWindow {
    shell_with_picker(cx, env, base, players, Arc::new(ScriptedPicker::empty()))
}

/// Like `shell`, with the save and file picks `picker` scripts.
pub fn shell_with_picker(
    cx: &mut TestAppContext,
    env: &support::Env,
    base: &str,
    players: &[(u64, &'static str)],
    picker: Arc<ScriptedPicker>,
) -> support::ShellWindow {
    open_logs_shell(cx, env, base, None, players, picker)
}

/// A demos client on `base` with no request spacing and a 1 ms retry backoff.
pub fn demos_client(base: &str) -> DemosClient {
    DemosClient::new(DemosEndpoints::loopback(base)).with_config(
        DemosClient::default_config()
            .with_request_spacing(Duration::ZERO)
            .with_retry_backoff(Duration::from_millis(1)),
    )
}

/// Like `shell_with_picker`, with demos.tf served at `demos_base`.
pub fn shell_with_demos(
    cx: &mut TestAppContext,
    env: &support::Env,
    base: &str,
    demos_base: &str,
    players: &[(u64, &'static str)],
    picker: Arc<ScriptedPicker>,
) -> support::ShellWindow {
    open_logs_shell(cx, env, base, Some(demos_base), players, picker)
}

// The one shell both helpers open: logs.tf at `base`, `players` tracked, and demos.tf at
// `demos_base` when given, else the shell's dead demos client.
fn open_logs_shell(
    cx: &mut TestAppContext,
    env: &support::Env,
    base: &str,
    demos_base: Option<&str>,
    players: &[(u64, &'static str)],
    picker: Arc<ScriptedPicker>,
) -> support::ShellWindow {
    cx.executor().allow_parking();
    let base = base.to_owned();
    let demos_base = demos_base.map(str::to_owned);
    let players = players.to_vec();
    super::open_shell(
        cx,
        env,
        Tf2State::Missing { saved: None },
        picker,
        super::no_steam(),
        None,
        move |services| {
            let logs = logs_client(services, &base);
            for (account, name) in &players {
                logs.cache()
                    .add_player(&TrackedPlayer::new(sid(*account), *name))
                    .unwrap();
            }
            let mut tweaked = services.clone().with_logs(logs);
            if let Some(demos_base) = &demos_base {
                tweaked = tweaked.with_demos(demos_client(demos_base));
            }
            *services = tweaked;
        },
    )
}

/// A logs.tf list response holding (id, upload date) pairs.
pub fn list_body(logs: &[(u64, i64)]) -> Vec<u8> {
    let logs: Vec<_> = logs
        .iter()
        .map(|&(id, date)| {
            json!({"id": id, "title": format!("Log {id}"), "map": "cp_process_f12",
                   "date": date, "views": 0, "players": 12})
        })
        .collect();
    json!({"success": true, "results": logs.len(), "total": logs.len(), "parameters": {}, "logs": logs})
        .to_string()
        .into_bytes()
}

pub fn players_of(cx: &mut TestAppContext, page: &Entity<LogsTfPage>) -> Vec<String> {
    cx.update(|cx| {
        page.read(cx)
            .players()
            .iter()
            .map(|p| p.name().to_owned())
            .collect()
    })
}

pub const SIXES: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../tf2tools-core/tests/fixtures/logstf/log-4137103-6v6.json"
));
pub const HIGHLANDER: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../tf2tools-core/tests/fixtures/logstf/log-4150405-hl.json"
));

pub const ARIE: u64 = 231_702;

pub fn unix_now() -> i64 {
    chrono::Utc::now().timestamp()
}

pub fn day_ago(days: i64) -> i64 {
    unix_now() - days * 86_400
}

/// Serves Arie's list of logs 3 (the 6v6 fixture) and 2 (the highlander fixture).
pub fn serve_two_logs(server: &support::StoreServer) {
    server.mount_bytes(
        "/api/v1/log",
        list_body(&[(3, day_ago(1)), (2, day_ago(2))]),
    );
    server.mount_bytes("/json/3", SIXES.as_bytes().to_vec());
    server.mount_bytes("/json/2", HIGHLANDER.as_bytes().to_vec());
}

/// Serves Arie's two logs like `serve_two_logs`, with log 3 uploaded at `date`.
pub fn serve_two_logs_dated(server: &support::StoreServer, date: i64) {
    server.mount_bytes("/api/v1/log", list_body(&[(3, date), (2, day_ago(2))]));
    let mut sixes: serde_json::Value = serde_json::from_str(SIXES).unwrap();
    sixes["info"]["date"] = json!(date);
    server.mount_bytes("/json/3", sixes.to_string().into_bytes());
    server.mount_bytes("/json/2", HIGHLANDER.as_bytes().to_vec());
}

pub fn row_ids(cx: &mut TestAppContext, page: &Entity<LogsTfPage>) -> Vec<u64> {
    cx.update(|cx| page.read(cx).rows().iter().map(|r| r.id()).collect())
}

pub fn expanded(cx: &mut TestAppContext, page: &Entity<LogsTfPage>) -> Option<u64> {
    cx.update(|cx| page.read(cx).expanded())
}

/// Scrolls the page to its last log, since the grid fills most of the window above the list.
pub fn to_end(cx: &mut TestAppContext, page: &Entity<LogsTfPage>) {
    let state = cx.update(|cx| page.read(cx).list_state().clone());
    state.scroll_to_end();
}

/// Opens log `id`'s row and waits for its body to be parsed and drawn.
pub fn open_log(
    cx: &mut TestAppContext,
    s: &support::ShellWindow,
    page: &Entity<LogsTfPage>,
    id: u64,
) {
    to_end(cx, page);
    support::click_id(cx, s.win, ids::logstf_log(id));
    support::wait_real(cx, "the parsed log", |cx| {
        cx.update(|cx| page.read(cx).detail().is_some())
    });
    support::settle(cx, s.win);
}

/// Serves `account`'s list only, holding (id, upload date) pairs, after `delay`.
pub fn mount_list_for(
    server: &super::StoreServer,
    account: u64,
    logs: &[(u64, i64)],
    delay: std::time::Duration,
) {
    use wiremock::matchers::{method, path, query_param};
    use wiremock::{Mock, ResponseTemplate};
    let player = sid(account).id64().to_string();
    let reply = ResponseTemplate::new(200)
        .set_body_bytes(list_body(logs))
        .set_delay(delay);
    server.rt.block_on(
        Mock::given(method("GET"))
            .and(path("/api/v1/log"))
            .and(query_param("player", player.as_str()))
            .respond_with(reply)
            .mount(&server.server),
    );
}

/// Answers `account`'s list requests with `responder`, for a test that decides each reply.
pub fn mount_list_with(
    server: &super::StoreServer,
    account: u64,
    responder: impl wiremock::Respond + 'static,
) {
    use wiremock::matchers::{method, path, query_param};
    server.rt.block_on(
        wiremock::Mock::given(method("GET"))
            .and(path("/api/v1/log"))
            .and(query_param("player", sid(account).id64().to_string()))
            .respond_with(responder)
            .mount(&server.server),
    );
}

/// Holds replies until the test opens it, so a request stays in flight exactly as long as
/// the test needs. Wiremock answers under its own lock, so while a reply is held the server
/// takes no other request and `requests_to` would block; `arrived` counts instead.
#[derive(Clone, Default)]
pub struct Gate(Arc<(Mutex<bool>, Condvar, AtomicUsize)>);

impl Gate {
    /// How many held requests have reached the server.
    pub fn arrived(&self) -> usize {
        self.0.2.load(Ordering::SeqCst)
    }

    /// Lets every held reply, and every later one, through.
    pub fn open(&self) {
        *self.0.0.lock().unwrap() = true;
        self.0.1.notify_all();
    }
}

struct Held {
    gate: Gate,
    reply: wiremock::ResponseTemplate,
}

impl wiremock::Respond for Held {
    // A gate the test never opens gives way after ten seconds, so a failure cannot hang.
    fn respond(&self, _: &wiremock::Request) -> wiremock::ResponseTemplate {
        let (open, wake, arrived) = &*self.gate.0;
        arrived.fetch_add(1, Ordering::SeqCst);
        let shut = open.lock().unwrap();
        let _ = wake
            .wait_timeout_while(shut, Duration::from_secs(10), |open| !*open)
            .unwrap();
        self.reply.clone()
    }
}

/// Serves `body` at `route` behind `gate`, only for `account`'s requests when one is given.
pub fn mount_held(
    server: &super::StoreServer,
    gate: &Gate,
    route: &str,
    account: Option<u64>,
    body: Vec<u8>,
) {
    use wiremock::matchers::{method, path, query_param};
    let mut mock = wiremock::Mock::given(method("GET")).and(path(route));
    if let Some(account) = account {
        mock = mock.and(query_param("player", sid(account).id64().to_string()));
    }
    let held = Held {
        gate: gate.clone(),
        reply: wiremock::ResponseTemplate::new(200).set_body_bytes(body),
    };
    server
        .rt
        .block_on(mock.respond_with(held).mount(&server.server));
}

/// Answers `route` with `status` behind `gate`.
pub fn mount_held_status(server: &super::StoreServer, gate: &Gate, route: &str, status: u16) {
    use wiremock::matchers::{method, path};
    let held = Held {
        gate: gate.clone(),
        reply: wiremock::ResponseTemplate::new(status),
    };
    let mock = wiremock::Mock::given(method("GET")).and(path(route));
    server
        .rt
        .block_on(mock.respond_with(held).mount(&server.server));
}

/// How many requests for `route` the server has had.
pub fn requests_to(server: &super::StoreServer, route: &str) -> usize {
    server
        .rt
        .block_on(server.server.received_requests())
        .unwrap_or_default()
        .iter()
        .filter(|r| r.url.path() == route)
        .count()
}

/// How many list requests (`/api/v1/log`) the server has had for `account`.
pub fn list_requests_for(server: &super::StoreServer, account: u64) -> usize {
    let player = sid(account).id64().to_string();
    server
        .rt
        .block_on(server.server.received_requests())
        .unwrap_or_default()
        .iter()
        .filter(|r| r.url.path() == "/api/v1/log")
        .filter(|r| {
            r.url
                .query_pairs()
                .any(|(k, v)| k == "player" && v == player)
        })
        .count()
}

/// How many list requests (`/api/v1/log`) the server has had.
pub fn list_requests(server: &super::StoreServer) -> usize {
    requests_to(server, "/api/v1/log")
}

/// Downloads log `id` into the shell's cache through a second client on `beside`, as the
/// sync would, while the shell's own server may be held.
pub fn download_beside(cx: &mut TestAppContext, beside: &support::StoreServer, id: u64) {
    let services = cx.update(|cx| cx.global::<Services>().clone());
    let client = logs_client(&services, &beside.uri());
    beside
        .rt
        .block_on(client.fetch_log(id))
        .expect("the log downloads");
}

/// Scrolls the page so `target`, inside open log `log`'s panel, sits just under the list's top.
pub fn scroll_to_in_log(
    cx: &mut gpui_kit::TestAppContext,
    s: &super::ShellWindow,
    page: &gpui_kit::Entity<tf2tools_app::pages::logs_tf::LogsTfPage>,
    log: u64,
    target: impl Into<gpui_kit::ElementId>,
) {
    use gpui_kit::{ListOffset, px};
    let target = target.into();
    let item_ix = cx
        .update(|cx| page.read(cx).rows().iter().position(|r| r.id() == log))
        .expect("the log is listed")
        + 1;
    let state = cx.update(|cx| page.read(cx).list_state().clone());
    state.scroll_to(ListOffset {
        item_ix,
        offset_in_item: px(0.),
    });
    super::settle(cx, s.win);
    let row = super::bounds_of(cx, s.win, tf2tools_app::ids::logstf_log(log)).expect("the row");
    let at = super::bounds_of(cx, s.win, target).expect("the target is laid out");
    state.scroll_to(ListOffset {
        item_ix,
        offset_in_item: at.top() - row.top() - px(8.),
    });
    super::settle(cx, s.win);
}

/// The Original as an unlock and the stock Scattergun, in items_game's shape.
pub const NAMES_ITEMS: &str = r##""items_game" {
    "prefabs" { "weapon_scattergun" { "item_class" "tf_weapon_scattergun" "item_name" "#TF_Weapon_Scattergun" } }
    "items" {
        "13" { "name" "TF_WEAPON_SCATTERGUN" "prefab" "weapon_scattergun" }
        "513" { "item_class" "tf_weapon_rocketlauncher" "item_logname" "quake_rl" "item_name" "#TF_TheOriginal" "propername" "1" }
    }
}"##;
pub const NAMES_LANG: &str = r#""lang" { "Language" "English" "Tokens" { "TF_Weapon_Scattergun" "Scattergun" "TF_TheOriginal" "Original" } }"#;

pub fn weapon_names() -> WeaponNames {
    WeaponNames::from_files(NAMES_ITEMS, NAMES_LANG.as_bytes())
}

/// The session's weapon names on a loader that gives `weapon_names()` for any folder.
pub fn install_names(cx: &mut TestAppContext) -> Entity<LoadedWeaponNames> {
    cx.update(|cx| {
        LoadedWeaponNames::install_with(
            cx,
            Arc::new(|_: &Services, _: &std::path::Path| weapon_names()),
        )
    })
}

/// Loads `env`'s game into `names` and waits until the load lands.
pub fn load_names(cx: &mut TestAppContext, env: &support::Env, names: &Entity<LoadedWeaponNames>) {
    let tf = env.game.join("tf");
    cx.update(|cx| names.update(cx, |n, cx| n.show_game(Some(tf), cx)));
    support::wait_real(cx, "the weapon names", |cx| {
        cx.update(|cx| names.read(cx).names().get("scattergun").is_some())
    });
}

/// A 2x1 icon for scattergun alone, on a loader that gives it for any folder.
pub fn install_icons(cx: &mut TestAppContext) -> Entity<LoadedKillIcons> {
    cx.update(|cx| {
        LoadedKillIcons::install_with(
            cx,
            Arc::new(|_: &Services, _: &std::path::Path| {
                let image = tf2tools_app::previews::to_render_image(2, 1, vec![255; 8]).unwrap();
                KillIconImages::from_map(HashMap::from([("scattergun".to_owned(), image)]))
            }),
        )
    })
}

/// Loads `env`'s game into `icons` and waits until the load lands.
pub fn load_icons(cx: &mut TestAppContext, env: &support::Env, icons: &Entity<LoadedKillIcons>) {
    let tf = env.game.join("tf");
    cx.update(|cx| icons.update(cx, |i, cx| i.show_game(Some(tf), cx)));
    support::wait_real(cx, "the kill icons", |cx| {
        cx.update(|cx| icons.read(cx).icons().get("scattergun").is_some())
    });
}

// Log 3 is the 6v6 fixture: cp_gullywash_f9, uploaded 1792201829, 1714 s long. Log 2 is
// koth_proside_v1, so the same list never matches it.
pub const SIXES_MAP: &str = "cp_gullywash_f9";
pub const SIXES_DATE: i64 = 1_792_201_829;
pub const SIXES_LENGTH: u32 = 1714;
pub const DEMO_ID: u64 = 777;
pub const DEMO_NAME: &str = "match-20261017-2110-cp_gullywash_f9.dem";
pub const DEMO_ROUTE: &str = "/files/ab/777.dem";

/// A demos.tf list holding log 3's demo, its file on the demos.tf server at `base`.
pub fn sixes_list(base: &str) -> Vec<u8> {
    json!([{"id": DEMO_ID, "url": format!("{base}{DEMO_ROUTE}"), "name": DEMO_NAME,
            "server": "serveme.tf #1", "duration": SIXES_LENGTH + 20, "map": SIXES_MAP,
            "time": SIXES_DATE + 60, "playerCount": 12}])
    .to_string()
    .into_bytes()
}

/// `sixes_list` for a log 3 uploaded at `date`.
pub fn sixes_list_at(base: &str, date: i64) -> Vec<u8> {
    let mut list: serde_json::Value = serde_json::from_slice(&sixes_list(base)).unwrap();
    list[0]["time"] = json!(date + 2);
    list.to_string().into_bytes()
}

// Answers with `before` until its switch is set, then with `after`.
struct Switched {
    switch: Arc<AtomicBool>,
    before: wiremock::ResponseTemplate,
    after: wiremock::ResponseTemplate,
}

impl wiremock::Respond for Switched {
    fn respond(&self, _: &wiremock::Request) -> wiremock::ResponseTemplate {
        if self.switch.load(Ordering::SeqCst) {
            self.after.clone()
        } else {
            self.before.clone()
        }
    }
}

/// Answers `route` with `before` until the returned switch is set, then with `after`.
pub fn mount_switched(
    server: &super::StoreServer,
    route: &str,
    before: wiremock::ResponseTemplate,
    after: wiremock::ResponseTemplate,
) -> Arc<AtomicBool> {
    use wiremock::matchers::{method, path};
    let switch = Arc::new(AtomicBool::new(false));
    let switched = Switched {
        switch: Arc::clone(&switch),
        before,
        after,
    };
    let mock = wiremock::Mock::given(method("GET")).and(path(route));
    server
        .rt
        .block_on(mock.respond_with(switched).mount(&server.server));
    switch
}

/// The servers and shell behind an open log 3 whose demo demos.tf holds; drop it last.
pub struct DemoFooter {
    _logs: support::StoreServer,
    _demos: support::StoreServer,
    pub s: support::ShellWindow,
}

/// Arie's logs with demos.tf holding log 3's demo, in an 800x600 window, log 3 open with its
/// lookup found and scrolled to its footer.
pub fn demo_footer_at_800(cx: &mut TestAppContext, env: &support::Env) -> DemoFooter {
    let logs = support::StoreServer::start();
    serve_two_logs(&logs);
    let demos = support::StoreServer::start();
    demos.mount_bytes("/demos/", sixes_list(&demos.uri()));
    let picker = Arc::new(ScriptedPicker::new(Vec::new()));
    let s = shell_with_demos(
        cx,
        env,
        &logs.uri(),
        &demos.uri(),
        &[(ARIE, "Arie")],
        picker,
    );
    cx.simulate_window_resize(
        s.win,
        gpui_kit::size(gpui_kit::px(800.), gpui_kit::px(600.)),
    );
    let page = open_page(cx, &s);
    open_log(cx, &s, &page, 3);
    support::wait_real(cx, "the demo buttons", |cx| {
        support::present(cx, s.win, ids::logstf_demo_download(3))
    });
    scroll_to_in_log(cx, &s, &page, 3, ids::logstf_download(3));
    DemoFooter {
        _logs: logs,
        _demos: demos,
        s,
    }
}

/// Asserts every button in log `log`'s footer lies inside its panel, left and right.
pub fn assert_footer_fits(cx: &mut TestAppContext, s: &support::ShellWindow, log: u64) {
    let panel = support::bounds_of(cx, s.win, ids::logstf_log_panel(log)).expect("the panel");
    let buttons: [gpui_kit::ElementId; 5] = [
        ids::LOGSTF_CHAT_TOGGLE.into(),
        ids::LOGSTF_STREAKS_TOGGLE.into(),
        ids::logstf_download(log),
        ids::logstf_demo_download(log),
        ids::logstf_demo_link(log),
    ];
    for id in buttons {
        let at = support::bounds_of(cx, s.win, id.clone()).unwrap_or_else(|| panic!("{id:?}"));
        assert!(
            at.left() >= panel.left() && at.right() <= panel.right(),
            "{id:?} {at:?} runs past the panel {panel:?}"
        );
    }
}
