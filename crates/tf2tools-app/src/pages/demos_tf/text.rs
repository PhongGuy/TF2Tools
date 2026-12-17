//! The Demos.tf list's wording, kept free of UI so tests read it without a window.

use gpui_kit::SharedString;
use tf2tools_core::{DemoFormat, DemosError, DemosRange};

use crate::i18n::{Phrase, tr};

/// A demo's row title: its server and both teams, or the server alone when a team is unnamed.
pub fn demo_title(server: &str, red: &str, blue: &str) -> String {
    if red.is_empty() || blue.is_empty() {
        server.to_owned()
    } else {
        format!("{server} - {red} vs {blue}")
    }
}

/// The name a demo's format shows under.
pub fn format_label(format: DemoFormat) -> SharedString {
    match format {
        DemoFormat::Highlander => tr!("demos_tf.format.hl"),
        DemoFormat::Prolander => tr!("demos_tf.format.prolander"),
        DemoFormat::Sixes => tr!("demos_tf.format.sixes"),
        DemoFormat::Fours => tr!("demos_tf.format.fours"),
        DemoFormat::Threes => tr!("demos_tf.format.threes"),
        DemoFormat::Twos => tr!("demos_tf.format.twos"),
        DemoFormat::Ones => tr!("demos_tf.format.ones"),
        DemoFormat::Ultiduo => tr!("demos_tf.format.ultiduo"),
        DemoFormat::BBall => tr!("demos_tf.format.bball"),
        // Every known variant is named for the lint; a future one reads as Other.
        DemoFormat::Other | _ => tr!("demos_tf.format.misc"),
    }
}

/// A range stop's label under the slider: one fixed text per stop.
pub fn range_label(range: DemosRange) -> SharedString {
    match range {
        DemosRange::Day1 => tr!("demos_tf.range.day"),
        DemosRange::Week1 => tr!("demos_tf.range.week"),
        DemosRange::Month1 => tr!("demos_tf.range.month"),
        DemosRange::Months3 => tr!("demos_tf.range.months3"),
        DemosRange::Year1 => tr!("demos_tf.range.year"),
        DemosRange::All | _ => tr!("demos_tf.range.all"),
    }
}

/// Why a page of the list failed to load, worded as what the player can do about it.
pub fn list_error(error: &DemosError) -> SharedString {
    list_error_phrase(Some(error)).text()
}

/// `list_error` as a phrase worded each time it is read; a failure without an error (the
/// task stopped) reads as demos.tf being down.
pub fn list_error_phrase(error: Option<&DemosError>) -> Phrase {
    match error {
        Some(DemosError::Network { .. }) => Phrase::new(|| tr!("logs_tf.download.offline")),
        Some(DemosError::RateLimited { .. }) => Phrase::new(|| tr!("logs_tf.demo.busy")),
        // Every other failure is demos.tf's, so it shares the down text; the wildcard too.
        Some(
            DemosError::Http { .. }
            | DemosError::Gone
            | DemosError::Cursor
            | DemosError::TooLarge { .. }
            | DemosError::Unreadable
            | DemosError::ForeignUrl { .. }
            | DemosError::Write { .. }
            | _,
        )
        | None => Phrase::new(|| tr!("logs_tf.demo.down")),
    }
}

/// The percent a running save shows on its button once the demo's size is known.
pub fn download_text(saving: Option<Option<u8>>) -> Option<SharedString> {
    saving
        .flatten()
        .map(|done| crate::i18n::format::percent(u64::from(done)))
}

/// The footer while a page loads: plain at first, then with the seconds it has waited, and
/// with the pages read once the format filter has had to skip some.
pub fn loading_text(waited: std::time::Duration, pages: usize) -> SharedString {
    let seconds = waited.as_secs();
    if pages > 1 {
        return tr!("demos_tf.loading_pages", pages = pages, seconds = seconds);
    }
    if seconds >= 3 {
        return tr!("demos_tf.loading_for", seconds = seconds);
    }
    tr!("demos_tf.loading")
}
