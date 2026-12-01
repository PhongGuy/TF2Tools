//! VTF textures: decoding a crosshair to RGBA pixels and building a crosshair VTF
//! from a PNG or from raw pixels. Calls into the vtf crate run under
//! `panic_mark::catching`, since it panics on truncated input.

use std::fs::File;
use std::io::{Cursor, ErrorKind, Read as _};
use std::path::Path;

use image::{DynamicImage, ImageDecoder as _, ImageFormat, ImageReader, imageops};

use crate::demo_view::{MapTexture, TexelFormat};
use crate::error::{PngReadError, PngWriteError, VtfError};
use crate::panic_mark::catching;

/// TF2 crosshairs are 64x64; PNGs are fitted onto a canvas of this size.
const CANVAS: u32 = 64;

/// A VTF 7.2 header is 80 bytes, padding included.
const VTF_HEADER_SIZE: usize = 80;

/// Point sample, clamp S and T, no mipmaps, no LOD, eight-bit alpha (0x230D).
const CROSSHAIR_FLAGS: u32 = 0x0000_230D;

/// HUD picture VTF flags: clamp S and T, no mip, no LOD, eight-bit alpha.
const HUD_TEXTURE_FLAGS: u32 = 0x0000_230C;

/// The largest side and area a HUD texture is written at.
const HUD_MAX_SIDE: u32 = 2048;
const HUD_MAX_AREA: u64 = 2048 * 1024;

/// The VTF image format number of BGRA8888.
const FORMAT_BGRA8888: i32 = 12;

/// The widest or tallest picture `read_png` accepts.
pub const PNG_MAX_SIDE: u32 = 4096;

/// The largest file `read_png` reads.
pub const PNG_MAX_FILE_BYTES: u64 = 32 * 1024 * 1024;

/// What `fit_to_maker` did to the picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum FitChange {
    /// A 32x32 or 64x64 picture, kept as it was.
    AsIs,
    /// Placed unscaled in the middle of a clear 64x64 canvas.
    Centred,
    /// Shrunk to fit 64x64 keeping its shape, then centred.
    ShrunkToFit,
}

/// A decoded image: `width * height` pixels, 4 bytes each in R, G, B, A order, rows top to bottom.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct RgbaImage {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

impl RgbaImage {
    /// Width in pixels.
    pub fn width(&self) -> u32 {
        self.width
    }

    /// Height in pixels.
    pub fn height(&self) -> u32 {
        self.height
    }

    /// The RGBA bytes, row by row from the top.
    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    /// The RGBA bytes to change in place, row by row from the top.
    pub fn pixels_mut(&mut self) -> &mut [u8] {
        &mut self.pixels
    }

    /// Takes the RGBA bytes, row by row from the top.
    pub fn into_pixels(self) -> Vec<u8> {
        self.pixels
    }

    /// Wraps RGBA bytes, row by row from the top. None when `pixels.len()` is not
    /// `width * height * 4` or either side is 0.
    pub fn from_pixels(width: u32, height: u32, pixels: Vec<u8>) -> Option<RgbaImage> {
        let expected = usize::try_from(width)
            .ok()?
            .checked_mul(usize::try_from(height).ok()?)?
            .checked_mul(4)?;
        (width > 0 && height > 0 && pixels.len() == expected).then_some(RgbaImage {
            width,
            height,
            pixels,
        })
    }
}

/// Encodes `image` as an uncompressed crosshair VTF: version 7.2, an 80-byte header, flags
/// 0x230D, BGRA8888, one mip, one frame, no low-res image. Errors with `VtfError::Encode`
/// when a side exceeds 65535.
pub fn rgba_to_vtf(image: &RgbaImage) -> Result<Vec<u8>, VtfError> {
    encode_bgra(image, CROSSHAIR_FLAGS)
}

/// Encodes `image` as a HUD texture: `rgba_to_vtf`'s layout with flags 0x230C, so a stretched
/// picture does not bleed at its edges. Errors as `rgba_to_vtf`.
pub fn hud_texture_vtf(image: &RgbaImage) -> Result<Vec<u8>, VtfError> {
    encode_bgra(image, HUD_TEXTURE_FLAGS)
}

