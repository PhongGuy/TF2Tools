//! The Sound Store's pure view model: category pills, the card badge and counts, and the
//! sync banner's text, count and percentage.

use gpui_kit::SharedString;
use gpui_kit::assets::IconName;
use tf2tools_core::{PackShare, SoundKind, StoreKind};

use crate::i18n::{names, tr};
use crate::store_pack::text as pack_text;
use crate::widgets::sync_banner;
pub use crate::widgets::sync_banner::{banner_count, banner_percent};

/// One of v5's category pills above the sound grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    All,
    Hitsounds,
    Killsounds,
}

impl Category {
    /// The pills in v5's order.
    pub const ALL: [Category; 3] = [Category::All, Category::Hitsounds, Category::Killsounds];

    /// The pill's text.
    pub fn label(self) -> SharedString {
        match self {
            Category::All => tr!("sound_store.category.all"),
            Category::Hitsounds => tr!("sound_store.category.hitsounds"),
            Category::Killsounds => tr!("sound_store.category.killsounds"),
        }
    }

    /// The pill's id key.
    pub fn slug(self) -> &'static str {
        self.filter().unwrap_or("all")
    }

    /// The pill for the grid's store category; an unknown one reads as All.
    pub fn of(filter: Option<&str>) -> Self {
        Self::ALL
            .into_iter()
            .find(|c| c.filter() == filter)
            .unwrap_or(Category::All)
    }

    /// The store category the grid filters on; `None` shows every sound.
    pub fn filter(self) -> Option<&'static str> {
        match self {
            Category::All => None,
            Category::Hitsounds => Some("hitsound"),
            Category::Killsounds => Some("killsound"),
        }
    }
}

/// How much of a store sound the library holds, as its card button says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LibraryMark {
    Absent,
    /// Some but not all of the item's pack.
    Part {
        held: u32,
        total: u32,
    },
    Whole,
}

impl LibraryMark {
    /// A known pack share wins over `in_library`, which also holds for a part of the pack.
    pub fn of(in_library: bool, part: Option<PackShare>) -> Self {
        match part {
            Some(share) => Self::Part {
                held: share.held,
                total: share.total,
            },
            None if in_library => Self::Whole,
            None => Self::Absent,
        }
    }

    /// "Download", "2 of 13 in library" or "In Library".
    pub fn label(self) -> SharedString {
        match self {
            Self::Absent => tr!("store_download.button.download"),
            Self::Part { held, total } => pack_text::in_library_part(held, total),
            Self::Whole => tr!("store_download.button.in_library"),
        }
    }

    /// A check once the whole item is in, else the download arrow the button still offers.
    pub fn icon(self) -> IconName {
        match self {
            Self::Whole => IconName::CircleCheck,
            Self::Absent | Self::Part { .. } => IconName::Download,
        }
    }
}

/// v5's `categoryLabel`: "Hitsound", "Killsound", else "Sound", in the player's language.
pub fn category_label(category: Option<&str>) -> SharedString {
    match category {
        Some("hitsound") => names::sound_kind_name(SoundKind::Hitsound),
        Some("killsound") => names::sound_kind_name(SoundKind::Killsound),
        _ => tr!("sound_store.category.sound"),
    }
}

/// "Syncing sounds from GameBanana..." plus " Not all items loaded yet." when the store has rows.
pub fn banner_text(has_rows: bool) -> String {
    sync_banner::banner_text(StoreKind::Sounds, has_rows)
}
