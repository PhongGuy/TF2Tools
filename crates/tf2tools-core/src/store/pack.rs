//! A Sounds or Crosshairs store file opened as a pack: every member listed with what TF2
//! makes of it.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, PoisonError};

use super::download::{
    Target, extract_dir, has_unrecorded_member, import_members, io_at, recorded_members, save_name,
    target,
};
use super::unpack::{
    ListedMember, MemberListing, crosshair_members, crosshair_no_usable_reason, no_usable_reason,
    sound_members,
};
use super::{DownloadProgress, StoreClient, StoreFile, StoreKind};
use crate::error::{DownloadError, PackAudioError};
use crate::library::{GbId, Library, LibraryEntry};
use crate::texture::RgbaImage;
use crate::wav::WavInfo;

/// Every member of an open pack, and the inner archives that did not open.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct PackListing {
    members: Vec<PackMember>,
    skipped: Vec<PackSkip>,
}

impl PackListing {
    /// The members in member-key order.
    pub fn members(&self) -> &[PackMember] {
        &self.members
    }

    /// The inner archives that did not open, so their members are missing.
    pub fn skipped(&self) -> &[PackSkip] {
        &self.skipped
    }
}

/// One sound or crosshair member of an open pack.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct PackMember {
    key: String,
    label: String,
    size: u64,
    verdict: MemberVerdict,
    in_library: bool,
    previewable: bool,
    thumbnail: Option<Arc<RgbaImage>>,
}

impl PackMember {
    /// The member's path through the archives, `/`-separated; it names the member to the
    /// other pack calls.
    pub fn key(&self) -> &str {
        &self.key
    }

    /// A short name that tells the member apart from its siblings.
    pub fn label(&self) -> &str {
        &self.label
    }

    /// The member's length in bytes.
    pub fn size(&self) -> u64 {
        self.size
    }

    /// What import would do with the member.
    pub fn verdict(&self) -> &MemberVerdict {
        &self.verdict
    }

    /// Whether the library already holds this member of the item.
    pub fn in_library(&self) -> bool {
        self.in_library
    }

    /// Whether `pack_audio` can return this member for preview; false for a VPK and for
    /// every crosshair.
    pub fn previewable(&self) -> bool {
        self.previewable
    }

    /// A crosshair member's picture fitted to 64x64; None for a sound or a picture that does
    /// not decode.
    pub fn thumbnail(&self) -> Option<&RgbaImage> {
        self.thumbnail.as_deref()
    }
}

/// An inner archive of a pack that did not open, and why.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct PackSkip {
    key: String,
    reason: String,
}

impl PackSkip {
    /// The archive's path through the outer archives.
    pub fn key(&self) -> &str {
        &self.key
    }

    /// Why it did not open.
    pub fn reason(&self) -> &str {
        &self.reason
    }
}

/// A fetched and listed pack; its scratch dir, holding every member, lives as long as
/// the pack does.
#[derive(Debug)]
pub(super) struct OpenPack {
    _scratch: tempfile::TempDir,
    file: StoreFile,
    members: Vec<ListedMember>,
    /// Each member's position in `members` by key; the only way a caller's key reaches a file.
    index: HashMap<String, usize>,
    skipped: Vec<PackSkip>,
    /// How many members import takes, which decides how every member is named.
    usable_count: usize,
    /// The bytes received and expected when the pack was fetched; an import reports them.
    fetched: (u64, Option<u64>),
}

/// The largest member `pack_audio` reads; a preview never needs more.
pub(crate) const PACK_AUDIO_LIMIT: u64 = 16 * 1024 * 1024;

impl StoreClient {
    /// Downloads a Sounds or Crosshairs store file, unless it is already the open pack, and
    /// lists every member inside it with its verdict, label, size and whether the library
    /// already holds it. The pack stays open, with its members on disk under `<data>/tmp`,
    /// until another file is opened or it is closed.
    /// WrongKind for a file of another store; NoUsableFiles for a sound file with no sound at
    /// all, or a crosshair file with no member import takes.
    pub async fn open_pack(
        &self,
        file: &StoreFile,
        progress: &(dyn Fn(DownloadProgress) + Send + Sync),
    ) -> Result<PackListing, DownloadError> {
        let (_, gb_id) = pack_item(file)?;
        let _turn = self.download_lock.lock().await;
        let pack = self.ensure_pack(file, progress).await?;
        self.pack_listing(&pack, gb_id)
    }