fn encode_bgra(image: &RgbaImage, flags: u32) -> Result<Vec<u8>, VtfError> {
    let (Ok(width), Ok(height)) = (u16::try_from(image.width), u16::try_from(image.height)) else {
        return Err(VtfError::Encode {
            message: format!(
                "a {}x{} image is too large for a VTF",
                image.width, image.height
            ),
        });
    };
    // The header follows the VTF 7.2 layout field by field. Point sampling, clamping
    // and no mips keep a small crosshair crisp, and with no low-res image the texels start at 80.
    let mut out = Vec::with_capacity(VTF_HEADER_SIZE + image.pixels.len());
    out.extend_from_slice(b"VTF\0");
    out.extend_from_slice(&7u32.to_le_bytes());
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(VTF_HEADER_SIZE as u32).to_le_bytes());
    out.extend_from_slice(&width.to_le_bytes());
    out.extend_from_slice(&height.to_le_bytes());
    out.extend_from_slice(&flags.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // frames
    out.extend_from_slice(&0u16.to_le_bytes()); // first frame
    out.extend_from_slice(&[0; 4]);
    for _ in 0..3 {
        out.extend_from_slice(&0f32.to_le_bytes()); // reflectivity
    }
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&1f32.to_le_bytes()); // bump scale
    out.extend_from_slice(&FORMAT_BGRA8888.to_le_bytes());
    out.push(1); // mip levels
    out.extend_from_slice(&(-1i32).to_le_bytes()); // no low-res image
    out.extend_from_slice(&[0, 0]); // low-res width and height
    out.extend_from_slice(&1u16.to_le_bytes()); // depth
    out.resize(VTF_HEADER_SIZE, 0);
    out.extend(
        image
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|&[r, g, b, a]| [b, g, r, a]),
    );
    Ok(out)
}

/// Decodes frame 0 of the full-resolution image of a VTF.
///
/// Fails with `UnsupportedFormat` for pixel formats the decoder lacks and with
/// `Malformed` for anything that does not parse, including truncated files.
pub fn decode_vtf(bytes: &[u8]) -> Result<RgbaImage, VtfError> {
    match catching(|| decode_unguarded(bytes)) {
        Ok(result) => result.map_err(vtf_error),
        Err(_) => Err(parser_panicked()),
    }
}

/// A vtf error as ours: an unknown pixel format is unsupported, every other failure malformed.
#[allow(clippy::wildcard_enum_match_arm)]
fn vtf_error(e: vtf::Error) -> VtfError {
    match e {
        vtf::Error::UnsupportedImageFormat(format) => VtfError::UnsupportedFormat {
            format: format.to_string(),
        },
        e => VtfError::Malformed {
            message: e.to_string(),
        },
    }
}

fn parser_panicked() -> VtfError {
    VtfError::Malformed {
        message: "the VTF parser panicked".into(),
    }
}

fn decode_unguarded(bytes: &[u8]) -> Result<RgbaImage, vtf::Error> {
    decode_image(&vtf::from_bytes(bytes)?.highres_image)
}

/// Frame 0 of one image of a VTF as RGBA pixels.
// vtf has dozens of image formats; every one but these four goes to its own decoder.
#[allow(clippy::wildcard_enum_match_arm)]
fn decode_image(image: &vtf::image::VTFImage<'_>) -> Result<RgbaImage, vtf::Error> {
    let (width, height) = (u32::from(image.width), u32::from(image.height));
    // The vtf crate sizes ABGR8888, I8, IA88 and A8 frames but does not decode them, so
    // expand the raw frame here: luminance becomes grey, a bare alpha channel is black.
    use vtf::image::ImageFormat as F;
    let pixels = match image.format {
        F::Abgr8888 => image
            .get_frame(0)?
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|&[a, b, g, r]| [r, g, b, a])
            .collect(),
        F::I8 => image
            .get_frame(0)?
            .iter()
            .flat_map(|&i| [i, i, i, 255])
            .collect(),
        F::Ia88 => image
            .get_frame(0)?
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|&[i, a]| [i, i, i, a])
            .collect(),
        F::A8 => image
            .get_frame(0)?
            .iter()
            .flat_map(|&a| [0, 0, 0, a])
            .collect(),
        _ => image.decode(0)?.to_rgba8().into_raw(),
    };
    Ok(RgbaImage {
        width,
        height,
        pixels,
    })
}

