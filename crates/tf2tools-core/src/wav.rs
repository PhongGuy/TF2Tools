//! WAV header inspection: finds the `fmt ` chunk and checks it is the one format
//! TF2 plays (16-bit 44,100 Hz stereo PCM), and turns mono of that kind into it.

use std::borrow::Cow;
use std::fmt;

use crate::error::WavError;

const PCM: u16 = 1;
const FMT_LEN: usize = 16;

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
    let info = parse_fmt(bytes)?;
    let playable = info.format_tag == PCM
        && info.channels == 2
        && info.sample_rate == 44_100
        && info.bits_per_sample == 16;
    if playable {
        Ok(info)
    } else {
        Err(WavError::Unsupported { found: info })
    }
}

/// Converts a WAV to what TF2 plays, borrowing it when it already qualifies.
///
/// A 16-bit 44,100 Hz mono PCM file becomes a canonical 44-byte-header stereo
/// file with each sample written to both channels; its other chunks are dropped
/// and a data chunk running past the end is cut to the whole samples present.
/// Returns `Malformed` when such a file has no data chunk or would outgrow a WAV,
/// and otherwise exactly the error `inspect_wav` gives.
pub fn to_tf2_wav(bytes: &[u8]) -> Result<Cow<'_, [u8]>, WavError> {
    match inspect_wav(bytes) {
        Ok(_) => Ok(Cow::Borrowed(bytes)),
        Err(WavError::Unsupported { found })
            if found.format_tag == PCM
                && found.channels == 1
                && found.sample_rate == 44_100
                && found.bits_per_sample == 16 =>
        {
            mono_to_stereo(bytes).map(Cow::Owned)
        }
        Err(err) => Err(err),
    }
}

/// Doubles every sample of a mono file already checked to be 16-bit 44.1 kHz PCM.
fn mono_to_stereo(bytes: &[u8]) -> Result<Vec<u8>, WavError> {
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
    let mono = &bytes[data.body..data.body + (data.size.min(present) & !1)];

    let too_large = || malformed("converted data is too large for a WAV file");
    let data_len = mono
        .len()
        .checked_mul(2)
        .and_then(|len| u32::try_from(len).ok())
        .ok_or_else(too_large)?;
    let riff_len = data_len.checked_add(36).ok_or_else(too_large)?;

    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_len.to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&(FMT_LEN as u32).to_le_bytes());
    out.extend_from_slice(&PCM.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&44_100u32.to_le_bytes());
    out.extend_from_slice(&176_400u32.to_le_bytes());
    out.extend_from_slice(&4u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for sample in mono.as_chunks::<2>().0 {
        out.extend_from_slice(sample);
        out.extend_from_slice(sample);
    }
    Ok(out)
}

/// Reads the `fmt ` chunk; running out of chunks before it is malformed.
fn parse_fmt(bytes: &[u8]) -> Result<WavInfo, WavError> {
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
            return Ok(WavInfo {
                format_tag: le_u16(&fmt[0..2]),
                channels: le_u16(&fmt[2..4]),
                sample_rate: le_u32(&fmt[4..8]),
                bits_per_sample: le_u16(&fmt[14..16]),
            });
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