    /// Imports the members `keys` name from a Sounds or Crosshairs store file, opening it as the
    /// pack first unless it is already the open pack; a repeated key counts once and the pack
    /// stays open.
    /// WrongKind for a file of another store and NothingSelected for an empty `keys`, both
    /// before any fetch; UnknownMember for a key the pack does not list, MemberRefused for a
    /// member import does not take, both before any import; AlreadyInLibrary when every chosen
    /// member is in the library.
    pub async fn download_members(
        &self,
        file: &StoreFile,
        keys: &[String],
        progress: &(dyn Fn(DownloadProgress) + Send + Sync),
    ) -> Result<Vec<LibraryEntry>, DownloadError> {
        let (_, gb_id) = pack_item(file)?;
        if keys.is_empty() {
            return Err(DownloadError::NothingSelected);
        }
        let _turn = self.download_lock.lock().await;
        let pack = self.ensure_pack(file, progress).await?;
        // Every key is checked before anything is written, so a bad one costs no rollback.
        let mut seen = HashSet::new();
        let mut chosen = Vec::with_capacity(keys.len());
        for key in keys.iter().filter(|k| seen.insert(k.as_str())) {
            let Some(&at) = pack.index.get(key) else {
                return Err(DownloadError::UnknownMember { key: key.clone() });
            };
            if !pack.members[at].verdict.usable() {
                return Err(DownloadError::MemberRefused { key: key.clone() });
            }
            chosen.push(at);
        }
        self.import_from(pack, chosen, gb_id, progress).await
    }

    /// Called with download_lock held: the open pack when it is `file`, for a plain download
    /// to import from instead of fetching again.
    pub(super) fn open_pack_of(&self, file: &StoreFile) -> Option<Arc<OpenPack>> {
        self.slot()
            .as_ref()
            .filter(|open| same_file(&open.file, file))
            .map(Arc::clone)
    }

    /// Called with download_lock held: a plain download of the open pack, importing every
    /// usable member; NoUsableFiles with a fresh download's reason when there is none.
    pub(super) async fn download_open_pack(
        &self,
        pack: Arc<OpenPack>,
        gb_id: GbId,
        progress: &(dyn Fn(DownloadProgress) + Send + Sync),
    ) -> Result<Vec<LibraryEntry>, DownloadError> {
        let chosen: Vec<usize> = (0..pack.members.len())
            .filter(|&at| pack.members[at].verdict.usable())
            .collect();
        if chosen.is_empty() {
            let reason = if pack.file.kind() == StoreKind::Crosshairs {
                crosshair_no_usable_reason(&pack.members)
            } else {
                no_usable_reason(&pack.members)
            };
            return Err(DownloadError::NoUsableFiles { reason });
        }
        self.import_from(pack, chosen, gb_id, progress).await
    }

    /// Imports the members of `pack` at positions `chosen`, named over the whole pack.
    async fn import_from(
        &self,
        pack: Arc<OpenPack>,
        chosen: Vec<usize>,
        gb_id: GbId,
        progress: &(dyn Fn(DownloadProgress) + Send + Sync),
    ) -> Result<Vec<LibraryEntry>, DownloadError> {
        let (downloaded, total) = pack.fetched;
        progress(DownloadProgress::importing(downloaded, total));
        let library = Library::new(self.db.clone(), self.dir.clone());
        let db = self.db.clone();
        let kind = pack.file.kind();
        // The import holds the pack, so a close meanwhile cannot remove the members it reads.
        tokio::task::spawn_blocking(move || {
            crate::panic_mark::marked(|| {
                let members: Vec<&ListedMember> =
                    chosen.iter().map(|&at| &pack.members[at]).collect();
                import_members(&library, &db, kind, gb_id, &members, pack.usable_count)
            })
        })
        .await
        .map_err(|e| DownloadError::Interrupted {
            message: e.to_string(),
        })?
    }

