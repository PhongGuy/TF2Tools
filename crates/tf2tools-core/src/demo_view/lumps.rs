//! Raw lump reads from a map BSP, decoding Valve's LZMA-compressed lumps.

pub(crate) const LUMP_LIGHTING: usize = 8;
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "used by the map props loader, Plan 2")
)]
pub(crate) const LUMP_LEAFS: usize = 10;
pub(crate) const LUMP_PAKFILE: usize = 40;
pub(crate) const LUMP_LIGHTING_HDR: usize = 53;
pub(crate) const LUMP_FACES_HDR: usize = 58;
/// Most bytes one lump may hold once decoded.
pub(crate) const MAX_LUMP_BYTES: usize = 64 * 1024 * 1024;

const LUMP_COUNT: usize = 64;
const HEADER_BYTES: usize = 8 + LUMP_COUNT * 16 + 4;
const LZMA_ID: &[u8] = b"LZMA";
// The id, the decoded and compressed sizes, then the 5 property bytes.
const LZMA_HEADER_BYTES: usize = 17;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum LumpError {
    /// The header or the lump's range lies outside the file.
    Truncated,
    /// The lump declares more than the cap.
    TooLarge,
    /// The LZMA stream does not decode to its declared size.
    Corrupt(String),
}

/// Lump `index` (0..64) of a v19-v21 BSP: its bytes, LZMA-decoded when they start with
/// Valve's `LZMA` header (id, u32 actual size, u32 compressed size, 5 property bytes,
/// raw stream). A zero-length lump is `Ok(vec![])`.
pub(crate) fn read_lump(bsp: &[u8], index: usize, max_bytes: usize) -> Result<Vec<u8>, LumpError> {
    // The header is the ident, the version, 64 lump entries of 16 bytes and the map revision.
    if index >= LUMP_COUNT || bsp.len() < HEADER_BYTES {
        return Err(LumpError::Truncated);
    }
    let entry = 8 + index * 16;
    let offset = read_u32(bsp, entry) as usize;
    let len = read_u32(bsp, entry + 4) as usize;
    if len == 0 {
        return Ok(Vec::new());
    }
    let stored = offset
        .checked_add(len)
        .and_then(|end| bsp.get(offset..end))
        .ok_or(LumpError::Truncated)?;
    if !stored.starts_with(LZMA_ID) {
        if stored.len() > max_bytes {
            return Err(LumpError::TooLarge);
        }
        return Ok(stored.to_vec());
    }
    decode_lzma(stored, max_bytes)
}

/// Lump `index`'s stored length from the header alone, without reading or decoding it; None
/// when the index or the header is out of range.
pub(crate) fn lump_len(bsp: &[u8], index: usize) -> Option<usize> {
    (index < LUMP_COUNT && bsp.len() >= HEADER_BYTES)
        .then(|| read_u32(bsp, 8 + index * 16 + 4) as usize)
}

/// Lump `index`'s version field from the header; None when the index or header is out of range.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "used by the map props loader, Plan 2")
)]
pub(crate) fn lump_version(bsp: &[u8], index: usize) -> Option<i32> {
    (index < LUMP_COUNT && bsp.len() >= HEADER_BYTES)
        .then(|| read_u32(bsp, 8 + index * 16 + 8) as i32)
}

// Valve's header carries the decoded size, so the cap is checked before any decoding, and
// the raw stream (no size field, no end marker) is decoded to exactly that many bytes.
fn decode_lzma(stored: &[u8], max_bytes: usize) -> Result<Vec<u8>, LumpError> {
    if stored.len() < LZMA_HEADER_BYTES {
        return Err(LumpError::Truncated);
    }
    let actual = read_u32(stored, 4) as usize;
    if actual > max_bytes {
        return Err(LumpError::TooLarge);
    }
    let options = lzma_rs::decompress::Options {
        unpacked_size: lzma_rs::decompress::UnpackedSize::UseProvided(Some(actual as u64)),
        memlimit: Some(max_bytes),
        allow_incomplete: false,
    };
    let mut stream = &stored[12..];
    let decoded = crate::panic_mark::catching(|| {
        let mut out = Vec::with_capacity(actual);
        lzma_rs::lzma_decompress_with_options(&mut stream, &mut out, &options).map(|()| out)
    });
    match decoded {
        Ok(Ok(out)) if out.len() == actual => Ok(out),
        Ok(Ok(out)) => Err(LumpError::Corrupt(format!(
            "decoded {} bytes, expected {actual}",
            out.len()
        ))),
        Ok(Err(err)) => Err(LumpError::Corrupt(err.to_string())),
        Err(_) => Err(LumpError::Corrupt("the decoder panicked".to_owned())),
    }
}

