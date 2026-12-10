//! The Add-on Store's pure model: each addon's button state, its labels and the card order.

use gpui_kit::SharedString;
use tf2tools_core::{AddonEntry, StoreItem};

use crate::i18n::{counted_plural, format, tr};

/// What an addon card offers: a Download or Update button, or an In Library or Installed badge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddonState {
    Download,
    InLibrary,
    Installed,
    Update,
}

impl AddonState {
    /// The text v5 shows on the button or badge, in the player's language.
    pub fn label(self) -> SharedString {
        match self {
            Self::Download => tr!("store_download.button.download"),
            Self::InLibrary => tr!("store_download.button.in_library"),
            Self::Installed => tr!("addon_store.badge.installed"),
            Self::Update => tr!("addon_store.button.update"),
        }
    }

    /// True for the states drawn as buttons (Download and Update); the others are badges.
    pub fn is_action(self) -> bool {
        matches!(self, Self::Download | Self::Update)
    }
}

/// v5's order: Update (installed, store tag differs), Installed, In Library, else Download.
pub fn addon_state(entry: Option<&AddonEntry>) -> AddonState {
    match entry {
        Some(e) if e.is_installed() && e.update_available() => AddonState::Update,
        Some(e) if e.is_installed() => AddonState::Installed,
        Some(_) => AddonState::InLibrary,
        None => AddonState::Download,
    }
}

/// v5's "{n.toLocaleString()} downloads": "40,838 downloads", "1 download".
pub fn downloads_label(count: u64) -> String {
    counted_plural("addon_store.downloads", count, &format::grouped(count), &[]).to_string()
}

/// The store's addons by display name, ignoring case.
pub fn ordered(mut items: Vec<StoreItem>) -> Vec<StoreItem> {
    items.sort_by_cached_key(|item| item.name().to_lowercase());
    items
}

/// The header badge: the first item's release tag.
pub fn store_release(items: &[StoreItem]) -> Option<&str> {
    items.first().and_then(StoreItem::release_tag)
}
