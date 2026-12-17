//! The Addon Store's GameBanana types: cards, categories and profiles, and the live profile
//! read behind the add-on detail.

use super::StoreClient;
use super::addon_api;
use super::pacer::{Priority, Reply};
use crate::{BrowseError, GbId};

/// The order an Addon Store section lists its items in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum AddonSort {
    /// Most downloaded first.
    MostDownloaded,
    /// Newest upload first.
    Newest,
}

/// One GameBanana item as an Addon Store card shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct AddonCard {
    /// The GameBanana item id.
    pub id: GbId,
    /// The item's title.
    pub name: String,
    /// The submitter's name.
    pub author: String,
    /// The first 100 px preview rendition, if the item has one.
    pub thumbnail_url: Option<String>,
    /// GameBanana likes.
    pub like_count: i64,
    /// When it was added, in Unix seconds.
    pub date_added: i64,
    /// The subcategory id; None when the item sits directly in its root category.
    pub category_id: Option<u32>,
    /// The subcategory's name, alongside `category_id`.
    pub category_name: Option<String>,
    /// The author marked it obsolete.
    pub obsolete: bool,
    /// Warned or carrying content ratings; hidden unless the player shows mature add-ons.
    pub mature: bool,
    /// The item's GameBanana page.
    pub profile_url: String,
    /// The item's GameBanana tags, as the listing writes them.
    pub tags: Vec<String>,
    /// Its 1-based place by downloads, 1 the most downloaded: among its section's items for an
    /// add-on, among all maps for a map. None for a card not read from the synced catalogue.
    pub download_rank: Option<u32>,
}

/// A stored `download_rank` column as the card's rank; None for NULL or a value no rank has.
pub(crate) fn rank_of(stored: Option<i64>) -> Option<u32> {
    stored
        .and_then(|r| u32::try_from(r).ok())
        .filter(|&r| r > 0)
}

/// One GameBanana subcategory a section can be narrowed to.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct AddonCategory {
    pub(crate) id: u32,
    pub(crate) name: String,
    pub(crate) items: u64,
}

impl AddonCategory {
    /// The GameBanana category id.
    pub fn id(&self) -> u32 {
        self.id
    }

    /// The category's name, such as "HUDs".
    pub fn name(&self) -> &str {
        &self.name
    }

    /// How many items it holds: the synced, visible rows in the category or a direct child.
    pub fn items(&self) -> u64 {
        self.items
    }
}

/// One item's GameBanana page: its description, gallery, files and credits.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct AddonProfile {
    pub(crate) id: GbId,
    pub(crate) name: String,
    pub(crate) author: String,
    pub(crate) profile_url: String,
    pub(crate) description: String,
    pub(crate) images: Vec<String>,
    pub(crate) download_count: u64,
    pub(crate) like_count: i64,
    pub(crate) obsolete: bool,
    pub(crate) mature: bool,
    pub(crate) ratings: Vec<String>,
    pub(crate) credits: Vec<AddonCreditGroup>,
    pub(crate) files: Vec<AddonFile>,
    pub(crate) tags: Vec<String>,
}

impl AddonProfile {
    /// The GameBanana item id.
    pub fn id(&self) -> GbId {
        self.id
    }

    /// The item's title.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The submitter's name.
    pub fn author(&self) -> &str {
        &self.author
    }

    /// The item's GameBanana page.
    pub fn profile_url(&self) -> &str {
        &self.profile_url
    }

    /// The description as plain text, paragraphs split by an empty line.
    pub fn description(&self) -> &str {
        &self.description
    }

    /// The item's tags, as the listing writes them.
    pub fn tags(&self) -> &[String] {
        &self.tags
    }

    /// The gallery, preferring 530 px renditions.
    pub fn images(&self) -> &[String] {
        &self.images
    }

    /// GameBanana downloads across all files.
    pub fn download_count(&self) -> u64 {
        self.download_count
    }

    /// GameBanana likes.
    pub fn like_count(&self) -> i64 {
        self.like_count
    }

    /// The author marked it obsolete.
    pub fn obsolete(&self) -> bool {
        self.obsolete
    }

    /// Warned or carrying content ratings.
    pub fn mature(&self) -> bool {
        self.mature
    }