/// The width and height in a VTF header, read without parsing the rest; `None` when the
/// bytes are too short or do not start with `VTF\0`.
pub(crate) fn vtf_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let side = |at: usize| {
        Some(u32::from(u16::from_le_bytes(
            bytes.get(at..at + 2)?.try_into().ok()?,
        )))
    };
    bytes.starts_with(b"VTF\0").then_some(())?;
    Some((side(16)?, side(18)?))
}

/// A crosshair VTF as the game should load it. Every weapon script samples a 64x64 rect, so
/// a smaller texture whose sides both divide 64 is scaled up by nearest neighbour and encoded
/// as `rgba_to_vtf` does; anything else, or a file that does not decode, comes back unchanged.
pub(crate) fn crosshair_for_game(bytes: Vec<u8>) -> Vec<u8> {
    let fits = |side: u32| side > 0 && side < CANVAS && CANVAS.is_multiple_of(side);
    match vtf_size(&bytes) {
        Some((w, h)) if fits(w) && fits(h) => {}
        _ => return bytes,
    }
    let Ok(small) = decode_vtf(&bytes) else {
        return bytes;
    };
    // Each target pixel reads the source pixel it falls in, so a 32x32 dot becomes a 2x2 block.
    let (fx, fy) = (CANVAS / small.width, CANVAS / small.height);
    let pixels = (0..CANVAS)
        .flat_map(|y| (0..CANVAS).map(move |x| (x / fx, y / fy)))
        .flat_map(|(x, y)| {
            let at = ((y * small.width + x) * 4) as usize;
            small.pixels[at..at + 4].to_vec()
        })
        .collect();
    let big = RgbaImage {
        width: CANVAS,
        height: CANVAS,
        pixels,
    };
    rgba_to_vtf(&big).unwrap_or(bytes)
}

/// Converts a PNG to an RGBA8888 crosshair VTF. The image is scaled with Lanczos3
/// to fit 64x64 keeping its aspect ratio and centred on a transparent canvas.
///
/// Fails with `InvalidPng` when the input is not a PNG and `Encode` when the VTF
/// cannot be written.
pub fn png_to_vtf(png: &[u8]) -> Result<Vec<u8>, VtfError> {
    let source = image::load_from_memory_with_format(png, ImageFormat::Png).map_err(|e| {
        VtfError::InvalidPng {
            message: e.to_string(),
        }
    })?;
    let canvas = fit_to_canvas(source.to_rgba8());
    match catching(|| {
        vtf::create(
            DynamicImage::ImageRgba8(canvas),
            vtf::image::ImageFormat::Rgba8888,
        )
    }) {
        Ok(Ok(bytes)) => Ok(bytes),
        Ok(Err(e)) => Err(VtfError::Encode {
            message: e.to_string(),
        }),
        Err(_) => Err(VtfError::Encode {
            message: "the VTF encoder panicked".into(),
        }),
    }
}

/// Reads a PNG file into straight RGBA pixels.
///
/// Fails with `FileTooLarge` over `PNG_MAX_FILE_BYTES` before reading, `TooLarge` when a side
/// is over `PNG_MAX_SIDE` (checked from the header alone), `Invalid` when it does not decode
/// as a PNG and `Io` when the file cannot be read or is not a regular file (kind
/// `InvalidInput`).
pub fn read_png(path: &Path) -> Result<RgbaImage, PngReadError> {
    read_image(path, Accept::Png)
}

/// Reads a PNG or JPEG file (format guessed from its bytes) into straight RGBA pixels, turned
/// upright by its EXIF orientation. Same limits and errors as `read_png`; any other format is
/// `Invalid`.
pub fn read_picture(path: &Path) -> Result<RgbaImage, PngReadError> {
    read_image(path, Accept::Picture)
}

/// Which formats a file read accepts.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Accept {
    /// PNG only, as stored.
    Png,
    /// PNG or JPEG, upright.
    Picture,
}

