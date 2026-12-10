//! The last listing each plain Add-on Store query showed, kept on disk so a category opened
//! in an earlier session shows at once while its fresh listing loads. It is a cache: one
//! small JSON file per query, written whole or not at all, and any unreadable file is ignored.

use std::path::{Path, PathBuf};

use std::io::Write as _;

use serde::{Deserialize, Serialize};

use super::addon_catalog::{AddonCard, AddonQuery, AddonSort};
use crate::GbId;

/// Bumped when the file layout changes, so older files are ignored rather than misread.
const FORMAT_VERSION: u32 = 1;

/// The most cards one stored listing keeps.
pub const STORED_CARDS: usize = 100;

/// One query's stored listings, under a cache directory.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct AddonListings {
    dir: PathBuf,
}

/// Why a listing could not be stored.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ListingSaveError {
    /// The cache directory or the file could not be written.
    #[error("could not write the add-on listing {path}: {source}")]
    Io {
        /// The path that failed.
        path: PathBuf,
        /// The underlying failure.
        source: std::io::Error,
    },
}

impl AddonListings {
    /// Listings kept in `dir`, created on the first save. Touches no files.
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    /// The cards last stored for `query`; None when it was never stored, cannot be read, was
    /// written by another format version, or has search text or a tag.
    pub fn load(&self, query: &AddonQuery) -> Option<Vec<AddonCard>> {
        let bytes = std::fs::read(self.path(query)?).ok()?;
        let file: StoredFile = serde_json::from_slice(&bytes).ok()?;
        (file.version == FORMAT_VERSION).then(|| file.cards.into_iter().map(Into::into).collect())
    }

    /// Stores the first `STORED_CARDS` of `cards` as `query`'s listing, replacing the file
    /// atomically. A query with search text or a tag is not stored.
    pub fn save(&self, query: &AddonQuery, cards: &[AddonCard]) -> Result<(), ListingSaveError> {
        let Some(path) = self.path(query) else {
            return Ok(());
        };
        let file = StoredFile {
            version: FORMAT_VERSION,
            cards: cards
                .iter()
                .take(STORED_CARDS)
                .map(StoredCard::from)
                .collect(),
        };
        serde_json::to_vec(&file)
            .map_err(std::io::Error::other)
            .and_then(|bytes| write_whole(&self.dir, &path, &bytes))
            .map_err(|source| ListingSaveError::Io { path, source })
    }

    // One file per section, effective category, order and mature setting; a search or a tag
    // narrows a listing too far to be worth keeping.
    fn path(&self, query: &AddonQuery) -> Option<PathBuf> {
        if query.search().is_some() || query.tag().is_some() {
            return None;
        }
        let section = query.section();
        let category = query.category().unwrap_or(section.root_category());
        let sort = match query.sort() {
            AddonSort::MostDownloaded => "downloads",
            AddonSort::Newest => "newest",
        };
        let mature = if query.mature() { "mature" } else { "safe" };
        let name = format!("{}-{category}-{sort}-{mature}.json", section.key());
        Some(self.dir.join(name))
    }

    #[cfg(test)]
    fn dir(&self) -> &Path {
        &self.dir
    }
}

