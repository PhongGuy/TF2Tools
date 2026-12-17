//! Every string the store pack dialog shows, in the current language. Pack labels, keys and
//! skip reasons are untrusted plain text, cut to a bounded length before they are shown.

use gpui_kit::SharedString;
use tf2tools_core::{MemberRefusal, MemberVerdict, PackAudioError, StoreKind, WavInfo};

use super::selection::{PackRow, cut};
use crate::i18n::{format, labelled, tr};
use crate::store_messages::StoreFailure;

/// Skipped archive keys and reasons are cut to these many chars plus "…".
const SKIP_KEY_CHARS: usize = 60;
const SKIP_REASON_CHARS: usize = 120;

/// The detail file row's button and the dialog's title for a pack of `kind`.
pub fn choose(kind: StoreKind) -> SharedString {
    match crosshairs(kind) {
        true => tr!("crosshair_store.pack.choose"),
        false => tr!("sound_store.pack.choose"),
    }
}

/// The line under the title, naming the store file. A sound pack offers to play its sounds
/// only when `playable` says a listed row can be played.
pub fn description(kind: StoreKind, file: &str, playable: bool) -> SharedString {
    match (crosshairs(kind), playable) {
        (true, _) => tr!("crosshair_store.pack.description", file = file),
        (false, true) => tr!("sound_store.pack.description", file = file),
        (false, false) => tr!("sound_store.pack.description_no_play", file = file),
    }
}

// Crosshair packs read their own strings; every other kind reads the sound pack's.
fn crosshairs(kind: StoreKind) -> bool {
    kind == StoreKind::Crosshairs
}

/// The import button with the grouped count of ticked sounds.
pub fn download_selected(count: usize) -> SharedString {
    let count = format::grouped(u64::try_from(count).unwrap_or(u64::MAX));
    tr!("sound_store.pack.download", count = count)
}

/// How many of a pack's usable sounds the library holds, as "2 of 13 in library".
pub fn in_library_part(held: u32, total: u32) -> SharedString {
    tr!(
        "sound_store.pack.in_library_part",
        held = format::grouped(u64::from(held)),
        total = format::grouped(u64::from(total))
    )
}

/// The button label that ticks every selectable sound in the pack.
pub fn select_all() -> SharedString {
    tr!("sound_store.pack.select_all")
}

/// The button label that clears every ticked sound.
pub fn select_none() -> SharedString {
    tr!("sound_store.pack.select_none")
}

/// The status of a member whose import converts it: a sound into WAV, a crosshair from PNG.
pub fn converted(kind: StoreKind) -> SharedString {
    match crosshairs(kind) {
        true => tr!("crosshair_store.pack.converted"),
        false => tr!("sound_store.pack.converted"),
    }
}

/// The heading over the archives inside the pack that did not open.
pub fn skipped_header(kind: StoreKind) -> SharedString {
    match crosshairs(kind) {
        true => tr!("crosshair_store.pack.skipped"),
        false => tr!("sound_store.pack.skipped"),
    }
}

/// One skipped archive as "key: reason", each cut to its bound first.
pub fn skipped_line(key: &str, reason: &str) -> String {
    labelled(cut(key, SKIP_KEY_CHARS), cut(reason, SKIP_REASON_CHARS))
}

/// Why import refuses a member, in player words.
pub fn refusal(refusal: &MemberRefusal) -> SharedString {
    match refusal {
        MemberRefusal::Compressed => tr!("sound_store.pack.refused.compressed"),
        MemberRefusal::Unsupported { found } => unsupported(found),
        MemberRefusal::Malformed { .. } => tr!("sound_store.pack.refused.malformed"),
        MemberRefusal::TooLong { max_seconds } => {
            tr!("sound_store.pack.refused.too_long", seconds = max_seconds)
        }
        MemberRefusal::BadImage { .. } => tr!("crosshair_store.pack.refused.bad_image"),
        MemberRefusal::TooLarge { max_side } => {
            tr!("crosshair_store.pack.refused.too_large", side = max_side)
        }
        _ => tr!("sound_store.pack.refused.unplayable"),
    }
}

// Only a PCM or float WAV's bits, rate and channels mean something to the player; any other
// tag is a compressed WAV whose header numbers say nothing useful.
fn unsupported(found: &WavInfo) -> SharedString {
    match found.format_tag() {
        1 | 3 | 0xFFFE => {
            let rate =
                format::decimal_point(&(f64::from(found.sample_rate()) / 1000.0).to_string());
            tr!(
                "sound_store.pack.refused.unsupported",
                bits = found.bits_per_sample(),
                rate = rate,
                channels = found.channels()
            )
        }
        _ => tr!("sound_store.pack.refused.encoded"),
    }
}

/// A row's status beside its label: in the library first, then a refusal, then a conversion.
pub fn row_status(kind: StoreKind, row: &PackRow) -> Option<SharedString> {
    if row.in_library {
        return Some(tr!("store_download.button.in_library"));
    }
    match &row.verdict {
        MemberVerdict::Refused(why) => Some(refusal(why)),
        MemberVerdict::Converted => Some(converted(kind)),
        MemberVerdict::Ready | _ => None,
    }
}

/// A failed preview of a pack member in player words, keeping the raw error for the log.
pub fn describe_pack_audio(err: &PackAudioError) -> StoreFailure {
    let message = match err {
        PackAudioError::NotOpen => tr!("sound_store.pack.audio.not_open"),
        PackAudioError::TooLarge { .. } => tr!("sound_store.pack.audio.too_large"),
        PackAudioError::UnknownMember { .. }
        | PackAudioError::NotAudio { .. }
        | PackAudioError::Io { .. }
        | _ => tr!("sound_store.pack.audio.unreadable"),
    };
    StoreFailure::new(message, err.to_string())
}