fn read_image(path: &Path, accept: Accept) -> Result<RgbaImage, PngReadError> {
    let io = |source| PngReadError::Io {
        path: path.to_path_buf(),
        source,
    };
    let not_a_file = || {
        io(std::io::Error::new(
            ErrorKind::InvalidInput,
            "not a regular file",
        ))
    };
    // Refused before opening, since opening a pipe blocks; then checked again on the handle,
    // and read through a cap so a file that grows after the check is still refused.
    if !std::fs::metadata(path).map_err(io)?.is_file() {
        return Err(not_a_file());
    }
    let file = File::open(path).map_err(io)?;
    let meta = file.metadata().map_err(io)?;
    if !meta.is_file() {
        return Err(not_a_file());
    }
    let bytes = meta.len();
    if bytes > PNG_MAX_FILE_BYTES {
        return Err(PngReadError::FileTooLarge { bytes });
    }
    let mut data = Vec::new();
    file.take(PNG_MAX_FILE_BYTES + 1)
        .read_to_end(&mut data)
        .map_err(io)?;
    let read = data.len() as u64;
    if read > PNG_MAX_FILE_BYTES {
        return Err(PngReadError::FileTooLarge { bytes: read });
    }
    let invalid = |e: image::ImageError| PngReadError::Invalid {
        message: e.to_string(),
    };
    let reader = match accept {
        Accept::Png => ImageReader::with_format(Cursor::new(&data), ImageFormat::Png),
        Accept::Picture => {
            let guessed = ImageReader::new(Cursor::new(&data))
                .with_guessed_format()
                .map_err(|e| invalid(e.into()))?;
            match guessed.format() {
                Some(ImageFormat::Png | ImageFormat::Jpeg) => guessed,
                _ => {
                    return Err(PngReadError::Invalid {
                        message: "not a PNG or JPEG picture".into(),
                    });
                }
            }
        }
    };
    // Check the sides from the header first, so a huge picture is never decoded; the
    // orientation turns the picture only after the limit holds on the stored sides.
    let mut decoder = reader.into_decoder().map_err(invalid)?;
    let (width, height) = decoder.dimensions();
    if width > PNG_MAX_SIDE || height > PNG_MAX_SIDE {
        return Err(PngReadError::TooLarge { width, height });
    }
    let orientation = match accept {
        Accept::Png => None,
        Accept::Picture => Some(decoder.orientation().map_err(invalid)?),
    };
    let mut decoded = DynamicImage::from_decoder(decoder).map_err(invalid)?;
    if let Some(orientation) = orientation {
        decoded.apply_orientation(orientation);
    }
    let rgba = decoded.to_rgba8();
    let (width, height) = rgba.dimensions();
    RgbaImage::from_pixels(width, height, rgba.into_raw()).ok_or_else(|| PngReadError::Invalid {
        message: "the decoded picture is empty".into(),
    })
}

/// Writes `image` to `path` as a straight-RGBA PNG.
///
/// Fails with `Encode` when the encoder rejects it and `Io` when the file cannot be written.
pub fn write_png(path: &Path, image: &RgbaImage) -> Result<(), PngWriteError> {
    let buffer = image::RgbaImage::from_raw(image.width, image.height, image.pixels.clone())
        .ok_or_else(|| PngWriteError::Encode {
            message: "the pixel buffer does not match the size".into(),
        })?;
    let mut out = Cursor::new(Vec::new());
    buffer
        .write_to(&mut out, ImageFormat::Png)
        .map_err(|e| PngWriteError::Encode {
            message: e.to_string(),
        })?;
    std::fs::write(path, out.into_inner()).map_err(|source| PngWriteError::Io {
        path: path.to_path_buf(),
        source,
    })
}

/// Fits any picture to the maker: 32x32 and 64x64 as is; else onto a clear 64x64, unscaled
/// and centred when both sides fit, else shrunk with Lanczos3 keeping its shape and centred.
pub fn fit_to_maker(image: RgbaImage) -> (RgbaImage, FitChange) {
    let (w, h) = (image.width, image.height);
    if w == h && (w == 32 || w == CANVAS) {
        return (image, FitChange::AsIs);
    }
    // `RgbaImage` always holds width * height * 4 bytes, so the copy fills the buffer exactly.
    let mut source = image::RgbaImage::new(w, h);
    source.copy_from_slice(&image.pixels);
    let (canvas, change) = if w <= CANVAS && h <= CANVAS {
        // `replace` copies exactly; `overlay` would blend and alter see-through texels.
        let mut canvas = image::RgbaImage::new(CANVAS, CANVAS);
        let (x, y) = ((CANVAS - w) / 2, (CANVAS - h) / 2);
        imageops::replace(&mut canvas, &source, i64::from(x), i64::from(y));
        (canvas, FitChange::Centred)
    } else {
        (fit_to_canvas(source), FitChange::ShrunkToFit)
    };
    let fitted = RgbaImage {
        width: CANVAS,
        height: CANVAS,
        pixels: canvas.into_raw(),
    };
    (fitted, change)
}

