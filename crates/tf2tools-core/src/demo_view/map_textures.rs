//! The map's textures as the demo viewer uploads them: a capped mip chain per material, kept
//! block compressed where the GPU can sample it directly.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use super::lightmap::{fill, hdr_offsets};
use super::lumps::{
    LUMP_FACES_HDR, LUMP_LIGHTING, LUMP_LIGHTING_HDR, LUMP_PAKFILE, MAX_LUMP_BYTES, lump_len,
    read_lump,
};
use super::materials::{MaterialFs, Surface, resolve};
use super::mesh::{MAX_MAP_BYTES, MapMesh};
use crate::error::MapTexturesError;
use crate::texture::{VtfInfo, vtf_info, vtf_mips};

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

/// One texture: `mips[0]` is `width` x `height`, and each next level halves the sides, down to
/// the smallest level the file stores (not always 1x1).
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

    /// The same limits with another side cap; values below 1 become 1. A cap below 128 is
    /// also the floor the budget steps down to.
    pub fn with_max_side(self, max_side: u32) -> Self {
        Self {
            max_side: max_side.max(1),
            ..self
        }
    }

    /// The side cap. A texture whose smallest stored level is larger keeps that level.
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
    two_sided: bool,
}

impl MaterialLook {
    /// For the app's tests and fakes; the look is one-sided.
    pub fn new(texture: Option<u32>, surface: Surface) -> Self {
        Self {
            texture,
            surface,
            two_sided: false,
        }
    }

    /// The same look, drawn on both faces when `two_sided`.
    pub fn with_two_sided(self, two_sided: bool) -> Self {
        Self { two_sided, ..self }
    }