    /// Called with download_lock held: the open pack for `file`, reused when it is already
    /// open, else fetched and listed in place of any other pack.
    async fn ensure_pack(
        &self,
        file: &StoreFile,
        progress: &(dyn Fn(DownloadProgress) + Send + Sync),
    ) -> Result<Arc<OpenPack>, DownloadError> {
        // The same file reuses the open pack. Any other pack goes before the fetch, so a
        // failed open leaves no pack open; its scratch dir can be large, so it is removed off
        // the async thread.
        let old = {
            let mut slot = self.slot();
            match slot.as_ref() {
                Some(open) if same_file(&open.file, file) => return Ok(Arc::clone(open)),
                _ => slot.take(),
            }
        };
        if let Some(old) = old {
            let _ = tokio::task::spawn_blocking(move || drop(old)).await;
        }

        let tmp = self.dir.tmp_dir();
        tokio::fs::create_dir_all(&tmp).await.map_err(io_at(&tmp))?;
        let scratch = tempfile::Builder::new()
            .prefix("pack-")
            .tempdir_in(&tmp)
            .map_err(io_at(&tmp))?;
        let saved = scratch.path().join(save_name(file.file_name()));
        let owned = file.clone();
        let fetched = self.fetch(file.kind(), file, &saved, progress).await?;

        // The listing owns the scratch dir, as the download import does, so a dropped future
        // cannot remove files it is still reading; a failed listing removes it.
        let pack = tokio::task::spawn_blocking(move || {
            crate::panic_mark::marked(|| list_pack(scratch, &saved, owned, fetched))
        })
        .await
        .map_err(|e| DownloadError::Interrupted {
            message: e.to_string(),
        })??;
        let pack = Arc::new(pack);
        *self.slot() = Some(Arc::clone(&pack));
        Ok(pack)
    }

    /// The listing of `pack`, with `in_library` read fresh from the database.
    fn pack_listing(&self, pack: &OpenPack, gb_id: GbId) -> Result<PackListing, DownloadError> {
        let kind = pack.file.kind();
        let recorded = recorded_members(&self.db, kind, gb_id)?;
        let unrecorded = has_unrecorded_member(&self.db, kind, gb_id)?;
        let members = pack
            .members
            .iter()
            .map(|m| PackMember {
                key: m.key.clone(),
                label: m.label.clone(),
                size: m.size,
                verdict: m.verdict.clone(),
                in_library: unrecorded || recorded.contains(&m.key),
                previewable: kind == StoreKind::Sounds && !m.vpk,
                thumbnail: m.thumbnail.clone(),
            })
            .collect();
        Ok(PackListing {
            members,
            skipped: pack.skipped.clone(),
        })
    }

    /// The original bytes of member `key` of the open pack `file`, for preview; refused members
    /// are returned too. Never waits behind a download.
    /// NotOpen unless `file` is the open pack, UnknownMember for a key it does not list,
    /// NotAudio for a VPK or a crosshair, TooLarge past 16 MiB, Io when the member cannot be read.
    pub async fn pack_audio(&self, file: &StoreFile, key: &str) -> Result<Vec<u8>, PackAudioError> {
        let pack = self.slot().clone().ok_or(PackAudioError::NotOpen)?;
        if !same_file(&pack.file, file) {
            return Err(PackAudioError::NotOpen);
        }
        let unknown = || PackAudioError::UnknownMember {
            key: key.to_owned(),
        };
        let member = &pack.members[*pack.index.get(key).ok_or_else(unknown)?];
        if member.vpk || pack.file.kind() != StoreKind::Sounds {
            return Err(PackAudioError::NotAudio {
                key: key.to_owned(),
            });
        }
        // The size is checked before reading so an oversized member is refused, not cut short.
        let io = |source| PackAudioError::Io {
            path: member.path.clone(),
            source,
        };
        let size = tokio::fs::metadata(&member.path).await.map_err(io)?.len();
        if size > PACK_AUDIO_LIMIT {
            return Err(PackAudioError::TooLarge {
                limit: PACK_AUDIO_LIMIT,
            });
        }
        tokio::fs::read(&member.path).await.map_err(io)
    }

    /// Closes the open pack; its scratch dir goes once no reader still holds the pack. A no-op
    /// when no pack is open.
    pub fn close_pack(&self) {
        let pack = self.slot().take();
        drop(pack);
    }

    /// Closes the open pack only when it is `file`, so a caller done with one file never closes
    /// a pack opened since for another. A no-op otherwise.
    pub fn close_pack_of(&self, file: &StoreFile) {
        // Taken under the lock and dropped after it, so the scratch removal never holds the mutex.
        let pack = {
            let mut slot = self.slot();
            match slot.as_ref() {
                Some(open) if same_file(&open.file, file) => slot.take(),
                _ => None,
            }
        };
        drop(pack);
    }