/// Scales the image to fit the canvas without stretching (never `resize_exact`)
/// and centres it on transparency; an exact 64x64 image is kept as is.
fn fit_to_canvas(rgba: image::RgbaImage) -> image::RgbaImage {
    let (w, h) = rgba.dimensions();
    if (w, h) == (CANVAS, CANVAS) {
        return rgba;
    }
    let scale = f64::min(
        f64::from(CANVAS) / f64::from(w),
        f64::from(CANVAS) / f64::from(h),
    );
    // Both sides are at most 64 after scaling, so the casts cannot overflow.
    let fit = |side: u32| ((f64::from(side) * scale) as u32).clamp(1, CANVAS);
    let (new_w, new_h) = (fit(w), fit(h));
    let resized = imageops::resize(&rgba, new_w, new_h, imageops::FilterType::Lanczos3);
    let mut canvas = image::RgbaImage::new(CANVAS, CANVAS);
    imageops::overlay(
        &mut canvas,
        &resized,
        i64::from((CANVAS - new_w) / 2),
        i64::from((CANVAS - new_h) / 2),
    );
    canvas
}

/// Sizes a picture as a HUD texture: like `like` when given, else like the picture; each side
/// goes to the nearest power of two (a tie rounds up, at most 2048), then the longer side (both
/// when equal) halves while the area is over 2048 x 1024. Stretched with Catmull-Rom.
pub fn fit_hud_texture(image: &RgbaImage, like: Option<(u32, u32)>) -> RgbaImage {
    let (w, h) = like.unwrap_or((image.width, image.height));
    let (mut w, mut h) = (nearest_power_of_two(w), nearest_power_of_two(h));
    while u64::from(w) * u64::from(h) > HUD_MAX_AREA {
        match w.cmp(&h) {
            std::cmp::Ordering::Greater => w /= 2,
            std::cmp::Ordering::Less => h /= 2,
            std::cmp::Ordering::Equal => (w, h) = (w / 2, h / 2),
        }
    }
    stretch(&as_buffer(image), w, h)
}

/// Centre crops of `image` covering a 4:3 and a 16:9 frame, stretched to the menu background
/// textures: (1024x1024, 2048x1024).
pub fn menu_textures(image: &RgbaImage) -> (RgbaImage, RgbaImage) {
    let source = as_buffer(image);
    let crop = |aspect_w: u64, aspect_h: u64, out_w: u32, out_h: u32| {
        let (w, h) = (u64::from(image.width), u64::from(image.height));
        // Keep the full height when the picture is wider than the frame, else the full width.
        let (cw, ch) = if w * aspect_h > h * aspect_w {
            ((h * aspect_w / aspect_h).max(1), h)
        } else {
            (w, (w * aspect_h / aspect_w).max(1))
        };
        // Both crop sides are at most the picture's own, so they fit in u32.
        let (cw, ch) = (cw as u32, ch as u32);
        let (x, y) = ((image.width - cw) / 2, (image.height - ch) / 2);
        let cropped = imageops::crop_imm(&source, x, y, cw, ch).to_image();
        stretch(&cropped, out_w, out_h)
    };
    (crop(4, 3, 1024, 1024), crop(16, 9, 2048, 1024))
}

/// The power of two nearest `side` (a tie rounds up), between 1 and 2048.
fn nearest_power_of_two(side: u32) -> u32 {
    let side = side.clamp(1, HUD_MAX_SIDE);
    let below = 1 << side.ilog2();
    if side == below {
        return below;
    }
    let above = below * 2;
    if side - below < above - side {
        below
    } else {
        above
    }
}