// Written to a temp file in the same folder and renamed over the old one, so a reader sees
// the old listing or the new one, never half of either.
fn write_whole(dir: &Path, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(bytes)?;
    tmp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

#[derive(Serialize, Deserialize)]
struct StoredFile {
    version: u32,
    cards: Vec<StoredCard>,
}

/// The file's own copy of a card, so the public type carries no serde derives.
#[derive(Serialize, Deserialize)]
struct StoredCard {
    id: u64,
    name: String,
    author: String,
    thumbnail_url: Option<String>,
    like_count: i64,
    date_added: i64,
    category_id: Option<u32>,
    category_name: Option<String>,
    obsolete: bool,
    mature: bool,
    profile_url: String,
    tags: Vec<String>,
}

impl From<&AddonCard> for StoredCard {
    fn from(c: &AddonCard) -> Self {
        Self {
            id: c.id.get(),
            name: c.name.clone(),
            author: c.author.clone(),
            thumbnail_url: c.thumbnail_url.clone(),
            like_count: c.like_count,
            date_added: c.date_added,
            category_id: c.category_id,
            category_name: c.category_name.clone(),
            obsolete: c.obsolete,
            mature: c.mature,
            profile_url: c.profile_url.clone(),
            tags: c.tags.clone(),
        }
    }
}

impl From<StoredCard> for AddonCard {
    fn from(c: StoredCard) -> Self {
        Self {
            id: GbId::new(c.id),
            name: c.name,
            author: c.author,
            thumbnail_url: c.thumbnail_url,
            like_count: c.like_count,
            date_added: c.date_added,
            category_id: c.category_id,
            category_name: c.category_name,
            obsolete: c.obsolete,
            mature: c.mature,
            profile_url: c.profile_url,
            tags: c.tags,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AddonSection;

    fn card(id: u64) -> AddonCard {
        AddonCard {
            id: GbId::new(id),
            name: format!("Addon {id}"),
            author: "someone".to_owned(),
            thumbnail_url: Some(format!("https://images/{id}.jpg")),
            like_count: 7,
            date_added: 1_700_000_000,
            category_id: Some(1649),
            category_name: Some("Sub".to_owned()),
            obsolete: id.is_multiple_of(2),
            mature: false,
            profile_url: format!("https://gamebanana.com/mods/{id}"),
            tags: vec!["Dark".to_owned()],
        }
    }

    fn guis() -> AddonQuery {
        let section = AddonSection::by_key("guis").unwrap();
        AddonQuery::new(section, AddonSort::MostDownloaded)
    }

    fn files(dir: &Path) -> Vec<PathBuf> {
        std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect()
    }

    #[test]
    fn a_saved_listing_loads_back_for_the_same_query_only() {
        let tmp = tempfile::tempdir().unwrap();
        let listings = AddonListings::new(tmp.path().join("listings"));
        let cards = vec![card(1), card(2)];
        listings.save(&guis(), &cards).unwrap();
        assert_eq!(listings.load(&guis()), Some(cards));
        let newest = AddonQuery::new(guis().section(), AddonSort::Newest);
        assert_eq!(listings.load(&newest), None);
        assert_eq!(listings.load(&guis().with_category(Some(1649))), None);
        assert_eq!(listings.load(&guis().with_mature(true)), None);
    }

    #[test]
    fn a_listing_keeps_at_most_its_cap() {
        let tmp = tempfile::tempdir().unwrap();
        let listings = AddonListings::new(tmp.path());
        let cards: Vec<AddonCard> = (0..150).map(card).collect();
        listings.save(&guis(), &cards).unwrap();
        assert_eq!(listings.load(&guis()).unwrap().len(), STORED_CARDS);
    }

    #[test]
    fn a_search_or_tag_query_is_never_stored() {
        let tmp = tempfile::tempdir().unwrap();
        let listings = AddonListings::new(tmp.path().join("listings"));
        listings
            .save(&guis().with_search("toon"), &[card(1)])
            .unwrap();
        listings.save(&guis().with_tag("Dark"), &[card(1)]).unwrap();
        assert!(!listings.dir().exists());
        assert_eq!(listings.load(&guis().with_search("toon")), None);
    }

    #[test]
    fn a_corrupt_or_other_version_file_is_ignored_and_replaced() {
        let tmp = tempfile::tempdir().unwrap();
        let listings = AddonListings::new(tmp.path());
        listings.save(&guis(), &[card(1)]).unwrap();
        let [path] = files(tmp.path()).try_into().unwrap();
        std::fs::write(&path, b"{\"version\":1,\"cards\":[{\"id\":").unwrap();
        assert_eq!(listings.load(&guis()), None);
        std::fs::write(&path, b"{\"version\":999,\"cards\":[]}").unwrap();
        assert_eq!(listings.load(&guis()), None);
        listings.save(&guis(), &[card(3)]).unwrap();
        assert_eq!(listings.load(&guis()), Some(vec![card(3)]));
    }

    #[test]
    fn a_save_replaces_the_file_whole_and_leaves_no_temp_file() {
        let tmp = tempfile::tempdir().unwrap();
        let listings = AddonListings::new(tmp.path());
        listings.save(&guis(), &[card(1), card(2)]).unwrap();
        listings.save(&guis(), &[card(5)]).unwrap();
        assert_eq!(files(tmp.path()).len(), 1, "{:?}", files(tmp.path()));
        assert_eq!(listings.load(&guis()), Some(vec![card(5)]));
    }

    #[test]
    fn a_save_into_an_unwritable_place_fails_without_panicking() {
        let tmp = tempfile::tempdir().unwrap();
        let blocker = tmp.path().join("file");
        std::fs::write(&blocker, b"x").unwrap();
        let listings = AddonListings::new(blocker.join("listings"));
        assert!(listings.save(&guis(), &[card(1)]).is_err());
        assert_eq!(listings.load(&guis()), None);
    }
}