    /// Whether both faces are drawn (a model material's `$nocull`); map looks are one-sided.
    pub fn two_sided(&self) -> bool {
        self.two_sided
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

// The most materials one map may resolve; the rest draw untextured and count as misses.
const MAX_MATERIALS: usize = 4096;
// The most source texture bytes held between the budget pass and extraction; past it a
// texture is read again, so hostile pakfiles cannot grow the load without bound.
pub(crate) const MAX_RETAINED_SOURCE_BYTES: u64 = 256 * 1024 * 1024;

// Source bytes kept from the first pass, at most `cap` in total.
pub(crate) struct Retained {
    held: u64,
    cap: u64,
}

impl Retained {
    pub(crate) fn new(cap: u64) -> Self {
        Self { held: 0, cap }
    }

    // `bytes` back when they fit under the cap, else None so the caller reads them again.
    pub(crate) fn keep(&mut self, bytes: Vec<u8>) -> Option<Vec<u8>> {
        let held = self.held.checked_add(bytes.len() as u64)?;
        (held <= self.cap).then(|| {
            self.held = held;
            bytes
        })
    }
}

/// Loads every material of `mesh` from `map`'s pakfile and the install under `tf_dir`, fits
/// their textures to `limits` and fills the lightmap. Blocking. A missing or broken material,
/// texture or lighting lump degrades only that piece; fails with `MapUnreadable` when `map`
/// cannot be read or is no BSP, and with `Cancelled` when `cancel` is set between materials.
pub fn load_map_textures(
    tf_dir: &Path,
    map: &Path,
    mesh: &MapMesh,
    limits: TextureLimits,
    cancel: &AtomicBool,
) -> Result<MapTextures, MapTexturesError> {
    load_map_textures_capped(tf_dir, map, mesh, limits, cancel, MAX_RETAINED_SOURCE_BYTES)
}

/// [`load_map_textures`] holding at most `retain_bytes` of source textures between its passes,
/// so tests can force the re-read path.
#[doc(hidden)]
pub fn load_map_textures_capped(
    tf_dir: &Path,
    map: &Path,
    mesh: &MapMesh,
    limits: TextureLimits,
    cancel: &AtomicBool,
    retain_bytes: u64,
) -> Result<MapTextures, MapTexturesError> {
    let bsp = read_map(map)?;
    // The stored pakfile is bounded by the map's own cap; its entries keep their own cap.
    let pakfile = read_lump(&bsp, LUMP_PAKFILE, MAX_MAP_BYTES as usize).unwrap_or_default();
    let mut fs = MaterialFs::open(tf_dir, map, pakfile);
    let cancelled = || cancel.load(Ordering::Relaxed);

    // Each distinct source texture is read once by path, in first-use order so the budget's
    // ties fall to the texture used first; its bytes stay only while the retained total fits.
    let mut retained = Retained::new(retain_bytes);
    let mut sources: Vec<(String, Option<Vec<u8>>, VtfInfo)> = Vec::new();
    let mut by_path: HashMap<String, Option<usize>> = HashMap::new();
    let mut picks: Vec<(Option<usize>, Surface)> = Vec::new();
    let mut misses = 0;
    for (i, material) in mesh.materials().iter().enumerate() {
        if cancelled() {
            return Err(MapTexturesError::Cancelled);
        }
        let resolved = (i < MAX_MATERIALS)
            .then(|| resolve(&mut fs, material.name()))
            .flatten();
        let Some(resolved) = resolved else {
            misses += 1;
            picks.push((None, Surface::Opaque));
            continue;
        };
        let source = resolved.base_texture.map(|path| {
            *by_path.entry(path).or_insert_with_key(|path| {
                let bytes = fs.read(path)?;
                let info = vtf_info(&bytes).ok()?;
                sources.push((path.clone(), retained.keep(bytes), info));
                Some(sources.len() - 1)
            })
        });
        if source == Some(None) {
            misses += 1;
        }
        picks.push((source.flatten(), resolved.surface));
    }

    // Extract each kept source under its cap; a failed extraction misses every material using it.
    // A source past the retain cap is read again; a failed re-read is a miss like a bad VTF.
    let infos: Vec<VtfInfo> = sources.iter().map(|(_, _, info)| *info).collect();
    let mut textures = Vec::new();
    let mut slots: Vec<Result<Option<u32>, ()>> = Vec::with_capacity(sources.len());
    for ((path, bytes, _), cap) in sources.into_iter().zip(caps(&infos, limits)) {
        if cancelled() {
            return Err(MapTexturesError::Cancelled);
        }
        let Some(cap) = cap else {
            slots.push(Ok(None));
            continue;
        };
        let mips = bytes
            .or_else(|| fs.read(&path))
            .and_then(|bytes| vtf_mips(&bytes, cap, limits.compressed).ok());
        slots.push(match mips {
            Some(texture) => {
                textures.push(texture);
                Ok(Some(textures.len() as u32 - 1))
            }
            None => Err(()),
        });
    }
    let looks = picks
        .into_iter()
        .map(|(source, surface)| {
            let texture = match source.map(|s| slots[s]) {
                Some(Err(())) => {
                    misses += 1;
                    None
                }
                Some(Ok(slot)) => slot,
                None => None,
            };
            MaterialLook::new(texture, surface)
        })
        .collect();
    if cancelled() {
        return Err(MapTexturesError::Cancelled);
    }
    let lightmap = lightmap(&bsp, mesh);
    Ok(MapTextures::new(textures, looks, lightmap, misses))
}

// The whole map file, refused past the mesh's cap or when it is not a BSP.
pub(crate) fn read_map(map: &Path) -> Result<Vec<u8>, MapTexturesError> {
    let unreadable = |e: std::io::Error| MapTexturesError::MapUnreadable(e.to_string());
    if std::fs::metadata(map).map_err(unreadable)?.len() > MAX_MAP_BYTES {
        return Err(MapTexturesError::MapUnreadable(
            "the map is too large".into(),
        ));
    }
    let bsp = std::fs::read(map).map_err(unreadable)?;
    if !bsp.starts_with(b"VBSP") {
        return Err(MapTexturesError::MapUnreadable("not a BSP".into()));
    }
    Ok(bsp)
}

// The atlas from the LDR lighting lump, or for an HDR-only compile (an empty LDR lump) from
// the HDR one at the HDR faces' offsets. None without a layout or a readable lump.
fn lightmap(bsp: &[u8], mesh: &MapMesh) -> Option<Lightmap> {
    let layout = mesh.lightmap_layout()?;
    let texels = if lump_len(bsp, LUMP_LIGHTING)? > 0 {
        let lump = read_lump(bsp, LUMP_LIGHTING, MAX_LUMP_BYTES).ok()?;
        fill(layout, &lump, None)
    } else {
        let lump = read_lump(bsp, LUMP_LIGHTING_HDR, MAX_LUMP_BYTES).ok()?;
        let faces = read_lump(bsp, LUMP_FACES_HDR, MAX_LUMP_BYTES).ok()?;
        if lump.is_empty() {
            return None;
        }
        fill(layout, &lump, Some(&hdr_offsets(&faces)))
    };
    Some(Lightmap::new(layout.side(), texels))
}

/// The side cap per texture that fits the budget, `None` for a texture dropped past the floor
/// (128, or the side cap when that is lower).
pub(crate) fn caps(infos: &[VtfInfo], limits: TextureLimits) -> Vec<Option<u32>> {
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
    fn retained_source_bytes_never_pass_the_cap() {
        let mut retained = Retained::new(10);
        assert_eq!(retained.keep(vec![0; 6]), Some(vec![0; 6]), "fits");
        assert_eq!(retained.keep(vec![0; 6]), None, "would pass the cap");
        assert_eq!(
            retained.keep(vec![0; 4]),
            Some(vec![0; 4]),
            "fills it exactly"
        );
        assert_eq!(retained.held, 10, "the total held");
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

    #[test]
    fn a_max_side_below_the_floor_is_its_own_floor() {
        let limits = TextureLimits::new(true).with_max_side(8);
        assert_eq!(limits.max_side(), 8);
        assert_eq!(caps(&[info(16)], limits), [Some(8)]);
        assert_eq!(caps(&[info(16)], limits.with_budget(1)), [None]);
        assert_eq!(TextureLimits::new(true).with_max_side(0).max_side(), 1);
    }

    #[test]
    fn looks_are_one_sided_unless_set() {
        let look = MaterialLook::new(Some(0), Surface::Opaque);
        assert!(!look.two_sided());
        assert!(look.with_two_sided(true).two_sided());
    }
}