/// `image` stretched to `w` x `h` and encoded as an opaque JPEG; `None` when encoding fails.
pub(crate) fn thumbnail_jpeg(image: &RgbaImage, w: u32, h: u32) -> Option<Vec<u8>> {
    // Triangle is plenty for a large shrink and much cheaper than CatmullRom on a 2048 px source.
    let small = imageops::resize(&as_buffer(image), w, h, imageops::FilterType::Triangle);
    let rgb = DynamicImage::ImageRgba8(small).to_rgb8();
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85)
        .encode_image(&rgb)
        .ok()?;
    Some(out)
}

pub(crate) fn as_buffer(image: &RgbaImage) -> image::RgbaImage {
    // `RgbaImage` always holds width * height * 4 bytes, so the copy fills the buffer exactly.
    let mut buffer = image::RgbaImage::new(image.width, image.height);
    buffer.copy_from_slice(&image.pixels);
    buffer
}

pub(crate) fn stretch(source: &image::RgbaImage, w: u32, h: u32) -> RgbaImage {
    let resized = imageops::resize(source, w, h, imageops::FilterType::CatmullRom);
    RgbaImage {
        width: w,
        height: h,
        pixels: resized.into_raw(),
    }
}

/// The largest side a map texture may declare.
const MAP_TEXTURE_MAX_SIDE: u32 = 4096;

/// The VTF flag of an environment map, which stores six cube faces per frame.
const VTF_ENVMAP: u32 = 0x4000;

/// The VTF's header facts the budget needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the map texture loader is the first caller")
)]
pub(crate) struct VtfInfo {
    pub(crate) width: u32,
    pub(crate) height: u32,
    /// The BC format the texture's blocks are in, `None` for formats that decode to RGBA8.
    pub(crate) block: Option<TexelFormat>,
    /// How many mip levels the file stores, largest first; at least 1.
    pub(crate) mips: u32,
}

/// The size and storage of a map texture, read from its header alone. Fails with `Malformed`
/// for the headers `vtf_mips` refuses.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the map texture loader is the first caller")
)]
pub(crate) fn vtf_info(bytes: &[u8]) -> Result<VtfInfo, VtfError> {
    let header = catching(|| map_header(bytes)).map_err(|_| parser_panicked())??;
    Ok(VtfInfo {
        width: u32::from(header.width),
        height: u32::from(header.height),
        block: block_format(header.highres_image_format).map(|(format, _)| format),
        mips: u32::from(header.mipmap_count),
    })
}

/// Frame 0 from the first mip whose longer side is at most `max_side`, down to 1x1.
/// BC1 (DXT1, DXT1_ONEBITALPHA), BC2 (DXT3), BC3 (DXT5) stay compressed when `compressed`
/// and the chosen mip's sides are multiples of 4; everything else decodes to RGBA8.
/// Fails with `Malformed` for a cubemap, a volume, sides above 4096 or mip data past the end
/// of the file, and with `UnsupportedFormat` for pixel formats the decoder lacks.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the map texture loader is the first caller")
)]
pub(crate) fn vtf_mips(
    bytes: &[u8],
    max_side: u32,
    compressed: bool,
) -> Result<MapTexture, VtfError> {
    catching(|| mips_unguarded(bytes, max_side, compressed)).map_err(|_| parser_panicked())?
}

/// The header of a texture a map may draw: one face, one slice, at least one frame and mip,
/// and sides no larger than the budget can ever keep.
fn map_header(bytes: &[u8]) -> Result<vtf::header::VTFHeader, VtfError> {
    let header = vtf::header::VTFHeader::read(&mut Cursor::new(bytes)).map_err(vtf_error)?;
    let side_ok = |side: u16| (1..=MAP_TEXTURE_MAX_SIDE).contains(&u32::from(side));
    let refusal = if !side_ok(header.width) || !side_ok(header.height) {
        Some("sides must be 1 to 4096")
    } else if header.depth > 1 {
        Some("volume textures are not drawn")
    } else if header.flags & VTF_ENVMAP != 0 {
        Some("cubemaps are not drawn")
    } else if header.frames == 0 || header.mipmap_count == 0 {
        Some("no frames or mips")
    } else if u32::from(header.mipmap_count) > most_mips(header.width.max(header.height)) {
        Some("more mips than the sides allow")
    } else {
        None
    };
    match refusal {
        Some(message) => Err(VtfError::Malformed {
            message: message.into(),
        }),
        None => Ok(header),
    }
}

