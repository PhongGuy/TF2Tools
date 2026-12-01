//! The map's baked light: `ColorRGBExp32` samples decoded into an RGB9E5 lightmap atlas.

use super::mesh::{LightTile, LightmapLayout};

// Largest value an RGB9E5 word holds: a 9-bit mantissa of 511 at the top exponent.
const RGB9E5_MAX: f32 = 65408.0;
// The light of an untouched texel: half, since the viewer doubles the lightmap to overbright.
const NEUTRAL: f32 = 0.5;
// Bytes per `ColorRGBExp32` sample and per `dface_t` in the HDR faces lump.
const SAMPLE_BYTES: usize = 4;
const FACE_BYTES: usize = 56;
const FACE_LIGHT_OFFSET: usize = 20;
// A bumped face stores its flat lightmap and three bump-basis lightmaps per style.
const BUMP_BLOCKS: usize = 4;

/// `ColorRGBExp32` to linear RGB: each channel times 2^exponent / 255, exponent signed.
pub(crate) fn rgbexp_to_linear(sample: [u8; 4]) -> [f32; 3] {
    let scale = 2f32.powi(i32::from(sample[3] as i8)) / 255.0;
    [sample[0], sample[1], sample[2]].map(|c| f32::from(c) * scale)
}

/// Packs linear RGB (clamped to 0..=65408) into an `Rgb9e5Ufloat` word.
pub(crate) fn rgb9e5(rgb: [f32; 3]) -> u32 {
    // The shared-exponent pack: pick the exponent from the brightest channel, then round each
    // channel to a 9-bit mantissa, bumping the exponent once if the brightest rounds to 512.
    let c = rgb.map(|v| {
        if v.is_nan() {
            0.0
        } else {
            v.clamp(0.0, RGB9E5_MAX)
        }
    });
    let max = c[0].max(c[1]).max(c[2]);
    let floor = if max > 0.0 {
        max.log2().floor() as i32
    } else {
        -16
    };
    let mut exp = floor.max(-16) + 16;
    let mut denom = 2f32.powi(exp - 24);
    if (max / denom).round() >= 512.0 {
        exp += 1;
        denom *= 2.0;
    }
    let [r, g, b] = c.map(|v| ((v / denom).round() as u32).min(511));
    r | g << 9 | b << 18 | (exp as u32) << 27
}

/// The atlas for `layout`: `side * side` words, every texel neutral (0.5, which the viewer's
/// 2x overbright draws at the texture's own colour) except each tile's luxels and 1-texel
/// border, read from `lump` at the tile's offset (or `offsets[face]` when given, for the HDR
/// path). A tile whose block, `width * height * styles * (4 if bumped)` samples of 4 bytes,
/// does not fit in `lump` stays neutral.
pub(crate) fn fill(layout: &LightmapLayout, lump: &[u8], offsets: Option<&[i32]>) -> Vec<u32> {
    let side = layout.side() as usize;
    let mut atlas = vec![rgb9e5([NEUTRAL; 3]); side * side];
    for tile in layout.tiles() {
        let Some(start) = block_start(tile, lump.len(), offsets) else {
            continue;
        };
        let (x, y) = (tile.x() as usize, tile.y() as usize);
        let (w, h) = (tile.width() as usize, tile.height() as usize);
        if x == 0 || y == 0 || x + w + 1 > side || y + h + 1 > side {
            continue;
        }
        // Each border texel repeats its nearest edge luxel, so bilinear sampling at the tile
        // edge never bleeds a neighbour's light.
        for ty in 0..h + 2 {
            let sy = ty.clamp(1, h) - 1;
            for tx in 0..w + 2 {
                let sx = tx.clamp(1, w) - 1;
                let at = start + (sy * w + sx) * SAMPLE_BYTES;
                let sample = [lump[at], lump[at + 1], lump[at + 2], lump[at + 3]];
                atlas[(y - 1 + ty) * side + x - 1 + tx] = rgb9e5(rgbexp_to_linear(sample));
            }
        }
    }
    atlas
}

// Where a tile's style-0 flat block starts in `lump`, or None when its offset is missing or
// negative, or its whole block does not fit.
fn block_start(tile: &LightTile, lump_len: usize, offsets: Option<&[i32]>) -> Option<usize> {
    let start = match offsets {
        Some(offsets) => usize::try_from(*offsets.get(tile.face() as usize)?).ok()?,
        None => tile.offset() as usize,
    };
    let blocks = if tile.bumped() { BUMP_BLOCKS } else { 1 };
    let bytes = (tile.width() as usize)
        .checked_mul(tile.height() as usize)?
        .checked_mul(usize::from(tile.styles()))?
        .checked_mul(blocks * SAMPLE_BYTES)?;
    let end = start.checked_add(bytes)?;
    (tile.width() > 0 && tile.height() > 0 && tile.styles() > 0 && end <= lump_len).then_some(start)
}

