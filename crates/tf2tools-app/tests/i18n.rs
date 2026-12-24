//! Tests that switch the process-wide locale. They live apart from tests/main.rs, whose English
//! assertions would race a switch, and each one holds a `LocaleGuard` for its whole body.

// Tests and their helpers may unwrap and panic; the workspace denies it in shipped code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![allow(clippy::wildcard_enum_match_arm)]

use std::sync::MutexGuard;

#[path = "support/mod.rs"]
mod support;

#[path = "i18n/apply.rs"]
mod apply;

#[path = "i18n/crosshairs.rs"]
mod crosshairs;

#[path = "i18n/de.rs"]
mod de;

#[path = "i18n/demos_tf.rs"]
mod demos_tf;

#[path = "i18n/es.rs"]
mod es;

#[path = "i18n/formats.rs"]
mod formats;

#[path = "i18n/forms.rs"]
mod forms;

#[path = "i18n/fr.rs"]
mod fr;

#[path = "i18n/graphics.rs"]
mod graphics;

#[path = "i18n/library.rs"]
mod library;

#[path = "i18n/maker_pages.rs"]
mod maker_pages;

#[path = "i18n/makers.rs"]
mod makers;

#[path = "i18n/logs.rs"]
mod logs;

#[path = "i18n/messages.rs"]
mod messages;

#[path = "i18n/profile_graphics.rs"]
mod profile_graphics;

#[path = "i18n/profile_header.rs"]
mod profile_header;

#[path = "i18n/pt_br.rs"]
mod pt_br;

#[path = "i18n/settings.rs"]
mod settings;

#[path = "i18n/shell.rs"]
mod shell;

#[path = "i18n/store_lists.rs"]
mod store_lists;

#[path = "i18n/store_pack.rs"]
mod store_pack;

#[path = "i18n/stores.rs"]
mod stores;

#[path = "i18n/updater.rs"]
mod updater;

#[path = "i18n/zh.rs"]
mod zh;

/// The locale lock for one test; English is back when it drops, panic included.
pub struct LocaleGuard {
    _lock: MutexGuard<'static, ()>,
}

impl LocaleGuard {
    /// Takes the lock and leaves the locale as it is (English).
    pub fn hold() -> Self {
        Self {
            _lock: tf2tools_app::i18n::test_lock(),
        }
    }

    /// Takes the lock and switches to `code`.
    pub fn switch(code: &str) -> Self {
        let guard = Self::hold();
        tf2tools_app::i18n::apply(code);
        guard
    }
}

impl Drop for LocaleGuard {
    // Runs before the lock field drops, so the next test always starts in English.
    fn drop(&mut self) {
        tf2tools_app::i18n::apply("en");
    }
}