/// A full chain halves the longer side down to 1, so it holds floor(log2(side)) + 1 levels.
fn most_mips(longer_side: u16) -> u32 {
    32 - u32::from(longer_side).leading_zeros()
}

/// The GPU format of a block-compressed VTF format, and the vtf format that decodes it.
#[allow(clippy::wildcard_enum_match_arm)]
fn block_format(format: vtf::ImageFormat) -> Option<(TexelFormat, vtf::ImageFormat)> {
    use vtf::ImageFormat as F;
    match format {
        F::Dxt1 | F::Dxt1Onebitalpha => Some((TexelFormat::Bc1, F::Dxt1)),
        F::Dxt3 => Some((TexelFormat::Bc2, F::Dxt3)),
        F::Dxt5 => Some((TexelFormat::Bc3, F::Dxt5)),
        _ => None,
    }
}

/// The bytes one frame of a `width` x `height` image takes; vtf cannot size DXT1_ONEBITALPHA,
/// so block formats are sized here.
fn level_size(format: vtf::ImageFormat, width: u32, height: u32) -> Result<u64, VtfError> {
    let blocks = u64::from(width.div_ceil(4)) * u64::from(height.div_ceil(4));
    match block_format(format) {
        Some((TexelFormat::Bc1, _)) => Ok(blocks * 8),
        Some(_) => Ok(blocks * 16),
        None => format
            .frame_size(width, height)
            .map(u64::from)
            .map_err(vtf_error),
    }
}

/// Where the high-res mip chain starts: its resource entry on 7.3 files, else after the header
/// and the low-res thumbnail, as the vtf crate reads it.
fn chain_start(header: &vtf::header::VTFHeader) -> Result<u64, VtfError> {
    use vtf::resources::ResourceType as R;
    if let Some(image) = header.resources.get_by_type(R::VTF_LEGACY_RSRC_IMAGE) {
        return Ok(u64::from(image.data));
    }
    let low_res = header
        .resources
        .get_by_type(R::VTF_LEGACY_RSRC_LOW_RES_IMAGE)
        .map_or(header.header_size, |r| r.data);
    let low_res_size = level_size(
        header.lowres_image_format,
        u32::from(header.lowres_image_width),
        u32::from(header.lowres_image_height),
    )?;
    Ok(u64::from(low_res) + low_res_size)
}

fn mips_unguarded(bytes: &[u8], max_side: u32, compressed: bool) -> Result<MapTexture, VtfError> {
    let header = map_header(bytes)?;
    let format = header.highres_image_format;
    let levels = usize::from(header.mipmap_count);
    let side = |level: usize| {
        let shrink = |s: u16| (u32::from(s) >> level).max(1);
        (shrink(header.width), shrink(header.height))
    };

    // Levels are stored smallest first and each holds every frame, so frame 0 of a level
    // starts after all frames of the smaller ones. The whole chain must lie inside the file.
    let mut ranges = vec![0..0; levels];
    let mut at = chain_start(&header)?;
    for level in (0..levels).rev() {
        let (w, h) = side(level);
        let size = level_size(format, w, h)?;
        ranges[level] = at..at + size;
        at += size * u64::from(header.frames);
    }
    if at > bytes.len() as u64 {
        return Err(VtfError::Malformed {
            message: "the mip chain runs past the end of the file".into(),
        });
    }
    let level_bytes = |level: usize| {
        let range = &ranges[level];
        &bytes[range.start as usize..range.end as usize]
    };

    // A cap below the smallest stored mip still draws that mip.
    let first = (0..levels)
        .find(|&level| {
            let (w, h) = side(level);
            w.max(h) <= max_side
        })
        .unwrap_or(levels - 1);
    let (width, height) = side(first);

    if let Some((texel, _)) = block_format(format)
        && compressed
        && width.is_multiple_of(4)
        && height.is_multiple_of(4)
    {
        let mips = (first..levels).map(|l| level_bytes(l).to_vec()).collect();
        return Ok(MapTexture::new(width, height, texel, mips));
    }

    // Each level decodes on its own as a one-mip, one-frame VTF of that level's size.
    let decode_as = block_format(format).map_or(format, |(_, decode_as)| decode_as);
    let mips = (first..levels)
        .map(|level| {
            let (w, h) = side(level);
            let mut one = header.clone();
            (one.width, one.height) = (w as u16, h as u16);
            (one.mipmap_count, one.frames, one.depth) = (1, 1, 1);
            one.highres_image_format = decode_as;
            let image = vtf::image::VTFImage::new(
                one,
                decode_as,
                w as u16,
                h as u16,
                level_bytes(level),
                0,
            );
            decode_image(&image)
                .map(RgbaImage::into_pixels)
                .map_err(vtf_error)
        })
        .collect::<Result<_, _>>()?;
    Ok(MapTexture::new(width, height, TexelFormat::Rgba8Srgb, mips))
}

