//! A pack member's unsupported-format refusal reads correctly for a mono file in every locale.

use tf2tools_app::store_pack::text;
use tf2tools_core::{MemberRefusal, WavError, WavInfo, inspect_wav};

use crate::LocaleGuard;

/// The parsed header of a mono 16-bit PCM WAV at 4 kHz, below the rate TF2Tools converts.
fn mono_at_4_khz() -> WavInfo {
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&36u32.to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&4_000u32.to_le_bytes());
    out.extend_from_slice(&8_000u32.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&0u32.to_le_bytes());
    match inspect_wav(&out) {
        Err(WavError::Unsupported { found }) => found,
        other => panic!("expected Unsupported, got {other:?}"),
    }
}

#[test]
fn one_channel_reads_without_a_plural_noun() {
    let refusal = MemberRefusal::Unsupported {
        found: mono_at_4_khz(),
    };
    for (code, expected) in [
        ("en", "Can't convert this WAV (16-bit, 4 kHz, 1 ch)."),
        (
            "de",
            "Diese WAV lässt sich nicht umwandeln (16 Bit, 4 kHz, Kanäle: 1).",
        ),
        (
            "es",
            "No se puede convertir este WAV (16 bits, 4 kHz, canales: 1).",
        ),
        (
            "fr",
            "Impossible de convertir ce WAV (16\u{a0}bits, 4\u{a0}kHz, canaux\u{a0}: 1).",
        ),
        (
            "pt-BR",
            "Não é possível converter este WAV (16 bits, 4 kHz, canais: 1).",
        ),
        (
            "ru",
            "Не удаётся преобразовать этот WAV (16 бит, 4 кГц, каналов: 1).",
        ),
        ("zh-CN", "无法转换此 WAV（16 位，4 kHz，1 声道）。"),
    ] {
        let _guard = LocaleGuard::switch(code);
        assert_eq!(text::refusal(&refusal), expected, "{code}");
    }
}
