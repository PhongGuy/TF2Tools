//! The map's textures as the demo viewer uploads them: a capped mip chain per material, kept
//! block compressed where the GPU can sample it directly.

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