#[cfg(test)]
mod map_texture_tests {
    use super::*;
    use crate::TexelFormat;
    use crate::demo_view::test_support::{GREEN_565, RED_565, dxt1_vtf};

    #[test]
    fn the_cap_picks_the_first_mip_that_fits() {
        let vtf = dxt1_vtf(16, 8, &[RED_565, GREEN_565, RED_565, GREEN_565, RED_565]);
        let full = vtf_mips(&vtf, 1024, true).unwrap();
        assert_eq!(
            (full.width(), full.height(), full.format()),
            (16, 8, TexelFormat::Bc1)
        );
        assert_eq!(full.mips().len(), 5);
        assert_eq!(full.mips()[0].len(), 4 * 2 * 8);
        let capped = vtf_mips(&vtf, 8, true).unwrap();
        assert_eq!((capped.width(), capped.height()), (8, 4));
        assert_eq!(capped.mips().len(), 4);
        assert_eq!(
            capped.mips()[0],
            vec![0xE0, 0x07, 0, 0, 0, 0, 0, 0, 0xE0, 0x07, 0, 0, 0, 0, 0, 0]
        );
        assert_eq!(
            capped.bytes(),
            capped.mips().iter().map(|m| m.len() as u64).sum::<u64>()
        );
    }

    #[test]
    fn without_bc_the_chosen_mip_decodes_to_rgba() {
        let vtf = dxt1_vtf(8, 8, &[RED_565, GREEN_565, RED_565, GREEN_565]);
        let tex = vtf_mips(&vtf, 4, false).unwrap();
        assert_eq!(
            (tex.width(), tex.height(), tex.format()),
            (4, 4, TexelFormat::Rgba8Srgb)
        );
        assert_eq!(tex.mips()[0].len(), 4 * 4 * 4);
        assert_eq!(&tex.mips()[0][..4], &[0, 255, 0, 255]);
    }

    #[test]
    fn a_bc_mip_that_is_not_a_multiple_of_four_decodes_instead() {
        let vtf = dxt1_vtf(6, 6, &[RED_565, GREEN_565, RED_565]);
        let tex = vtf_mips(&vtf, 1024, true).unwrap();
        assert_eq!(tex.format(), TexelFormat::Rgba8Srgb);
        assert_eq!(&tex.mips()[0][..4], &[255, 0, 0, 255]);
    }

    #[test]
    fn lying_headers_are_refused() {
        let mut truncated = dxt1_vtf(16, 16, &[RED_565, GREEN_565]);
        truncated.truncate(100);
        assert!(vtf_mips(&truncated, 1024, true).is_err());
        let mut huge = dxt1_vtf(16, 16, &[RED_565]);
        huge[16..18].copy_from_slice(&8192u16.to_le_bytes());
        assert!(vtf_mips(&huge, 1024, true).is_err());
        let too_many_mips = dxt1_vtf(16, 16, &[RED_565; 6]);
        assert!(vtf_mips(&too_many_mips, 1024, true).is_err());
        assert!(vtf_info(&too_many_mips).is_err());
        let info = vtf_info(&dxt1_vtf(16, 8, &[RED_565])).unwrap();
        assert_eq!(
            info,
            VtfInfo {
                width: 16,
                height: 8,
                block: Some(TexelFormat::Bc1),
                mips: 1,
            }
        );
    }
}
