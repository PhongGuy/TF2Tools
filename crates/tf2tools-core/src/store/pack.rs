//! A store sound file opened as a pack: every member listed with what TF2 makes of it.

use crate::wav::WavInfo;

/// What import would do with one member of a sound pack.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum MemberVerdict {
    /// TF2 plays it as it is.
    Ready,
    /// Import converts it into a WAV TF2 plays.
    Converted,
    /// TF2 cannot play it and import does not convert it.
    Refused(MemberRefusal),
}

impl MemberVerdict {
    /// Whether import takes this member: `Ready` or `Converted`.
    pub(crate) fn usable(&self) -> bool {
        matches!(self, Self::Ready | Self::Converted)
    }
}

/// Why a member of a sound pack cannot be imported.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum MemberRefusal {
    /// An MP3 or OGG file; TF2 needs PCM WAV and import does not decode these.
    Compressed,
    /// A well-formed WAV in a format TF2 does not play.
    Unsupported {
        /// The format the file actually has.
        found: WavInfo,
    },
    /// Bytes that do not parse as a WAV.
    Malformed {
        /// What was wrong with it.
        message: String,
    },
}
