//! WAV header inspection: finds the `fmt ` chunk and checks it is the one format
//! TF2 plays (16-bit 44,100 Hz stereo PCM), and converts common PCM and float
//! WAVs into it.

use std::borrow::Cow;
use std::fmt;

use crate::error::WavError;

const PCM: u16 = 1;
const FLOAT: u16 = 3;
const EXTENSIBLE: u16 = 0xFFFE;
const FMT_LEN: usize = 16;
/// The bytes after a SubFormat GUID's leading format tag, shared by PCM and float.
const GUID_SUFFIX: [u8; 14] = [0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xAA, 0, 0x38, 0x9B, 0x71];
const OUT_RATE: u64 = 44_100;
const MIN_RATE: u32 = 8_000;
const MAX_RATE: u32 = 192_000;
const MAX_SECONDS: u32 = 300;
/// Five minutes of output, the longest sound conversion builds.
const MAX_FRAMES: u64 = MAX_SECONDS as u64 * OUT_RATE;

/// The `fmt ` chunk of a WAV file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct WavInfo {
    format_tag: u16,
    channels: u16,
    sample_rate: u32,
    bits_per_sample: u16,
}

impl WavInfo {
    /// The format tag; 1 is PCM.
    pub fn format_tag(&self) -> u16 {
        self.format_tag
    }

    /// The number of channels.
    pub fn channels(&self) -> u16 {
        self.channels
    }

    /// Samples per second.
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Bits per sample.
    pub fn bits_per_sample(&self) -> u16 {
        self.bits_per_sample
    }
}

impl fmt::Display for WavInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "format {}, {} channel(s), {} Hz, {}-bit",
            self.format_tag, self.channels, self.sample_rate, self.bits_per_sample
        )
    }
}

/// Parses a WAV header; Ok only for what TF2 plays: PCM, 2 channels, 44,100 Hz, 16-bit.
///
/// Returns `Malformed` for anything that is not RIFF/WAVE with a complete `fmt `
/// chunk, and `Unsupported` (carrying the parsed format) for any other format.
pub fn inspect_wav(bytes: &[u8]) -> Result<WavInfo, WavError> {
    let (info, _) = fmt_chunk(bytes)?;
    if is_playable(&info) {
        Ok(info)
    } else {
        Err(WavError::Unsupported { found: info })
    }
}

fn is_playable(info: &WavInfo) -> bool {
    info.format_tag == PCM
        && info.channels == 2
        && info.sample_rate == 44_100
        && info.bits_per_sample == 16
}

/// Converts a WAV to what TF2 plays, borrowing it when it already qualifies.
///
/// PCM of 8, 16, 24 or 32 bits, 32-bit float, or WAVE_FORMAT_EXTENSIBLE carrying
/// either, with 1 or 2 channels at 8,000 to 192,000 Hz, becomes a canonical
/// 44-byte-header 16-bit 44,100 Hz stereo file, resampled linearly; other chunks
/// are dropped and data running past the end is cut to whole frames. Returns
/// `TooLong` past five minutes, `Malformed` for a block align that disagrees or
/// a missing data chunk, and otherwise exactly the error `inspect_wav` gives.
pub fn to_tf2_wav(bytes: &[u8]) -> Result<Cow<'_, [u8]>, WavError> {
    match prepare(bytes)? {
        None => Ok(Cow::Borrowed(bytes)),
        Some(source) => Ok(Cow::Owned(source.convert())),
    }
}

/// Runs every check `to_tf2_wav` makes, without converting; Ok for a playable file too.
#[expect(dead_code, reason = "the store unpacker is its caller")]
pub(crate) fn check_convertible(bytes: &[u8]) -> Result<(), WavError> {
    prepare(bytes).map(drop)
}

/// How one sample is stored on disk.
#[derive(Clone, Copy)]
enum Encoding {
    Unsigned8,
    Signed16,
    Signed24,
    Signed32,
    Float32,
}

impl Encoding {
    /// The encodings conversion reads, keyed by the effective format tag and bits.
    fn of(tag: u16, bits: u16) -> Option<Self> {
        match (tag, bits) {
            (PCM, 8) => Some(Self::Unsigned8),
            (PCM, 16) => Some(Self::Signed16),
            (PCM, 24) => Some(Self::Signed24),
            (PCM, 32) => Some(Self::Signed32),
            (FLOAT, 32) => Some(Self::Float32),
            _ => None,
        }
    }

