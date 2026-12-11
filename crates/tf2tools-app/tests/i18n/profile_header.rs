//! The profile editor's header crumb in the languages with the widest Cancel and Save, in the
//! slot Windows leaves at 800x600.

use gpui_kit::{TestAppContext, px};
use tf2tools_app::ids;
use tf2tools_core::{DraftItem, ProfileDraft, SlotMode};

use crate::LocaleGuard;
use crate::support;
use support::graphics::found;
use support::profiles::{assert_crumb_fits, at_windows_800x600, edit, page, seed};

// `cancel` is the language's Cancel, which the button keeps as its name even when icon-only.
fn fits_in(lang: &str, cancel: &str, cx: &mut TestAppContext) {
    let _guard = LocaleGuard::switch(lang);
    let env = support::env();
    let s = support::shell_window(cx, &env, found(&env));
    let seeded = seed(&s, &env);
    let draft = ProfileDraft::new("A rather long profile name for the header")
        .with_hud(SlotMode::Set(DraftItem::Pick(seeded.rayshud.id().clone())));
    let comp = s.services.library.create_profile(&draft).unwrap();
    // The editor opens first: French cards stand taller than a 600 px window shows.
    let page = page(cx, &s);
    edit(cx, &s, &page, comp.id());
    at_windows_800x600(cx, &s);
    assert_crumb_fits(cx, &s);
    assert_eq!(
        support::label_of(cx, s.win, ids::PROFILE_EDITOR_CANCEL).as_deref(),
        Some(cancel),
        "{lang}: Cancel keeps its name"
    );
}

#[gpui_kit::test]
fn cancel_and_save_fit_the_windows_header_in_german(cx: &mut TestAppContext) {
    fits_in("de", "Abbrechen", cx);
}

#[gpui_kit::test]
fn cancel_and_save_fit_the_windows_header_in_french(cx: &mut TestAppContext) {
    fits_in("fr", "Annuler", cx);
}

#[gpui_kit::test]
fn cancel_and_save_fit_the_windows_header_in_russian(cx: &mut TestAppContext) {
    fits_in("ru", "Отмена", cx);
}

// Widths measured in German must not keep English in the icon-only stage it never needs.
#[gpui_kit::test]
fn a_language_switch_measures_the_header_again(cx: &mut TestAppContext) {
    let _guard = LocaleGuard::switch("de");
    let env = support::env();
    let s = support::shell_window(cx, &env, found(&env));
    let seeded = seed(&s, &env);
    let draft = ProfileDraft::new("A rather long profile name for the header")
        .with_hud(SlotMode::Set(DraftItem::Pick(seeded.rayshud.id().clone())));
    let comp = s.services.library.create_profile(&draft).unwrap();
    let page = page(cx, &s);
    edit(cx, &s, &page, comp.id());
    at_windows_800x600(cx, &s);
    let german = support::bounds_of(cx, s.win, ids::PROFILE_EDITOR_CANCEL).unwrap();
    assert!(
        german.size.width < px(32.),
        "German needs the icon: {german:?}"
    );
    tf2tools_app::i18n::apply("en");
    cx.update(|cx| cx.refresh_windows());
    support::settle(cx, s.win);
    let english = support::bounds_of(cx, s.win, ids::PROFILE_EDITOR_CANCEL).unwrap();
    assert!(
        english.size.height == px(32.) && english.size.width > english.size.height,
        "English fits the normal text Cancel: {english:?}"
    );
    assert_crumb_fits(cx, &s);
}

// Every language words Use current, its tooltips and its failed read, not English's fallback.
#[test]
fn every_language_words_use_current() {
    let keys = [
        "profiles.editor.use_current",
        "profiles.editor.use_current_label",
        "profiles.editor.use_current_same",
        "profiles.editor.use_current_unmanaged",
        "profiles.editor.use_current_out_of_game",
        "profiles.editor.use_current_outside",
        "profiles.editor.use_current_needs_graphics",
        "profiles.editor.use_current_no_tf2",
        "messages.action.read_current",
    ];
    let words = |lang: &str, key: &str| tf2tools_app::_rust_i18n_try_translate(lang, key);
    for key in keys {
        let english = words("en", key).unwrap_or_else(|| panic!("en {key}"));
        for lang in ["de", "es", "fr", "pt-BR", "ru", "zh-CN"] {
            let text = words(lang, key).unwrap_or_else(|| panic!("{lang} {key}"));
            assert_ne!(text, english, "{lang} {key}");
        }
    }
}
