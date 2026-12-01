//! The map's textures as the demo viewer uploads them: a capped mip chain per material, kept
//! block compressed where the GPU can sample it directly.

use super::materials::Surface;
use crate::texture::VtfInfo;

/// How a texture's texels are stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum TexelFormat {
    /// BC1 (DXT1) blocks, 8 bytes per 4x4 block.
    Bc1,
    /// BC2 (DXT3) blocks, 16 bytes per 4x4 block.
    Bc2,
    /// BC3 (DXT5) blocks, 16 bytes per 4x4 block.
    Bc3,
    /// Four bytes per pixel in R, G, B, A order, sRGB colour.
    Rgba8Srgb,
}

/// One texture: `mips[0]` is `width` x `height`, each next level halves the sides down to 1.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct MapTexture {
    width: u32,
    height: u32,
    format: TexelFormat,
    mips: Vec<Vec<u8>>,
}

impl MapTexture {
    /// For the app's tests and fakes: `mips` from the largest level down, each in `format`.
    pub fn new(width: u32, height: u32, format: TexelFormat, mips: Vec<Vec<u8>>) -> Self {
        Self {
            width,
            height,
            format,
            mips,
        }
    }

    /// Width of the largest level in pixels.
    pub fn width(&self) -> u32 {
        self.width
    }

    /// Height of the largest level in pixels.
    pub fn height(&self) -> u32 {
        self.height
    }

    /// How the texels are stored.
    pub fn format(&self) -> TexelFormat {
        self.format
    }

    /// The levels, largest first.
    pub fn mips(&self) -> &[Vec<u8>] {
        &self.mips
    }

    /// The summed length of every level.
    pub fn bytes(&self) -> u64 {
        self.mips.iter().map(|m| m.len() as u64).sum()
    }
}

/// The limits a texture load works within: the largest side kept, the byte budget for every
/// texture together, and whether BC blocks may stay compressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct TextureLimits {
    max_side: u32,
    budget_bytes: u64,
    compressed: bool,
}

impl TextureLimits {
    /// A 1024 side cap and a 64 MiB budget; `compressed` says the GPU samples BC blocks.
    pub fn new(compressed: bool) -> Self {
        Self {
            max_side: 1024,
            budget_bytes: 64 * 1024 * 1024,
            compressed,
        }
    }

    /// The same limits with another byte budget.
    pub fn with_budget(self, budget_bytes: u64) -> Self {
        Self {
            budget_bytes,
            ..self
        }
    }

    /// The largest side a texture keeps.
    pub fn max_side(&self) -> u32 {
        self.max_side
    }

    /// The byte budget for every texture together.
    pub fn budget_bytes(&self) -> u64 {
        self.budget_bytes
    }

    /// Whether BC blocks stay compressed.
    pub fn compressed(&self) -> bool {
        self.compressed
    }
}

/// How one map material is drawn: its texture's index in `MapTextures::textures`, if any,
/// and its surface kind.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct MaterialLook {
    texture: Option<u32>,
    surface: Surface,
}

impl MaterialLook {
    /// For the app's tests and fakes.
    pub fn new(texture: Option<u32>, surface: Surface) -> Self {
        Self { texture, surface }
    }

    /// The texture's index in `MapTextures::textures`, or `None` when it was missed or dropped.
    pub fn texture(&self) -> Option<u32> {
        self.texture
    }

    /// How the surface is drawn.
    pub fn surface(&self) -> Surface {
        self.surface
    }
}

/// The filled lightmap atlas: `side` x `side` texels, row by row, each packed RGB9E5
/// (9-bit red, green, blue from the low bits, a 5-bit shared exponent on top).
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Lightmap {
    side: u32,
    texels: Vec<u32>,
}

impl Lightmap {
    /// For the app's tests and fakes.
    pub fn new(side: u32, texels: Vec<u32>) -> Self {
        Self { side, texels }
    }

    /// The atlas side in texels.
    pub fn side(&self) -> u32 {
        self.side
    }

    /// The packed texels, row by row.
    pub fn texels(&self) -> &[u32] {
        &self.texels
    }
}

/// A map's loaded textures, one look per mesh material and the filled lightmap.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct MapTextures {
    textures: Vec<MapTexture>,
    looks: Vec<MaterialLook>,
    lightmap: Option<Lightmap>,
    misses: usize,
}

impl MapTextures {
    /// For the app's tests and fakes.
    pub fn new(
        textures: Vec<MapTexture>,
        looks: Vec<MaterialLook>,
        lightmap: Option<Lightmap>,
        misses: usize,
    ) -> Self {
        Self {
            textures,
            looks,
            lightmap,
            misses,
        }
    }

    /// The loaded textures, which `MaterialLook::texture` indexes.
    pub fn textures(&self) -> &[MapTexture] {
        &self.textures
    }

    /// One look per material, indexed like `MapMesh::materials`.
    pub fn looks(&self) -> &[MaterialLook] {
        &self.looks
    }

    /// The filled lightmap, or `None` when the map has no lighting.
    pub fn lightmap(&self) -> Option<&Lightmap> {
        self.lightmap.as_ref()
    }