/// Light offsets of every face in a `FacesHdr` lump (56-byte faces, offset at byte 20).
pub(crate) fn hdr_offsets(faces_hdr: &[u8]) -> Vec<i32> {
    let (faces, _) = faces_hdr.as_chunks::<FACE_BYTES>();
    faces
        .iter()
        .map(|face| {
            let at = FACE_LIGHT_OFFSET;
            i32::from_le_bytes([face[at], face[at + 1], face[at + 2], face[at + 3]])
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    // The inverse of `rgb9e5`, for checking.
    fn unpack(word: u32) -> [f32; 3] {
        let exp = (word >> 27) as i32 - 15 - 9;
        let scale = 2f32.powi(exp);
        [word & 511, (word >> 9) & 511, (word >> 18) & 511].map(|m| m as f32 * scale)
    }

    fn close(a: [f32; 3], b: [f32; 3]) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() <= 0.01 * b[i].abs().max(0.01))
    }

    #[test]
    fn rgbexp_uses_a_signed_exponent() {
        assert!(close(rgbexp_to_linear([255, 0, 0, 0]), [1., 0., 0.]));
        assert!(close(rgbexp_to_linear([255, 255, 255, 1]), [2., 2., 2.]));
        assert!(close(
            rgbexp_to_linear([128, 64, 0, 0xFF]),
            [128. / 510., 64. / 510., 0.]
        ));
    }

    #[test]
    fn rgb9e5_round_trips_within_a_percent() {
        for rgb in [
            [1., 1., 1.],
            [0.25, 0.5, 2.0],
            [0., 0., 0.],
            [12.0, 3.0, 3.5],
        ] {
            assert!(
                close(unpack(rgb9e5(rgb)), rgb),
                "{rgb:?} -> {:?}",
                unpack(rgb9e5(rgb))
            );
        }
        assert!(close(unpack(rgb9e5([1e9, 0., 0.])), [65408., 0., 0.]));
    }

    fn tile(offset: u32, bumped: bool) -> LightTile {
        LightTile::for_test(4, 4, 2, 2, 0, offset, 1, bumped)
    }

    // Four samples of distinct red, exponent 0.
    fn lump(len: usize) -> Vec<u8> {
        (0..len)
            .flat_map(|i| [((i as u32 + 1) * 30) as u8, 0, 0, 0])
            .collect()
    }

    #[test]
    fn a_tile_takes_its_samples_and_repeats_its_edges_into_the_border() {
        let layout = LightmapLayout::for_test(16, vec![tile(0, false)]);
        let atlas = fill(&layout, &lump(4), None);
        assert_eq!(atlas.len(), 256);
        let at = |x: usize, y: usize| unpack(atlas[y * 16 + x])[0];
        assert!((at(4, 4) - 30. / 255.).abs() < 0.01);
        assert!((at(5, 5) - 120. / 255.).abs() < 0.01);
        assert!((at(3, 4) - at(4, 4)).abs() < 1e-6, "left border");
        assert!((at(6, 5) - at(5, 5)).abs() < 1e-6, "right border");
        assert!(
            (at(0, 0) - 0.5).abs() < 0.01,
            "untouched texels are neutral"
        );
    }

    #[test]
    fn a_block_past_the_lump_stays_neutral() {
        let layout = LightmapLayout::for_test(16, vec![tile(8, false)]);
        let atlas = fill(&layout, &lump(4), None);
        assert!((unpack(atlas[4 * 16 + 4])[0] - 0.5).abs() < 0.01);
        // A bumped tile needs four blocks: 64 bytes at offset 0, but the lump holds 16.
        let bumped = LightmapLayout::for_test(16, vec![tile(0, true)]);
        let atlas = fill(&bumped, &lump(4), None);
        assert!((unpack(atlas[4 * 16 + 4])[0] - 0.5).abs() < 0.01);
    }

    #[test]
    fn hdr_offsets_come_from_the_faces_hdr_lump() {
        let mut faces = vec![0u8; 112];
        faces[20..24].copy_from_slice(&16i32.to_le_bytes());
        faces[56 + 20..56 + 24].copy_from_slice(&(-1i32).to_le_bytes());
        assert_eq!(hdr_offsets(&faces), [16, -1]);
        let layout = LightmapLayout::for_test(16, vec![tile(0, false)]);
        let atlas = fill(&layout, &lump(8), Some(&[16]));
        // Offset 16 skips the first four samples, so the first luxel is sample 5: 150 / 255.
        assert!((unpack(atlas[4 * 16 + 4])[0] - 150. / 255.).abs() < 0.01);
    }
}