    /// Decodes one sample, sized by the caller, onto the 16-bit scale.
    fn decode(self, b: &[u8]) -> f64 {
        match self {
            Self::Unsigned8 => (f64::from(b[0]) - 128.0) * 256.0,
            Self::Signed16 => f64::from(i16::from_le_bytes([b[0], b[1]])),
            // Shifting the three bytes into the top of an i32 sign-extends them.
            Self::Signed24 => f64::from(i32::from_le_bytes([0, b[0], b[1], b[2]]) >> 8) / 256.0,
            Self::Signed32 => f64::from(i32::from_le_bytes([b[0], b[1], b[2], b[3]])) / 65536.0,
            Self::Float32 => f64::from(f32::from_le_bytes([b[0], b[1], b[2], b[3]])) * 32768.0,
        }
    }
}

/// A checked, convertible file: its whole frames and how to read them.
struct Source<'a> {
    encoding: Encoding,
    channels: usize,
    rate: u64,
    align: usize,
    frames: &'a [u8],
    out_frames: u64,
}

/// Checks a file in the contract's order; None means it already plays as it is.
fn prepare(bytes: &[u8]) -> Result<Option<Source<'_>>, WavError> {
    let (info, fmt) = fmt_chunk(bytes)?;
    if is_playable(&info) {
        return Ok(None);
    }
    let encoding = encoding(&info, fmt)
        .filter(|_| matches!(info.channels, 1 | 2))
        .filter(|_| (MIN_RATE..=MAX_RATE).contains(&info.sample_rate))
        .ok_or(WavError::Unsupported { found: info })?;

    let align = usize::from(info.channels) * usize::from(info.bits_per_sample / 8);
    if usize::from(le_u16(&fmt[12..14])) != align {
        return Err(malformed("block align disagrees with channels and bits"));
    }

    let mut data = None;
    for chunk in Chunks::new(bytes) {
        let chunk = chunk?;
        if chunk.id == b"data" {
            data = Some(chunk);
            break;
        }
    }
    let data = data.ok_or_else(|| malformed("no data chunk"))?;
    let present = bytes.len() - data.body;
    let whole = data.size.min(present) / align * align;
    let frames = &bytes[data.body..data.body + whole];

    // The output length is fixed before anything is allocated, so a huge
    // declared file is refused rather than built.
    let rate = u64::from(info.sample_rate);
    let out_frames = ((whole / align) as u64 * OUT_RATE).div_ceil(rate);
    if out_frames > MAX_FRAMES {
        return Err(WavError::TooLong {
            max_seconds: MAX_SECONDS,
        });
    }
    Ok(Some(Source {
        encoding,
        channels: usize::from(info.channels),
        rate,
        align,
        frames,
        out_frames,
    }))
}

/// The sample encoding behind a format, looking through WAVE_FORMAT_EXTENSIBLE
/// to its SubFormat GUID; None for anything conversion does not read.
fn encoding(info: &WavInfo, fmt: &[u8]) -> Option<Encoding> {
    let tag = if info.format_tag == EXTENSIBLE {
        let guid = fmt.get(24..40)?;
        if guid[2..] != GUID_SUFFIX {
            return None;
        }
        le_u16(&guid[..2])
    } else {
        info.format_tag
    };
    Encoding::of(tag, info.bits_per_sample)
}

