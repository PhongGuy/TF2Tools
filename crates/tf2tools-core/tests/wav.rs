//! WAV header inspection: TF2's one accepted format, the rejected ones, and broken files.

use crate::common;

use common::wav_bytes;
use std::borrow::Cow;

use tf2tools_core::{WavError, inspect_wav, to_tf2_wav};

#[test]
fn accepts_16_bit_44_1_khz_stereo_pcm() {
    let info = inspect_wav(&wav_bytes(1, 2, 44_100, 16, 400)).unwrap();
    assert_eq!(info.format_tag(), 1);
    assert_eq!(info.channels(), 2);
    assert_eq!(info.sample_rate(), 44_100);
    assert_eq!(info.bits_per_sample(), 16);
}

#[test]
fn rejects_every_other_format_and_reports_it() {
    for (tag, channels, rate, bits) in [
        (1, 1, 44_100, 16),
        (1, 2, 22_050, 16),
        (1, 2, 48_000, 16),
        (1, 2, 44_100, 8),
        (1, 2, 44_100, 24),
        (3, 2, 44_100, 32),
    ] {
        let err = inspect_wav(&wav_bytes(tag, channels, rate, bits, 64)).unwrap_err();
        let WavError::Unsupported { found } = err else {
            panic!("{tag}/{channels}/{rate}/{bits}: expected Unsupported, got {err:?}");
        };
        assert_eq!(
            (
                found.format_tag(),
                found.channels(),
                found.sample_rate(),
                found.bits_per_sample()
            ),
            (tag, channels, rate, bits)
        );
    }
}

#[test]
fn the_unsupported_message_names_what_was_found() {
    let err = inspect_wav(&wav_bytes(1, 1, 22_050, 16, 64)).unwrap_err();
    let message = err.to_string();
    assert!(message.contains("1 channel(s)"), "{message}");
    assert!(message.contains("22050 Hz"), "{message}");
}

#[test]
fn chunks_before_fmt_are_skipped_with_padding() {
    let canonical = wav_bytes(1, 2, 44_100, 16, 8);
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&((canonical.len() - 8 + 14) as u32).to_le_bytes());
    bytes.extend_from_slice(b"WAVE");
    bytes.extend_from_slice(b"LIST");
    bytes.extend_from_slice(&5u32.to_le_bytes());
    bytes.extend_from_slice(b"INFOx\0"); // odd size 5 plus one pad byte
    bytes.extend_from_slice(&canonical[12..]);
    assert_eq!(inspect_wav(&bytes).unwrap().channels(), 2);
}

#[test]
fn broken_files_are_malformed() {
    let good = wav_bytes(1, 2, 44_100, 16, 8);
    let mut not_riff = good.clone();
    not_riff[..4].copy_from_slice(b"RIFX");
    let mut not_wave = good.clone();
    not_wave[8..12].copy_from_slice(b"AVI ");
    let mut no_fmt = good[..12].to_vec();
    no_fmt.extend_from_slice(b"data\x04\0\0\0abcd");
    let cut_fmt = good[..30].to_vec();
    for (name, bytes) in [
        ("empty", Vec::new()),
        ("not riff", not_riff),
        ("not wave", not_wave),
        ("no fmt chunk", no_fmt),
        ("fmt cut short", cut_fmt),
    ] {
        let err = inspect_wav(&bytes).unwrap_err();
        assert!(matches!(err, WavError::Malformed { .. }), "{name}: {err:?}");
    }
}

/// Builds a RIFF/WAVE file from (id, body) chunks, padding odd bodies and
/// letting a chunk declare a size other than its body length.
fn riff(chunks: &[(&[u8; 4], Option<u32>, &[u8])]) -> Vec<u8> {
    let mut body = b"WAVE".to_vec();
    for (id, declared, data) in chunks {
        body.extend_from_slice(*id);
        body.extend_from_slice(&declared.unwrap_or(data.len() as u32).to_le_bytes());
        body.extend_from_slice(data);
        if data.len() % 2 == 1 {
            body.push(0);
        }
    }
    let mut out = b"RIFF".to_vec();
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&body);
    out
}

/// The 16-byte fmt body for the given format.
fn fmt_body(tag: u16, channels: u16, rate: u32, bits: u16) -> Vec<u8> {
    let align = channels * bits / 8;
    let mut f = Vec::new();
    f.extend_from_slice(&tag.to_le_bytes());
    f.extend_from_slice(&channels.to_le_bytes());
    f.extend_from_slice(&rate.to_le_bytes());
    f.extend_from_slice(&(rate * u32::from(align)).to_le_bytes());
    f.extend_from_slice(&align.to_le_bytes());
    f.extend_from_slice(&bits.to_le_bytes());
    f
}