    /// The content rating labels, such as "Skimpy Attire", sorted.
    pub fn ratings(&self) -> &[String] {
        &self.ratings
    }

    /// The credit groups in GameBanana's order.
    pub fn credits(&self) -> &[AddonCreditGroup] {
        &self.credits
    }

    /// The downloadable files, newest first.
    pub fn files(&self) -> &[AddonFile] {
        &self.files
    }
}

/// One downloadable file of an add-on.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct AddonFile {
    pub(crate) id: u64,
    pub(crate) name: String,
    pub(crate) size: Option<u64>,
    pub(crate) date_added: i64,
    pub(crate) md5: Option<String>,
    pub(crate) av_result: String,
    pub(crate) download_url: String,
}

impl AddonFile {
    /// The GameBanana file id.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// The file name, such as "toon_muzzle_flashes_v12.rar".
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The size in bytes, when GameBanana gives one.
    pub fn size(&self) -> Option<u64> {
        self.size
    }

    /// When it was uploaded, in Unix seconds.
    pub fn date_added(&self) -> i64 {
        self.date_added
    }

    /// The MD5 checksum in hex, when GameBanana gives one.
    pub fn md5(&self) -> Option<&str> {
        self.md5.as_deref()
    }

    /// GameBanana's virus scan verdict, such as "clean".
    pub fn av_result(&self) -> &str {
        &self.av_result
    }

    /// Where the file downloads from.
    pub fn download_url(&self) -> &str {
        &self.download_url
    }
}

/// One named group of credits, such as "Key Authors".
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct AddonCreditGroup {
    pub(crate) name: String,
    pub(crate) credits: Vec<AddonCredit>,
}

impl AddonCreditGroup {
    /// The group's name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The people credited in it.
    pub fn credits(&self) -> &[AddonCredit] {
        &self.credits
    }
}

/// One credited person and what they did.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct AddonCredit {
    pub(crate) name: String,
    pub(crate) role: String,
}

impl AddonCredit {
    /// The person's name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Their role, possibly empty.
    pub fn role(&self) -> &str {
        &self.role
    }
}

/// Live GameBanana add-on profile reads over a store client's pacer. Owned and `'static`, so
/// it can move to a background task.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct AddonCatalog {
    store: StoreClient,
}

impl AddonCatalog {
    pub(super) fn new(store: StoreClient) -> Self {
        Self { store }
    }

    /// Item `id`'s profile page. Fails `Gone` for a trashed, withheld or private item; a
    /// missing id keeps its HTTP status.
    pub async fn profile(&self, id: GbId) -> Result<AddonProfile, BrowseError> {
        self.profile_at(id, Priority::Interactive).await
    }

    /// [`Self::profile`], asked through the pacer at `priority`.
    pub(crate) async fn profile_at(
        &self,
        id: GbId,
        priority: Priority,
    ) -> Result<AddonProfile, BrowseError> {
        self.profile_of("Mod", id, priority).await
    }

    /// The profile page of item `id` under API `model` (`Mod` or `Sound`), as
    /// [`Self::profile_at`] reads it.
    pub(crate) async fn profile_of(
        &self,
        model: &str,
        id: GbId,
        priority: Priority,
    ) -> Result<AddonProfile, BrowseError> {
        let url = addon_api::profile_url(self.store.endpoints.gamebanana(), model, id);
        let parsed = self
            .store
            .gamebanana_call(&url, priority, read_profile)
            .await?
            .map_err(|message| BrowseError::Malformed {
                url: url.clone(),
                message,
            })?;
        if parsed.gone {
            return Err(BrowseError::Gone { gb_id: id });
        }
        Ok(parsed.profile)
    }
}

/// Sorts one profile body for the pacer: a blank body is `Empty`, so the pacer retries and
/// throttles; an unparseable one is `Rejected`, keeping any backoff; anything else is `Done`.
fn read_profile(body: &[u8]) -> Reply<Result<addon_api::ParsedProfile, String>> {
    if body.trim_ascii().is_empty() {
        return Reply::Empty;
    }
    match addon_api::parse_profile(body) {
        Ok(parsed) => Reply::Done(Ok(parsed)),
        Err(e) => Reply::Rejected(Err(e)),
    }
}