    /// How many materials or textures could not be found or read.
    pub fn misses(&self) -> usize {
        self.misses
    }

    /// The summed bytes of every texture.
    pub fn texture_bytes(&self) -> u64 {
        self.textures.iter().map(MapTexture::bytes).sum()
    }
}

/// The side cap per texture that fits the budget, `None` for a texture dropped past the floor.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the map texture loader is the first caller")
)]
fn caps(infos: &[VtfInfo], limits: TextureLimits) -> Vec<Option<u32>> {
    // Try one shared cap from the top down to the floor and keep the first that fits.
    let floor = CAP_FLOOR.min(limits.max_side).max(1);
    let mut cap = limits.max_side.max(1);
    loop {
        let sizes: Vec<u64> = infos.iter().map(|i| chain_bytes(i, cap, limits)).collect();
        if sizes.iter().sum::<u64>() <= limits.budget_bytes {
            return vec![Some(cap); infos.len()];
        }
        if cap <= floor {
            return drop_largest(&sizes, cap, limits.budget_bytes);
        }
        cap = (cap / 2).max(floor);
    }
}

// The lowest shared cap; past it whole textures are dropped instead.
const CAP_FLOOR: u32 = 128;

// At the floor, drop the largest chains first (ties by first use) until the rest fit.
fn drop_largest(sizes: &[u64], cap: u32, budget: u64) -> Vec<Option<u32>> {
    let mut order: Vec<usize> = (0..sizes.len()).collect();
    order.sort_by(|&a, &b| sizes[b].cmp(&sizes[a]).then(a.cmp(&b)));
    let mut kept = vec![Some(cap); sizes.len()];
    let mut total: u64 = sizes.iter().sum();
    for i in order {
        if total <= budget {
            break;
        }
        kept[i] = None;
        total -= sizes[i];
    }
    kept
}

// A texture's bytes under `cap` as `vtf_mips` loads it: from the first stored level whose longer
// side fits (or the smallest stored one) down to the last, as BC blocks when the chosen level
// stays compressed, else 4 bytes a texel.
fn chain_bytes(info: &VtfInfo, cap: u32, limits: TextureLimits) -> u64 {
    let levels = info.mips.max(1);
    let side = |level: u32| {
        let shrink = |s: u32| s.checked_shr(level).unwrap_or(0).max(1);
        (shrink(info.width), shrink(info.height))
    };
    let first = (0..levels)
        .find(|&level| {
            let (w, h) = side(level);
            w.max(h) <= cap
        })
        .unwrap_or(levels - 1);
    let (w, h) = side(first);
    let block_bytes = match info.block {
        Some(TexelFormat::Bc1) => Some(8),
        Some(TexelFormat::Bc2 | TexelFormat::Bc3) => Some(16),
        _ => None,
    }
    .filter(|_| limits.compressed && w.is_multiple_of(4) && h.is_multiple_of(4));
    (first..levels)
        .map(|level| {
            let (w, h) = side(level);
            match block_bytes {
                Some(bytes) => u64::from(w.div_ceil(4)) * u64::from(h.div_ceil(4)) * bytes,
                None => u64::from(w) * u64::from(h) * 4,
            }
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    // A square BC3 texture with its full mip chain down to 1x1.
    fn info(side: u32) -> VtfInfo {
        VtfInfo {
            width: side,
            height: side,
            block: Some(TexelFormat::Bc3),
            mips: side.max(1).ilog2() + 1,
        }
    }

    #[test]
    fn a_texture_without_mips_is_charged_at_the_level_it_stores() {
        // RGBA8, one stored 2048 level: 16 MiB at any cap, so six overrun 64 MiB and the
        // first two drop.
        let nomip = VtfInfo {
            mips: 1,
            ..info(2048)
        };
        let limits = TextureLimits::new(false);
        assert_eq!(chain_bytes(&nomip, 1024, limits), 2048 * 2048 * 4);
        assert_eq!(
            caps(&[nomip; 6], limits),
            [None, None, Some(128), Some(128), Some(128), Some(128)]
        );
    }

    #[test]
    fn everything_keeps_the_top_cap_when_it_fits() {
        let caps = caps(&[info(1024), info(512)], TextureLimits::new(true));
        assert_eq!(caps, [Some(1024), Some(1024)]);
    }

    #[test]
    fn the_cap_halves_until_the_total_fits() {
        // RGBA8: a 1024 chain is about 5.3 MiB, a 512 chain 1.3 MiB.
        let limits = TextureLimits::new(false).with_budget(3 * 1024 * 1024);
        assert_eq!(
            caps(&[info(1024), info(1024)], limits),
            [Some(512), Some(512)]
        );
    }

    #[test]
    fn past_the_floor_the_largest_textures_drop_first() {
        // At 128 each RGBA8 chain is about 87 KiB; a 100 KiB budget keeps one.
        let limits = TextureLimits::new(false).with_budget(100 * 1024);
        assert_eq!(
            caps(&[info(64), info(1024), info(1024)], limits),
            [Some(128), None, None]
        );
    }
}
