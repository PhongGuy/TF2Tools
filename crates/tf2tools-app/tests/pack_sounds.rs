//! Sounds from a pack: the sound's own name with the pack's on a smaller line under it, on the
//! library cards, the Hitsound and Killsound cards and the profile editor's sound menus.

use crate::support;

use gpui_kit::{AppContext as _, ElementId, TestAppContext, px, size};
use support::graphics::found;
use support::scroll::bounds;
use tf2tools_app::ids;
use tf2tools_app::shell::route::Page;
use tf2tools_core::{ProfileDraft, Provenance, SoundEntry, SoundKind, Tf2Install};

const PACK: &str = "Star_'s super hitsound pack 1.3 (UPDATED with even more sounds)";

fn open_sounds(cx: &mut TestAppContext, s: &support::ShellWindow) {
    support::click_id(cx, s.win, ids::nav(Page::Sounds));
    let page = cx.update(|cx| s.shell.read(cx).sounds_page()).unwrap();
    support::wait_real(cx, "Sounds to load", |cx| {
        cx.update(|cx| page.read(cx).is_loaded())
    });
    support::settle(cx, s.win);
}

fn resize(cx: &mut TestAppContext, s: &support::ShellWindow, w: f32, h: f32) {
    cx.simulate_window_resize(s.win, size(px(w), px(h)));
    support::settle(cx, s.win);
}

fn label(cx: &mut TestAppContext, s: &support::ShellWindow, id: ElementId) -> Option<String> {
    support::label_of(cx, s.win, id)
}

fn local(s: &support::ShellWindow, env: &support::Env, name: &str) -> SoundEntry {
    let path = env.tmp.path().join("local.wav");
    std::fs::write(&path, support::wav_bytes()).unwrap();
    s.services
        .library
        .import_sound(&path, name, Provenance::Local)
        .unwrap()
}

#[gpui_kit::test]
fn a_card_shows_the_sounds_own_name_over_its_packs(cx: &mut TestAppContext) {
    let env = support::env();
    let s = support::shell_window(cx, &env, found(&env));
    let good = support::seed_pack_sound(&s.services, &env, "GoodJob", PACK);
    let beep = local(&s, &env, "beep");
    open_sounds(cx, &s);
    let (name, pack) = (
        ids::sound_name(good.folder_name()),
        ids::sound_pack(good.folder_name()),
    );
    assert_eq!(label(cx, &s, name.clone()).as_deref(), Some("GoodJob"));
    assert_eq!(label(cx, &s, pack.clone()).as_deref(), Some(PACK));
    let (name, pack) = (bounds(cx, s.win, name), bounds(cx, s.win, pack));
    assert!(name.bottom() <= pack.top() && name.left() == pack.left());
    assert!(pack.size.height < name.size.height, "the pack is smaller");
    assert!(!support::present(
        cx,
        s.win,
        ids::sound_pack(beep.folder_name())
    ));
}

// A pack's two lines and a long local name's two both end well above the buttons, in a narrow
// window as in a wide one.
#[gpui_kit::test]
fn both_kinds_of_two_line_title_keep_clear_of_the_buttons(cx: &mut TestAppContext) {
    let env = support::env();
    let s = support::shell_window(cx, &env, found(&env));
    let long = "A very long name of my own for a sound that has to run on to a second line";
    let pack = support::seed_pack_sound(&s.services, &env, long, PACK);
    let own = local(&s, &env, long);
    for (w, h) in [(800., 600.), (1280., 800.)] {
        resize(cx, &s, w, h);
        open_sounds(cx, &s);
        let ends = [
            (&pack, ids::sound_pack(pack.folder_name())),
            (&own, ids::sound_name(own.folder_name())),
        ];
        for (sound, last_line) in ends {
            let folder = sound.folder_name();
            let text = bounds(cx, s.win, last_line);
            let play = bounds(cx, s.win, ids::sound_play(folder));
            let card = bounds(cx, s.win, ids::sound_card(folder));
            assert!(
                text.bottom() + px(8.) <= play.top(),
                "{w}x{h}: the title ends at {:?}, the buttons start at {:?}",
                text.bottom(),
                play.top()
            );
            assert!(text.right() <= card.right() - px(24.), "{w}x{h}: {text:?}");
        }
        let two_lines = bounds(cx, s.win, ids::sound_name(own.folder_name()));
        assert!(two_lines.size.height >= px(36.), "{w}x{h}: {two_lines:?}");
    }
}

