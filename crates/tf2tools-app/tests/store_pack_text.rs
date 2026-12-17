use tf2tools_app::store_pack::selection::PackRow;
use tf2tools_app::store_pack::text;
use tf2tools_core::{
    MemberRefusal, MemberVerdict, PackAudioError, StoreKind, WavError, WavInfo, to_tf2_wav,
};

/// A WAV header for `tag`, `channels`, `rate` and `bits` over `data_len` zero bytes.
fn wav_of(tag: u16, channels: u16, rate: u32, bits: u16, data_len: u32) -> Vec<u8> {
    let align = channels * (bits / 8);
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&tag.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * u32::from(align)).to_le_bytes());
    out.extend_from_slice(&align.to_le_bytes());
    out.extend_from_slice(&bits.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    out.resize(out.len() + data_len as usize, 0);
    out
}

fn found(tag: u16, channels: u16, rate: u32, bits: u16) -> WavInfo {
    match to_tf2_wav(&wav_of(tag, channels, rate, bits, 12)) {
        Err(WavError::Unsupported { found }) => found,
        other => panic!("expected Unsupported, got {other:?}"),
    }
}

#[test]
fn refusals_read_in_player_words() {
    assert_eq!(
        text::refusal(&MemberRefusal::Compressed),
        "MP3 or OGG file. TF2 only plays WAV."
    );
    let three = MemberRefusal::Unsupported {
        found: found(1, 3, 22_050, 16),
    };
    assert_eq!(
        text::refusal(&three),
        "Can't convert this WAV (16-bit, 22.05 kHz, 3 ch)."
    );
    let mpeg = MemberRefusal::Unsupported {
        found: found(0x55, 1, 44_100, 16),
    };
    assert_eq!(
        text::refusal(&mpeg),
        "Compressed WAV. TF2Tools can't convert it."
    );
    let junk = MemberRefusal::Malformed {
        message: "no fmt chunk".into(),
    };
    assert_eq!(text::refusal(&junk), "Not a readable WAV file.");
    let long = MemberRefusal::TooLong { max_seconds: 300 };
    assert_eq!(text::refusal(&long), "Longer than 300 seconds.");
}

fn row(verdict: MemberVerdict, in_library: bool) -> PackRow {
    PackRow {
        key: "k".into(),
        label: "k".into(),
        size: 1,
        verdict,
        in_library,
        previewable: true,
    }
}

#[test]
fn a_rows_status_puts_the_library_first() {
    let status = |r: &PackRow| text::row_status(StoreKind::Sounds, r).map(|s| s.to_string());
    assert_eq!(status(&row(MemberVerdict::Ready, false)), None);
    assert_eq!(
        status(&row(MemberVerdict::Converted, false)).as_deref(),
        Some("Converted for TF2")
    );
    assert_eq!(
        status(&row(MemberVerdict::Converted, true)).as_deref(),
        Some("In Library")
    );
    let refused = row(MemberVerdict::Refused(MemberRefusal::Compressed), false);
    assert_eq!(
        status(&refused).as_deref(),
        Some("MP3 or OGG file. TF2 only plays WAV.")
    );
}

#[test]
fn the_dialog_reads_in_english() {
    assert_eq!(text::choose(StoreKind::Sounds), "Choose sounds");
    assert_eq!(
        text::description(StoreKind::Sounds, "pack.zip", true),
        "Play any sound in pack.zip, then pick the ones to add."
    );
    assert_eq!(
        text::description(StoreKind::Sounds, "pack.zip", false),
        "Pick the sounds in pack.zip to add."
    );
    assert_eq!(
        text::description(StoreKind::Crosshairs, "pack.zip", false),
        "Look through the crosshairs in pack.zip, then pick the ones to add."
    );
    assert_eq!(text::download_selected(2), "Download selected (2)");
    assert_eq!(text::download_selected(1234), "Download selected (1,234)");
    assert_eq!(text::select_all(), "Select all");
    assert_eq!(text::select_none(), "Select none");
    assert_eq!(
        text::skipped_header(StoreKind::Sounds),
        "Some archives in this pack didn't open, so their sounds are missing:"
    );
}

#[test]
fn a_skipped_line_names_the_archive_and_cuts_a_long_reason() {
    assert_eq!(
        text::skipped_line("evil.zip", "unsafe path ../evil.wav"),
        "evil.zip: unsafe path ../evil.wav"
    );
    assert_eq!(
        text::skipped_line("a.zip", &"r".repeat(500)),
        format!("a.zip: {}…", "r".repeat(120))
    );
    assert_eq!(
        text::skipped_line(&"k".repeat(70), "bad"),
        format!("{}…: bad", "k".repeat(60))
    );
}

#[test]
fn a_failed_preview_reads_in_player_words() {
    let message = |e: PackAudioError| text::describe_pack_audio(&e).message;
    assert_eq!(
        message(PackAudioError::NotOpen),
        "This pack closed. Open it again to play its sounds."
    );
    assert_eq!(
        message(PackAudioError::TooLarge { limit: 16 }),
        "This sound is too big to preview."
    );
    assert_eq!(
        message(PackAudioError::UnknownMember { key: "x".into() }),
        "TF2Tools couldn't read this sound."
    );
}

#[test]
fn crosshair_refusals_read_as_image_problems() {
    assert_eq!(
        text::refusal(&MemberRefusal::BadImage {
            message: "x".into()
        })
        .to_string(),
        "Not a readable PNG."
    );
    assert_eq!(
        text::refusal(&MemberRefusal::TooLarge { max_side: 4096 }).to_string(),
        "Bigger than 4096 px a side."
    );
}

#[test]
fn the_crosshair_dialog_reads_in_english() {
    let kind = StoreKind::Crosshairs;
    assert_eq!(text::choose(kind), "Choose crosshairs");
    assert_eq!(
        text::description(kind, "pack.zip", true),
        "Look through the crosshairs in pack.zip, then pick the ones to add."
    );
    assert_eq!(
        text::skipped_header(kind),
        "Some VPKs in this pack didn't open, so their crosshairs are missing:"
    );
    assert_eq!(
        text::row_status(kind, &row(MemberVerdict::Converted, false)).as_deref(),
        Some("Converted from PNG")
    );
}