    /// The open-pack slot; a panic while it was held leaves a usable value behind.
    fn slot(&self) -> std::sync::MutexGuard<'_, Option<Arc<OpenPack>>> {
        self.pack_slot
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

/// The store and GameBanana item of a Sounds or Crosshairs store file, or WrongKind.
fn pack_item(file: &StoreFile) -> Result<(StoreKind, GbId), DownloadError> {
    match target(file.kind(), file) {
        Some(Target::Sound(gb_id)) => Ok((StoreKind::Sounds, gb_id)),
        Some(Target::Crosshair(gb_id)) => Ok((StoreKind::Crosshairs, gb_id)),
        Some(Target::GameBananaHud(..) | Target::CuratedHud(_) | Target::Addon(..)) | None => {
            Err(DownloadError::WrongKind {
                file_name: file.file_name().to_owned(),
            })
        }
    }
}

/// Whether `a` and `b` name the same store file; StoreFile carries no file id, so the item,
/// address and checksum stand in for one.
fn same_file(a: &StoreFile, b: &StoreFile) -> bool {
    a.kind() == b.kind() && a.item() == b.item() && a.url() == b.url() && a.md5() == b.md5()
}

/// The blocking half of opening a pack: list the members of `saved` inside `scratch` as its
/// store lists them, then delete the download itself unless it is a member, as a bare WAV is.
fn list_pack(
    scratch: tempfile::TempDir,
    saved: &Path,
    file: StoreFile,
    fetched: (u64, Option<u64>),
) -> Result<OpenPack, DownloadError> {
    let work = extract_dir(scratch.path())?;
    // A sound pack opens with only refused members so the player sees why; a crosshair pack
    // needs one member import takes, as its plain download does.
    let listing: MemberListing = if file.kind() == StoreKind::Crosshairs {
        let listing = crosshair_members(saved, &work)?;
        if !listing.members.iter().any(|m| m.verdict.usable()) {
            return Err(DownloadError::NoUsableFiles {
                reason: crosshair_no_usable_reason(&listing.members),
            });
        }
        listing
    } else {
        let listing = sound_members(saved, &work)?;
        if listing.members.is_empty() {
            return Err(DownloadError::NoUsableFiles {
                reason: no_usable_reason(&listing.members),
            });
        }
        listing
    };
    // Counted as a plain download counts, before duplicate keys are dropped.
    let usable_count = listing
        .members
        .iter()
        .filter(|m| m.verdict.usable())
        .count();
    if !listing.members.iter().any(|m| m.path == saved) {
        std::fs::remove_file(saved).map_err(io_at(saved))?;
    }
    // Keys are lossy UTF-8, so two members can share one; the first keeps it, since a key
    // must name exactly one member.
    let mut seen = HashSet::new();
    let mut members = Vec::with_capacity(listing.members.len());
    for member in listing.members {
        if seen.insert(member.key.clone()) {
            members.push(member);
        } else {
            tracing::warn!(key = %member.key, "leaving out a pack member whose key is taken");
        }
    }
    let index = members
        .iter()
        .enumerate()
        .map(|(i, m)| (m.key.clone(), i))
        .collect();
    let skipped = listing
        .skipped
        .into_iter()
        .map(|s| PackSkip {
            key: s.key,
            reason: s.reason,
        })
        .collect();
    Ok(OpenPack {
        _scratch: scratch,
        file,
        members,
        index,
        skipped,
        usable_count,
        fetched,
    })
}

/// What import would do with one member of a pack.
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

/// Why a member of a pack cannot be imported.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum MemberRefusal {
    /// An MP3 or OGG file; TF2 needs PCM WAV and import does not decode these.
    Compressed,
    /// A well-formed WAV in a format import cannot convert to what TF2 plays.
    Unsupported {
        /// The format the file actually has.
        found: WavInfo,
    },
    /// Bytes that do not parse as a WAV.
    Malformed {
        /// What was wrong with it.
        message: String,
    },
    /// A WAV that, once converted, would run past the length cap.
    TooLong {
        /// The cap in seconds.
        max_seconds: u32,
    },
    /// A crosshair picture that does not read as a PNG.
    BadImage {
        /// Why it is not a readable crosshair image.
        message: String,
    },
    /// A crosshair picture wider or taller than import converts.
    TooLarge {
        /// The widest or tallest side accepted, in pixels.
        max_side: u32,
    },
}
