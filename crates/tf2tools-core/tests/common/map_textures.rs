//! Hand-built textures for the demo map texture tests.

/// A VTF 7.2 DXT1 texture of `width` x `height` with `mips` levels, no low-res image; each
/// level is one solid colour from `colours` (RGB565), level 0 first.
pub fn dxt1_vtf(width: u16, height: u16, colours: &[u16]) -> Vec<u8> {
    let mut out = b"VTF\0".to_vec();
    for v in [7u32, 2, 80] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&width.to_le_bytes());
    out.extend_from_slice(&height.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // flags
    out.extend_from_slice(&1u16.to_le_bytes()); // frames
    out.extend_from_slice(&0u16.to_le_bytes()); // first frame
    out.extend_from_slice(&[0; 4]);
    for _ in 0..3 {
        out.extend_from_slice(&0f32.to_le_bytes());
    }
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&1f32.to_le_bytes());
    out.extend_from_slice(&13i32.to_le_bytes()); // DXT1
    out.push(colours.len() as u8);
    out.extend_from_slice(&(-1i32).to_le_bytes()); // no low-res image
    out.extend_from_slice(&[0, 0]);
    out.extend_from_slice(&1u16.to_le_bytes()); // depth
    out.resize(80, 0);
    // Mips are stored smallest first; each 4x4 block is colour0 with all indices 0.
    for level in (0..colours.len()).rev() {
        let w = (u32::from(width) >> level).max(1);
        let h = (u32::from(height) >> level).max(1);
        let blocks = w.div_ceil(4) * h.div_ceil(4);
        for _ in 0..blocks {
            out.extend_from_slice(&colours[level].to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes());
        }
    }
    out
}

pub const RED_565: u16 = 0xF800;
pub const GREEN_565: u16 = 0x07E0;
pub const BLUE_565: u16 = 0x001F;

/// `data` as a Valve LZMA lump: `LZMA`, the decoded and compressed sizes, then the raw stream
/// with its 5 property bytes.
pub fn valve_lzma(data: &[u8]) -> Vec<u8> {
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
