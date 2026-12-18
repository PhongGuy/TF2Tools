//! The TF2Tools desktop app: a GPUI window over `tf2tools-core` in v5's zinc dark look.
#![forbid(unsafe_code)]

// Compiles locales/*.yml into the crate; rust-i18n requires the call at the crate root.
rust_i18n::i18n!("locales", fallback = "en");

pub mod activity;
pub mod addon_detail;
pub mod addon_updates;
pub mod addons_sync;
pub mod app;
pub mod assets;
pub mod audio;
pub mod counts;
pub mod crash;
pub mod crosshair_repair;
pub mod crosshair_sync;
pub mod diagnostics;
pub mod favorites;
pub mod folder_load;
pub mod font_check;
pub mod gb_addon_installs;
pub mod gb_card;
pub(crate) mod hud_textures;
pub mod i18n;
pub mod ids;
pub mod keymap;
pub mod kill_icons;
pub mod leftovers;
pub mod library_events;
pub mod library_mark;
pub mod library_pack;
pub mod links;
pub mod loadout;
pub mod local_messages;
pub mod log_nicknames;
pub mod logs_sync;
pub mod logs_trim;
pub mod map_messages;
pub mod maps_sync;
pub mod mastercomfig_restore;
pub mod mature;
pub mod notices;
pub mod old_v4;
pub mod pages;
pub mod payload_checklist;
pub mod picker;
pub mod previews;
pub mod remote_images;
pub mod services;
pub mod shell;
pub mod store_detail;
pub mod store_download;
pub mod store_grid;
pub mod store_messages;
pub mod store_pack;
pub mod store_preview;
pub mod store_quick_download;
pub mod sync;
pub mod sync_messages;
pub mod theme;
pub mod timing;
pub mod tokio_bridge;
pub mod updater;
pub mod weapon_icons;
pub mod weapon_names;
pub mod widgets;

/// Kit init, the theme and the app's key bindings. Tests and the pilot call it.
pub fn init(cx: &mut gpui_kit::App) {
    // The kit mirrors its own widgets for a right-to-left system language, but the app's layout
    // is not written to mirror, so pin left to right before the kit picks a direction.
    gpui_base::LayoutDirection::Ltr.set_global(cx);
    gpui_kit::init(cx);
    // The kit keeps a tooltip up for a grace period after its button leaves the pointer, drawn
    // where the button was, so a scroll, click or page change left it floating over other
    // content. Without the grace it goes at once; moving straight onto a neighbour still swaps.
    gpui_kit::component::tooltip::TooltipDefaults::new()
        .with_grace_period(std::time::Duration::ZERO)
        .install(cx);
    shell::toast::ToastLayer::register(cx);
    audio::player::PlayerLayer::register(cx);
    theme::install(cx);
    keymap::bind(cx);
}

/// Runs the desktop app; exits 1 when the environment gives no data directory and 2 when
/// `TF2TOOLS_TIMING` holds an unknown value.
pub fn run() {
    diagnostics::init();
    let mode = match timing::TimingMode::from_env() {
        Ok(mode) => mode,
        Err(err) => {
            eprintln!("tf2tools: {err}");
            std::process::exit(2);
        }
    };
    let timer = (mode != timing::TimingMode::Off).then(|| timing::Timing::new(mode));
    if let Some(timer) = &timer {
        timer.mark("main");
    }
    let mut boot = match app::Boot::from_environment() {
        Ok(boot) => boot,
        Err(err) => {
            eprintln!("tf2tools: {err}");
            std::process::exit(1);
        }
    };
    crash::install_hook(
        crash::crash_dir(boot.data.root()),
        crash::recent::global().clone(),
    );
    if timer.is_some() {
        // Timing runs reach only a loopback fake server, or a closed port when none is named.
        let base = std::env::var("TF2TOOLS_LOOPBACK_BASE").ok();
        boot = boot.for_timing(base.as_deref());
    }
    gpui_kit::application()
        .with_assets(assets::AppAssets)
        .run(|cx| {
            init(cx);
            if let Some(timer) = timer {
                timing::install(cx, timer);
            }
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            // The window opens on a later tick; the task is awaited, since dropping it cancels the open.
            let opening = app::start(boot, cx);
            cx.spawn(async move |cx| match opening.await {
                Ok(_) => cx.update(|cx| cx.activate(true)),
                Err(err) => {
                    eprintln!("tf2tools: the window failed to open: {err}");
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();
        });
}
