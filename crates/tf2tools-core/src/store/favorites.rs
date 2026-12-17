//! Starred store items: one snapshot row each in `store_favorites`, apart from the store
//! tables, so a favorite outlives a sync that rewrites or prunes its item.

use rusqlite::{Connection, OptionalExtension, Row, params};

use super::cards::{database as query_database, like_pattern, where_clause};
use super::pacer::Priority;
use super::{AddonCard, AddonSection, StoreCard, StoreClient, StoreItem, StoreItemId, StoreKind};
use super::{AddonProfile, gamebanana};
use crate::error::{BrowseError, CheckFavoriteError, FavoriteError, FilesError, QueryError};
use crate::library::{AddonName, GbId};

/// One starred store item as its snapshot keeps it: enough to draw a card after the store
/// drops the item.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Favorite {
    kind: StoreKind,
    id: StoreItemId,
    name: String,
    author: String,
    thumbnail_url: Option<String>,
    profile_url: String,
    section: Option<AddonSection>,
    mature: bool,
    added_at: i64,
}

impl Favorite {
    /// A favorite of `kind`'s grid card; `StoreClient::favorite` fills its page from the store row.
    pub fn from_card(kind: StoreKind, card: &StoreCard) -> Self {
        Self::new(
            kind,
            card.id.clone(),
            card.name.clone(),
            card.author.clone(),
            card.thumbnail_url.clone(),
            String::new(),
        )
    }

    /// A favorite of a cached store row; a curated HUD's page is its repository.
    pub fn from_item(kind: StoreKind, item: &StoreItem) -> Self {
        let profile_url = match (item.profile_url(), item.repo()) {
            ("", Some(repo)) => repo.to_owned(),
            (page, _) => page.to_owned(),
        };
        Self::new(
            kind,
            item.id().clone(),
            item.name().to_owned(),
            item.author().to_owned(),
            item.thumbnail_url().map(str::to_owned),
            profile_url,
        )
    }

    /// A favorite of a GameBanana add-on from the Addon Store's `section` tab.
    pub fn gb_addon(
        section: AddonSection,
        id: GbId,
        name: impl Into<String>,
        author: impl Into<String>,
        thumbnail_url: Option<String>,
        profile_url: impl Into<String>,
        mature: bool,
    ) -> Self {
        let mut favorite = Self::new(
            StoreKind::Addons,
            StoreItemId::GameBanana(id),
            name.into(),
            author.into(),
            thumbnail_url,
            profile_url.into(),
        );
        favorite.section = Some(section);
        favorite.mature = mature;
        favorite
    }

    fn new(
        kind: StoreKind,
        id: StoreItemId,
        name: String,
        author: String,
        thumbnail_url: Option<String>,
        profile_url: String,
    ) -> Self {
        Self {
            kind,
            id,
            name,
            author,
            thumbnail_url,
            profile_url,
            section: None,
            mature: false,
            added_at: 0,
        }
    }

    /// The store the item was starred in.
    pub fn kind(&self) -> StoreKind {
        self.kind
    }

    /// The item's id within its store.
    pub fn id(&self) -> &StoreItemId {
        &self.id
    }

    /// The item's name when it was starred.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The submitter's name when it was starred.
    pub fn author(&self) -> &str {
        &self.author
    }

    /// The card image, if the item had one.
    pub fn thumbnail_url(&self) -> Option<&str> {
        self.thumbnail_url.as_deref()
    }

    /// The item's page; empty when it has none.
    pub fn profile_url(&self) -> &str {
        &self.profile_url
    }

    /// The Addon Store tab a GameBanana add-on was starred in; None elsewhere.
    pub fn section(&self) -> Option<AddonSection> {
        self.section
    }

    /// True for a GameBanana add-on hidden unless mature add-ons are shown.
    pub fn mature(&self) -> bool {
        self.mature
    }

    /// When it was first starred, in Unix seconds; 0 before it is stored.
    pub fn added_at(&self) -> i64 {
        self.added_at
    }