fn samples(values: &[i16]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn le_u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

/// Checks the canonical 44-byte stereo header and returns the samples after it.
fn stereo_samples(out: &[u8]) -> Vec<i16> {
    let info = inspect_wav(out).unwrap();
    assert_eq!(info.channels(), 2, "channels");
    assert_eq!(&out[..4], b"RIFF", "RIFF id");
    assert_eq!(le_u32_at(out, 4) as usize, out.len() - 8, "RIFF size");
    assert_eq!(&out[8..16], b"WAVEfmt ", "WAVE and fmt ids");
    assert_eq!(le_u32_at(out, 16), 16, "fmt size");
    assert_eq!(&out[20..36], &fmt_body(1, 2, 44_100, 16)[..], "fmt body");
    assert_eq!(&out[36..40], b"data", "data id");
    assert_eq!(le_u32_at(out, 40) as usize, out.len() - 44, "data size");
    out[44..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| i16::from_le_bytes(*b))
        .collect()
}

#[test]
fn a_playable_wav_is_borrowed_unchanged() {
    let bytes = riff(&[
        (b"fmt ", None, &fmt_body(1, 2, 44_100, 16)),
        (b"LIST", None, b"INFOabcd"),
        (b"data", None, &samples(&[1, 2, 3, 4])),
    ]);
    let out = to_tf2_wav(&bytes).unwrap();
    assert!(matches!(out, Cow::Borrowed(_)));
    assert_eq!(&*out, &bytes[..]);
}

#[test]
fn mono_samples_are_doubled_into_stereo() {
    let bytes = riff(&[
        (b"fmt ", None, &fmt_body(1, 1, 44_100, 16)),
        (b"data", None, &samples(&[1, -2, 3])),
    ]);
    let out = to_tf2_wav(&bytes).unwrap();
    assert!(matches!(out, Cow::Owned(_)));
    assert_eq!(le_u32_at(&out, 40), 12);
    assert_eq!(out.len(), 44 + 12);
    assert_eq!(stereo_samples(&out), [1, 1, -2, -2, 3, 3]);
}

#[test]
fn mono_conversion_skips_and_drops_other_chunks() {
    let bytes = riff(&[
        (b"LIST", None, b"INFOabcd"),
        (b"fmt ", None, &fmt_body(1, 1, 44_100, 16)),
        (b"junk", None, b"odd"),
        (b"data", None, &samples(&[7, -8])),
        (b"cue ", None, b"after-data"),
    ]);
    let out = to_tf2_wav(&bytes).unwrap();
    assert_eq!(stereo_samples(&out), [7, 7, -8, -8]);
    assert_eq!(out.len(), 44 + 8);
}

#[test]
fn mono_data_is_clamped_to_whole_samples_present() {
    let mut odd = samples(&[5, 6]);
    odd.push(9);
    let odd_len = riff(&[
        (b"fmt ", None, &fmt_body(1, 1, 44_100, 16)),
        (b"data", None, &odd),
    ]);
    assert_eq!(stereo_samples(&to_tf2_wav(&odd_len).unwrap()), [5, 5, 6, 6]);

    let mut past_eof = riff(&[(b"fmt ", None, &fmt_body(1, 1, 44_100, 16))]);
    past_eof.extend_from_slice(b"data");
    past_eof.extend_from_slice(&1000u32.to_le_bytes());
    past_eof.extend_from_slice(&samples(&[4, -4]));
    past_eof.push(1);
    assert_eq!(
        stereo_samples(&to_tf2_wav(&past_eof).unwrap()),
        [4, 4, -4, -4]
    );

    let empty = riff(&[
        (b"fmt ", None, &fmt_body(1, 1, 44_100, 16)),
        (b"data", None, b""),
    ]);
    assert!(stereo_samples(&to_tf2_wav(&empty).unwrap()).is_empty());
}

#[test]
fn mono_without_a_data_chunk_is_malformed() {
    let bytes = riff(&[(b"fmt ", None, &fmt_body(1, 1, 44_100, 16))]);
    let err = to_tf2_wav(&bytes).unwrap_err();
    assert!(matches!(err, WavError::Malformed { .. }), "{err:?}");
}

#[test]
fn other_formats_fail_as_inspect_wav_does() {
    let mut cut = wav_bytes(1, 1, 44_100, 16, 8);
    cut.truncate(30);
    for bytes in [
        wav_bytes(1, 1, 22_050, 16, 8),
        wav_bytes(1, 1, 44_100, 8, 8),
        wav_bytes(1, 3, 44_100, 16, 12),
        wav_bytes(0xFFFE, 1, 44_100, 16, 8),
        cut,
    ] {
        let converted = to_tf2_wav(&bytes).unwrap_err();
        let inspected = inspect_wav(&bytes).unwrap_err();
        assert_eq!(format!("{converted:?}"), format!("{inspected:?}"));
    }
}
