//! How much of a store item the library holds, as a store card's download button reads it.

use gpui_kit::SharedString;
use gpui_kit::assets::IconName;
use tf2tools_core::PackShare;

use crate::i18n::tr;
use crate::store_pack::text as pack_text;

/// How much of a store item the library holds, as its card button says.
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