#[gpui_kit::test]
fn an_installed_slot_shows_the_name_the_same_way(cx: &mut TestAppContext) {
    let env = support::env();
    let s = support::shell_window(cx, &env, found(&env));
    let good = support::seed_pack_sound(&s.services, &env, "GoodJob", PACK);
    let beep = local(&s, &env, "beep");
    let tf2 = Tf2Install::from_path(&env.game).unwrap();
    let (hit, kill) = (SoundKind::Hitsound, SoundKind::Killsound);
    let library = &s.services.library;
    library.install_sound(good.id(), hit, &tf2).unwrap();
    library.install_sound(beep.id(), kill, &tf2).unwrap();
    open_sounds(cx, &s);
    let (name, pack) = (ids::sound_slot_name(hit), ids::sound_slot_pack(hit));
    assert_eq!(label(cx, &s, name.clone()).as_deref(), Some("GoodJob"));
    assert_eq!(label(cx, &s, pack.clone()).as_deref(), Some(PACK));
    let (name, pack) = (bounds(cx, s.win, name), bounds(cx, s.win, pack));
    assert!(name.bottom() <= pack.top());
    assert_eq!(
        label(cx, &s, ids::sound_slot_name(kill)).as_deref(),
        Some("beep")
    );
    assert!(!support::present(cx, s.win, ids::sound_slot_pack(kill)));
}

#[gpui_kit::test]
fn search_finds_a_sound_by_its_pack(cx: &mut TestAppContext) {
    let env = support::env();
    let s = support::shell_window(cx, &env, found(&env));
    let good = support::seed_pack_sound(&s.services, &env, "GoodJob", PACK);
    let beep = local(&s, &env, "beep");
    open_sounds(cx, &s);
    let page = cx.update(|cx| s.shell.read(cx).sounds_page()).unwrap();
    let input = cx.update(|cx| page.read(cx).search_input().clone());
    cx.update_window(s.win, |_, window, cx| {
        input.update(cx, |st, cx| st.set_value("super hit", window, cx))
    })
    .unwrap();
    support::settle(cx, s.win);
    assert!(support::present(
        cx,
        s.win,
        ids::sound_card(good.folder_name())
    ));
    assert!(!support::present(
        cx,
        s.win,
        ids::sound_card(beep.folder_name())
    ));
}

// Every row of the menu is as tall as the first, so the plain rows leave room for a pack too.
#[gpui_kit::test]
fn the_profiles_sound_menu_shows_the_name_the_same_way(cx: &mut TestAppContext) {
    let env = support::env();
    let s = support::shell_window(cx, &env, found(&env));
    let good = support::seed_pack_sound(&s.services, &env, "GoodJob", PACK);
    let beep = local(&s, &env, "beep");
    let draft = ProfileDraft::new("Comp").with_sounds(tf2tools_core::SlotMode::Set((None, None)));
    let profile = s.services.library.create_profile(&draft).unwrap();
    let page = support::profiles::page(cx, &s);
    support::profiles::edit(cx, &s, &page, profile.id());
    support::wait_real(cx, "the sound rows", |cx| {
        support::present(cx, s.win, ids::PROFILE_SOUND_HIT)
    });
    support::click_id(cx, s.win, ids::PROFILE_SOUND_HIT);
    let (good, beep) = (good.id().as_str(), beep.id().as_str());
    let pack = ids::profile_sound_option_pack(good);
    assert_eq!(label(cx, &s, pack.clone()).as_deref(), Some(PACK));
    let (row, next) = (
        bounds(cx, s.win, ids::profile_sound_option(good)),
        bounds(cx, s.win, ids::profile_sound_option(beep)),
    );
    let (upper, lower) = if row.top() < next.top() {
        (row, next)
    } else {
        (next, row)
    };
    assert!(
        upper.bottom() <= lower.top(),
        "{upper:?} runs into {lower:?}"
    );
    assert_eq!(row.size.height, next.size.height);
    let pack = bounds(cx, s.win, pack);
    assert!(pack.bottom() <= row.bottom() && pack.right() <= row.right());
    assert!(!support::present(
        cx,
        s.win,
        ids::profile_sound_option_pack(beep)
    ));
}