    /// The Addon Store card of a GameBanana add-on favorite; None for every other favorite.
    pub fn addon_card(&self) -> Option<AddonCard> {
        let (StoreKind::Addons, StoreItemId::GameBanana(id)) = (self.kind, &self.id) else {
            return None;
        };
        Some(AddonCard {
            id: *id,
            name: self.name.clone(),
            author: self.author.clone(),
            thumbnail_url: self.thumbnail_url.clone(),
            like_count: 0,
            date_added: 0,
            category_id: None,
            category_name: None,
            obsolete: false,
            mature: self.mature,
            profile_url: self.profile_url.clone(),
            tags: Vec::new(),
            download_rank: None,
        })
    }
}

/// Whether a starred item can still be downloaded from where it came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Availability {
    /// The item still has a file to download.
    Available,
    /// The item or its file is gone.
    Unavailable,
}

/// The `(source, item_key)` columns an id is stored under.
fn key_of(id: &StoreItemId) -> (&'static str, String) {
    match id {
        StoreItemId::GameBanana(gb) => ("gb", gb.get().to_string()),
        StoreItemId::Curated(hud_id) => ("curated", hud_id.clone()),
        StoreItemId::Addon(name) => ("addon", name.as_str().to_owned()),
    }
}

/// The id stored under `(source, item_key)`, or None when the key no longer parses.
fn id_of(source: &str, item_key: String) -> Option<StoreItemId> {
    match source {
        "gb" => item_key
            .parse()
            .ok()
            .map(|id| StoreItemId::GameBanana(GbId::new(id))),
        "curated" => Some(StoreItemId::Curated(item_key)),
        "addon" => AddonName::new(item_key).map(StoreItemId::Addon),
        _ => None,
    }
}

/// What the live store row adds to a snapshot: its page and how to download it.
#[derive(Default)]
struct LiveRow {
    profile_url: Option<String>,
    download_url: Option<String>,
    file_size: Option<i64>,
    release_tag: Option<String>,
}

/// Reads `id`'s row in `kind`'s store table; all None when the row is gone or the store
/// keeps no row for that kind of id.
fn live_row(conn: &Connection, kind: StoreKind, id: &StoreItemId) -> rusqlite::Result<LiveRow> {
    let row = match (kind, id) {
        (
            StoreKind::Sounds | StoreKind::Crosshairs | StoreKind::GameBananaHuds,
            StoreItemId::GameBanana(gb),
        ) => {
            let Ok(gb) = i64::try_from(gb.get()) else {
                return Ok(LiveRow::default());
            };
            conn.query_row(
                &format!("SELECT profile_url FROM {} WHERE gb_id = ?1", kind.table()),
                [gb],
                |r| {
                    Ok(LiveRow {
                        profile_url: r.get(0)?,
                        ..LiveRow::default()
                    })
                },
            )
            .optional()?
        }
        (StoreKind::CuratedHuds, StoreItemId::Curated(hud_id)) => conn
            .query_row(
                "SELECT repo, repo || '/archive/' || hash || '.zip' FROM store_huds
                 WHERE hud_id = ?1",
                [hud_id],
                |r| {
                    Ok(LiveRow {
                        profile_url: r.get(0)?,
                        download_url: r.get(1)?,
                        ..LiveRow::default()
                    })
                },
            )
            .optional()?,
        (StoreKind::Addons, StoreItemId::Addon(name)) => conn
            .query_row(
                "SELECT download_url, file_size, release_tag FROM store_addons
                 WHERE asset_name = ?1",
                [name.as_str()],
                |r| {
                    Ok(LiveRow {
                        download_url: r.get(0)?,
                        file_size: r.get(1)?,
                        release_tag: r.get(2)?,
                        ..LiveRow::default()
                    })
                },
            )
            .optional()?,
        _ => None,
    };
    Ok(row.unwrap_or_default())
}

/// A download's URL, size in bytes and release tag.
pub(super) type Download = (String, Option<i64>, Option<String>);