impl Source<'_> {
    /// Resamples every channel linearly to 44,100 Hz and writes the canonical
    /// stereo file; mono goes to both channels.
    fn convert(&self) -> Vec<u8> {
        let data_len = 4 * self.out_frames;
        let mut out = Vec::with_capacity(44 + data_len as usize);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data_len as u32).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&(FMT_LEN as u32).to_le_bytes());
        out.extend_from_slice(&PCM.to_le_bytes());
        out.extend_from_slice(&2u16.to_le_bytes());
        out.extend_from_slice(&44_100u32.to_le_bytes());
        out.extend_from_slice(&176_400u32.to_le_bytes());
        out.extend_from_slice(&4u16.to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&(data_len as u32).to_le_bytes());

        let last = (self.frames.len() / self.align).saturating_sub(1);
        let width = self.align / self.channels;
        let sample = |frame: usize, channel: usize| {
            let at = frame * self.align + channel * width;
            self.encoding.decode(&self.frames[at..at + width])
        };
        for j in 0..self.out_frames {
            let p = j * self.rate;
            let i = (p / OUT_RATE) as usize;
            let r = (p % OUT_RATE) as f64;
            let next = (i + 1).min(last);
            let mut values = [0i16; 2];
            for (channel, value) in values.iter_mut().enumerate().take(self.channels) {
                // A frame landing exactly on an input frame copies it, so a NaN
                // neighbour cannot poison it through a zero weight.
                let a = sample(i, channel);
                let x = if r == 0.0 {
                    a
                } else {
                    a + (sample(next, channel) - a) * r / OUT_RATE as f64
                };
                *value = narrow(x);
            }
            if self.channels == 1 {
                values[1] = values[0];
            }
            out.extend_from_slice(&values[0].to_le_bytes());
            out.extend_from_slice(&values[1].to_le_bytes());
        }
        out
    }
}

/// Rounds half away from zero and saturates to i16; NaN becomes 0.
fn narrow(x: f64) -> i16 {
    x.round().clamp(-32768.0, 32767.0) as i16
}

/// Reads the `fmt ` chunk and returns it with its whole body as far as the
/// file holds it; running out of chunks before it is malformed.
fn fmt_chunk(bytes: &[u8]) -> Result<(WavInfo, &[u8]), WavError> {
    if bytes.get(..4) != Some(b"RIFF") || bytes.get(8..12) != Some(b"WAVE") {
        return Err(malformed("missing the RIFF/WAVE header"));
    }
    for chunk in Chunks::new(bytes) {
        let chunk = chunk?;
        if chunk.id == b"fmt " {
            if chunk.size < FMT_LEN {
                return Err(malformed("fmt chunk shorter than 16 bytes"));
            }
            let fmt = bytes
                .get(chunk.body..chunk.body + FMT_LEN)
                .ok_or_else(|| malformed("fmt chunk cut short"))?;
            let info = WavInfo {
                format_tag: le_u16(&fmt[0..2]),
                channels: le_u16(&fmt[2..4]),
                sample_rate: le_u32(&fmt[4..8]),
                bits_per_sample: le_u16(&fmt[14..16]),
            };
            let end = chunk.body.saturating_add(chunk.size).min(bytes.len());
            return Ok((info, &bytes[chunk.body..end]));
        }
    }
    Err(malformed("no fmt chunk"))
}

/// One RIFF chunk: its id, where its body starts and its declared size.
struct Chunk<'a> {
    id: &'a [u8],
    body: usize,
    size: usize,
}

/// Walks the RIFF chunks after the 12-byte header, skipping each with its pad
/// byte. It ends when no whole 8-byte chunk header is left; a size that cannot
/// be stepped over yields one error and ends the walk.
struct Chunks<'a> {
    bytes: &'a [u8],
    next: Option<Result<usize, WavError>>,
}

impl<'a> Chunks<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            next: Some(Ok(12)),
        }
    }
}

impl<'a> Iterator for Chunks<'a> {
    type Item = Result<Chunk<'a>, WavError>;

    fn next(&mut self) -> Option<Self::Item> {
        let pos = match self.next.take()? {
            Ok(pos) => pos,
            Err(err) => return Some(Err(err)),
        };
        let header = pos
            .checked_add(8)
            .and_then(|end| self.bytes.get(pos..end))?;
        let size = match usize::try_from(le_u32(&header[4..8])) {
            Ok(size) => size,
            Err(_) => return Some(Err(malformed("chunk size does not fit in memory"))),
        };
        let body = pos + 8;
        self.next = Some(
            size.checked_add(size & 1)
                .and_then(|padded| body.checked_add(padded))
                .ok_or_else(|| malformed("chunk size overflows")),
        );
        Some(Ok(Chunk {
            id: &header[..4],
            body,
            size,
        }))
    }
}

fn malformed(message: &str) -> WavError {
    WavError::Malformed {
        message: message.to_owned(),
    }
}

/// Reads a little-endian u16 from a slice the caller sized to 2 bytes.
fn le_u16(b: &[u8]) -> u16 {
    u16::from_le_bytes([b[0], b[1]])
}

/// Reads a little-endian u32 from a slice the caller sized to 4 bytes.
fn le_u32(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}