fn read_u32(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo_view::test_support::{BspOptions, PropSpec, Split, bsp};

    #[test]
    fn lump_version_reads_the_header_field() {
        let map = bsp(&BspOptions {
            leaf_version: 1,
            ..BspOptions::default()
        });
        assert_eq!(lump_version(&map, LUMP_LEAFS), Some(1));
        assert_eq!(lump_version(&map, 1), Some(0));
        assert_eq!(lump_version(&map, 64), None);
        assert_eq!(lump_version(&map[..100], LUMP_LEAFS), None);
    }

    #[test]
    fn the_extended_writer_reads_back_through_vbsp() {
        for leaf_version in [0, 1] {
            let opts = BspOptions {
                leaf_version,
                split: Some(Split { back_solid: false }),
                props: vec![
                    PropSpec::at("models/a.mdl", [1., 2., 3.]),
                    PropSpec::at("models/b.mdl", [4., 5., 6.]),
                ],
                prop_leaves: vec![0, 1],
                entities: vec![
                    "\"classname\" \"sky_camera\"\n\"origin\" \"40 10 5\"\n\"scale\" \"16\"".into(),
                ],
                ..BspOptions::default()
            };
            let parsed = vbsp::Bsp::read(&bsp(&opts)).unwrap();
            assert_eq!(parsed.leaves.iter().count(), 2, "v{leaf_version}");
            let models: Vec<&str> = parsed.static_props().map(|p| p.model()).collect();
            assert_eq!(models, ["models/a.mdl", "models/b.mdl"]);
            assert_eq!(parsed.static_props.leaf.leaves, [0, 1]);
            assert!(
                parsed
                    .entities
                    .iter()
                    .any(|e| e.prop("classname") == Some("sky_camera"))
            );
        }
    }

    #[test]
    fn the_default_map_is_unchanged() {
        let map = bsp(&BspOptions::default());
        // Measured from the writer before it gained leaves, areas, props and entities.
        const GOLDEN_LEN: usize = 2596;
        const GOLDEN_FNV: u64 = 17_346_765_185_733_207_260;
        let fnv = map.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
            (h ^ u64::from(*b)).wrapping_mul(0x100_0000_01b3)
        });
        assert_eq!((map.len(), fnv), (GOLDEN_LEN, GOLDEN_FNV));
        let parsed = vbsp::Bsp::read(&map).unwrap();
        assert_eq!(parsed.leaves.iter().count(), 1);
        assert_eq!(parsed.static_props().count(), 0);
    }

    // A BSP header with only lump `index` filled, its bytes right after the 1036-byte header.
    fn with_lump(index: usize, data: &[u8]) -> Vec<u8> {
        let mut out = b"VBSP".to_vec();
        out.extend_from_slice(&20i32.to_le_bytes());
        for i in 0..64 {
            let (offset, len) = if i == index {
                (1036i32, data.len() as i32)
            } else {
                (0, 0)
            };
            for v in [offset, len, 0, 0] {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        out.extend_from_slice(&1i32.to_le_bytes());
        assert_eq!(out.len(), 1036);
        out.extend_from_slice(data);
        out
    }

    // Valve's lump LZMA: header, then lzma-rs's properties and a stream with no size and no end marker.
    fn valve_lzma(data: &[u8]) -> Vec<u8> {
        let mut raw = Vec::new();
        let options = lzma_rs::compress::Options {
            unpacked_size: lzma_rs::compress::UnpackedSize::SkipWritingToHeader,
        };
        lzma_rs::lzma_compress_with_options(&mut &data[..], &mut raw, &options).unwrap();
        let mut out = b"LZMA".to_vec();
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&((raw.len() - 5) as u32).to_le_bytes());
        out.extend_from_slice(&raw);
        out
    }

    fn sample() -> Vec<u8> {
        (0..10_000u32)
            .flat_map(|i| (i % 251).to_le_bytes())
            .collect()
    }

    #[test]
    fn a_plain_lump_comes_back_as_stored() {
        let bsp = with_lump(LUMP_LIGHTING, b"abcd");
        assert_eq!(
            read_lump(&bsp, LUMP_LIGHTING, MAX_LUMP_BYTES),
            Ok(b"abcd".to_vec())
        );
    }

    #[test]
    fn an_empty_lump_is_empty() {
        let bsp = with_lump(LUMP_LIGHTING, b"abcd");
        assert_eq!(
            read_lump(&bsp, LUMP_LIGHTING_HDR, MAX_LUMP_BYTES),
            Ok(vec![])
        );
    }

    #[test]
    fn an_lzma_lump_decodes_to_its_bytes() {
        let data = sample();
        let bsp = with_lump(LUMP_LIGHTING, &valve_lzma(&data));
        assert_eq!(read_lump(&bsp, LUMP_LIGHTING, MAX_LUMP_BYTES), Ok(data));
    }

    #[test]
    fn a_declared_size_over_the_cap_is_refused_before_decoding() {
        let data = sample();
        let bsp = with_lump(LUMP_LIGHTING, &valve_lzma(&data));
        assert_eq!(
            read_lump(&bsp, LUMP_LIGHTING, data.len() - 1),
            Err(LumpError::TooLarge)
        );
        let plain = with_lump(LUMP_LIGHTING, &data);
        assert_eq!(
            read_lump(&plain, LUMP_LIGHTING, data.len() - 1),
            Err(LumpError::TooLarge)
        );
    }

    #[test]
    fn a_lump_past_the_end_of_the_file_is_truncated() {
        let mut bsp = with_lump(LUMP_LIGHTING, b"abcd");
        bsp.truncate(1038);
        assert_eq!(
            read_lump(&bsp, LUMP_LIGHTING, MAX_LUMP_BYTES),
            Err(LumpError::Truncated)
        );
        assert_eq!(
            read_lump(&bsp[..100], LUMP_LIGHTING, MAX_LUMP_BYTES),
            Err(LumpError::Truncated)
        );
        assert_eq!(
            read_lump(&bsp, 64, MAX_LUMP_BYTES),
            Err(LumpError::Truncated)
        );
    }

    #[test]
    fn a_damaged_lzma_stream_is_corrupt() {
        let mut lump = valve_lzma(&sample());
        let mid = lump.len() / 2;
        lump.truncate(mid);
        let bsp = with_lump(LUMP_LIGHTING, &lump);
        assert!(matches!(
            read_lump(&bsp, LUMP_LIGHTING, MAX_LUMP_BYTES),
            Err(LumpError::Corrupt(_))
        ));
    }
}