/// The download a favorite's snapshot kept: its URL, size and release tag. None when `id`
/// is not starred in `kind` or no download was ever recorded for it.
pub(super) fn snapshot_download(
    conn: &Connection,
    kind: StoreKind,
    id: &StoreItemId,
) -> rusqlite::Result<Option<Download>> {
    let (source, item_key) = key_of(id);
    let row: Option<(Option<String>, Option<i64>, Option<String>)> = conn
        .query_row(
            "SELECT download_url, file_size, release_tag FROM store_favorites
             WHERE kind = ?1 AND source = ?2 AND item_key = ?3",
            params![kind.key(), source, item_key],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    Ok(row.and_then(|(url, size, tag)| Some((url?, size, tag))))
}

fn database(e: rusqlite::Error) -> FavoriteError {
    FavoriteError::Database {
        message: e.to_string(),
    }
}

impl StoreClient {
    /// Stars `favorite`, or refreshes its snapshot when it is already starred. The download
    /// fields come from the live store row and keep their old values when the row is gone;
    /// the first star's time is kept. Blocking; one write transaction.
    pub fn favorite(&self, favorite: &Favorite) -> Result<(), FavoriteError> {
        let (source, item_key) = key_of(&favorite.id);
        let added_at = chrono::Utc::now().timestamp();
        self.db
            .write(|conn| {
                let tx = conn.transaction()?;
                let live = live_row(&tx, favorite.kind, &favorite.id)?;
                // A card carries no page, so an empty one is filled from the store row.
                let profile_url = if favorite.profile_url.is_empty() {
                    live.profile_url.unwrap_or_default()
                } else {
                    favorite.profile_url.clone()
                };
                tx.execute(
                    "INSERT INTO store_favorites (kind, source, item_key, name, author,
                         thumbnail_url, profile_url, section, mature, download_url, file_size,
                         release_tag, added_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
                     ON CONFLICT(kind, source, item_key) DO UPDATE SET
                         name = excluded.name,
                         author = excluded.author,
                         thumbnail_url = excluded.thumbnail_url,
                         profile_url = CASE WHEN excluded.profile_url = '' THEN profile_url
                                            ELSE excluded.profile_url END,
                         section = excluded.section,
                         mature = excluded.mature,
                         download_url = COALESCE(excluded.download_url, download_url),
                         file_size = COALESCE(excluded.file_size, file_size),
                         release_tag = COALESCE(excluded.release_tag, release_tag)",
                    params![
                        favorite.kind.key(),
                        source,
                        item_key,
                        favorite.name,
                        favorite.author,
                        favorite.thumbnail_url,
                        profile_url,
                        favorite.section.map(AddonSection::key),
                        favorite.mature,
                        live.download_url,
                        live.file_size,
                        live.release_tag,
                        added_at,
                    ],
                )?;
                tx.commit()
            })
            .map_err(database)
    }

    /// Unstars `kind`'s item `id`; true when it was starred. Blocking.
    pub fn unfavorite(&self, kind: StoreKind, id: &StoreItemId) -> Result<bool, FavoriteError> {
        let (source, item_key) = key_of(id);
        self.db
            .write(|conn| {
                conn.execute(
                    "DELETE FROM store_favorites
                     WHERE kind = ?1 AND source = ?2 AND item_key = ?3",
                    params![kind.key(), source, item_key],
                )
            })
            .map(|removed| removed > 0)
            .map_err(database)
    }

    /// `kind`'s favorites, newest starred first; a row whose key no longer parses is left
    /// out. Blocking; reads through the reader connection.
    pub fn favorites(&self, kind: StoreKind) -> Result<Vec<Favorite>, FavoriteError> {
        self.db
            .read(|conn| {
                let mut stmt = conn.prepare(
                    "SELECT source, item_key, name, author, thumbnail_url, profile_url, section,
                            mature, added_at
                     FROM store_favorites WHERE kind = ?1
                     ORDER BY added_at DESC, source, item_key",
                )?;
                let rows = stmt.query_map([kind.key()], |r| read_favorite(kind, r))?;
                rows.filter_map(Result::transpose).collect()
            })
            .map_err(database)
    }

    /// Favorites of `kind` with no store row, newest first; empty until `{key}_last_synced`
    /// exists. Addons consider only source 'addon'. `search` matches name or author like the grid.
    pub fn missing_favorites(
        &self,
        kind: StoreKind,
        search: Option<&str>,
    ) -> Result<Vec<Favorite>, QueryError> {
        // Each store keys its rows differently; a GameBanana add-on has no catalog row to miss.
        let (source, gone) = match kind {
            StoreKind::Sounds | StoreKind::Crosshairs | StoreKind::GameBananaHuds => (
                "gb",
                format!(
                    "NOT EXISTS (SELECT 1 FROM {} t WHERE t.gb_id = CAST(f.item_key AS INTEGER))",
                    kind.table()
                ),
            ),
            StoreKind::CuratedHuds => (
                "curated",
                "NOT EXISTS (SELECT 1 FROM store_huds t WHERE t.hud_id = f.item_key)".to_owned(),
            ),
            StoreKind::Addons => (
                "addon",
                "NOT EXISTS (SELECT 1 FROM store_addons t WHERE t.asset_name = f.item_key)"
                    .to_owned(),
            ),
        };
        // Before the first sync an empty store table would report every favorite as gone.
        let mut filters = vec![
            "f.kind = ?".to_owned(),
            "f.source = ?".to_owned(),
            gone,
            "EXISTS (SELECT 1 FROM store_cache_meta WHERE key = ?)".to_owned(),
        ];
        let mut values = vec![
            kind.key().to_owned(),
            source.to_owned(),
            format!("{}_last_synced", kind.key()),
        ];
        if let Some(text) = search.filter(|t| !t.trim().is_empty()) {
            let pattern = like_pattern(text);
            filters.push("(f.name LIKE ? ESCAPE '\\' OR f.author LIKE ? ESCAPE '\\')".to_owned());
            values.push(pattern.clone());
            values.push(pattern);
        }
        let sql = format!(
            "SELECT source, item_key, name, author, thumbnail_url, profile_url, section,
                    mature, added_at
             FROM store_favorites f{}
             ORDER BY added_at DESC, source, item_key",
            where_clause(&filters)
        );
        self.db
            .read(|conn| {
                let mut stmt = conn.prepare(&sql)?;
                let rows = stmt.query_map(rusqlite::params_from_iter(&values), |r| {
                    read_favorite(kind, r)
                })?;
                rows.filter_map(Result::transpose).collect()
            })
            .map_err(query_database)
    }
}

fn read_favorite(kind: StoreKind, r: &Row<'_>) -> rusqlite::Result<Option<Favorite>> {
    let source: String = r.get(0)?;
    let Some(id) = id_of(&source, r.get(1)?) else {
        return Ok(None);
    };
    let section: Option<String> = r.get(6)?;
    Ok(Some(Favorite {
        kind,
        id,
        name: r.get(2)?,
        author: r.get(3)?,
        thumbnail_url: r.get(4)?,
        profile_url: r.get(5)?,
        section: section.as_deref().and_then(AddonSection::by_key),
        mature: r.get(7)?,
        added_at: r.get(8)?,
    }))
}

impl StoreClient {
    /// Asks the item's source whether starred item `id` of `kind` is still downloadable.
    /// GameBanana items read their profile page; curated HUDs and mastercomfig add-ons send a
    /// one-byte ranged GET to their archive, from the store row or else the snapshot. An
    /// error means the answer is unknown, never that the item is gone.
    pub async fn check_favorite(
        &self,
        kind: StoreKind,
        id: &StoreItemId,
    ) -> Result<Availability, CheckFavoriteError> {
        let (source, item_key) = key_of(id);
        let starred = self
            .db
            .read(|conn| {
                conn.query_row(
                    "SELECT 1 FROM store_favorites WHERE kind = ?1 AND source = ?2 AND item_key = ?3",
                    params![kind.key(), source, item_key],
                    |_| Ok(()),
                )
                .optional()
            })
            .map_err(|e| CheckFavoriteError::Database {
                message: e.to_string(),
            })?;
        if starred.is_none() {
            return Err(CheckFavoriteError::NotFavorite {
                what: id.describe(),
            });
        }
        let model = match (kind, id) {
            (StoreKind::Addons, StoreItemId::GameBanana(_)) => Some("Mod"),
            (_, StoreItemId::GameBanana(_)) => gamebanana::model(kind),
            _ => None,
        };
        match (model, id) {
            (Some(model), StoreItemId::GameBanana(gb)) => {
                let profile = self
                    .addon_catalog()
                    .profile_of(model, *gb, Priority::Interactive)
                    .await;
                profile_availability(profile)
            }
            _ => self.probe_favorite(kind, id).await,
        }
    }

    /// Probes the archive a curated HUD or mastercomfig add-on downloads from; an item
    /// with no address anywhere is unavailable.
    async fn probe_favorite(
        &self,
        kind: StoreKind,
        id: &StoreItemId,
    ) -> Result<Availability, CheckFavoriteError> {
        let url = match self.item_files(kind, id).await {
            Ok(files) => match files.into_iter().next() {
                Some(file) => file.url().to_owned(),
                None => return Ok(Availability::Unavailable),
            },
            Err(FilesError::NotInStore { .. }) => return Ok(Availability::Unavailable),
            Err(e) => return Err(files_failure(e)),
        };
        match self.http.probe(&url).await? {
            200 | 206 | 416 => Ok(Availability::Available),
            404 | 410 | 451 => Ok(Availability::Unavailable),
            429 => Err(CheckFavoriteError::RateLimited { url }),
            status => Err(CheckFavoriteError::Http { url, status }),
        }
    }
}

/// A profile with files is available; one with none, or a trashed, missing or deleted
/// item, is not. Any other failure leaves the answer unknown.
fn profile_availability(
    profile: Result<AddonProfile, BrowseError>,
) -> Result<Availability, CheckFavoriteError> {
    match profile {
        Ok(profile) if profile.files().is_empty() => Ok(Availability::Unavailable),
        Ok(_) => Ok(Availability::Available),
        Err(
            BrowseError::Gone { .. }
            | BrowseError::Http {
                status: 404 | 410, ..
            },
        ) => Ok(Availability::Unavailable),
        Err(BrowseError::RateLimited { url }) => Err(CheckFavoriteError::RateLimited { url }),
        Err(BrowseError::Throttled { url }) => Err(CheckFavoriteError::Throttled { url }),
        Err(BrowseError::Http { url, status }) => Err(CheckFavoriteError::Http { url, status }),
        Err(BrowseError::Network { url, message }) => {
            Err(CheckFavoriteError::Network { url, message })
        }
        Err(BrowseError::Malformed { url, message }) => {
            Err(CheckFavoriteError::Malformed { url, message })
        }
        Err(BrowseError::TooLarge { url, limit }) => Err(CheckFavoriteError::Malformed {
            url,
            message: format!("more than {limit} bytes"),
        }),
    }
}

/// Reading a curated or mastercomfig address touches only the database, but every
/// variant maps across so none is lost.
fn files_failure(e: FilesError) -> CheckFavoriteError {
    match e {
        FilesError::NotInStore { what } => CheckFavoriteError::NotFavorite { what },
        FilesError::RateLimited { url } => CheckFavoriteError::RateLimited { url },
        FilesError::Throttled { url } => CheckFavoriteError::Throttled { url },
        FilesError::Http { url, status } => CheckFavoriteError::Http { url, status },
        FilesError::Network { url, message } => CheckFavoriteError::Network { url, message },
        FilesError::Malformed { url, message } => CheckFavoriteError::Malformed { url, message },
        FilesError::TooLarge { url, limit } => CheckFavoriteError::Malformed {
            url,
            message: format!("more than {limit} bytes"),
        },
        FilesError::Database { message } => CheckFavoriteError::Database { message },
    }
}
