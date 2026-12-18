//! Paged reads of the synced GameBanana maps catalogue: one sort, optional gamemode,
//! search and favorites filters, and a keyset cursor that continues after the last card.

use rusqlite::types::Value;

use super::StoreClient;
use super::addon_catalog::{AddonCard, rank_of};
use super::cards::{database, like_pattern, where_clause};
use crate::GbId;
use crate::error::QueryError;

/// The order the catalogue is read in; ties fall back to the newest GameBanana id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum GbMapSort {
    /// GameBanana's most-downloaded order, top first.
    MostDownloaded,
    /// Most recently added first.
    Newest,
}

/// Which maps a page lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum GbMapShow {
    /// Every map in the synced catalogue.
    All,
    /// The library's maps: catalogue rows in the chosen sort, then rows the catalogue no
    /// longer lists, newest id first.
    Installed,
}

/// Where the next page starts; valid only for the query of the page it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GbMapCursor {
    group: i64,
    key: i64,
    gb_id: i64,
}

/// One page request over the maps catalogue.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct GbMapQuery {
    /// Which maps to list.
    pub show: GbMapShow,
    /// The order of the cards.
    pub sort: GbMapSort,
    /// The gamemode (a first-level category id) to keep; `None` shows every map.
    pub gamemode: Option<u32>,
    /// Text matched literally and ASCII case-insensitively against name or author; blank
    /// means no filter.
    pub search: Option<String>,
    /// Show maps GameBanana rates mature; the Installed view always shows them.
    pub mature: bool,
    /// Keep only maps the player starred.
    pub favorites_only: bool,
    /// Continue after this card; `None` reads the first page.
    pub after: Option<GbMapCursor>,
    /// The most cards to return.
    pub limit: u32,
}

impl GbMapQuery {
    /// The first page of `limit` catalogue cards in `sort` order, unfiltered, mature maps
    /// hidden.
    pub fn new(sort: GbMapSort, limit: u32) -> Self {
        Self {
            show: GbMapShow::All,
            sort,
            gamemode: None,
            search: None,
            mature: false,
            favorites_only: false,
            after: None,
            limit,
        }
    }

    /// List every map or only the library's.
    pub fn with_show(mut self, show: GbMapShow) -> Self {
        self.show = show;
        self
    }

    /// Keep only maps of `gamemode`, or every map with `None`; a gamemode hides library maps
    /// the catalogue no longer lists.
    pub fn with_gamemode(mut self, gamemode: Option<u32>) -> Self {
        self.gamemode = gamemode;
        self
    }

    /// Keep only maps whose name or author contains `text`.
    pub fn with_search(mut self, text: impl Into<String>) -> Self {
        self.search = Some(text.into());
        self
    }

    /// Show or hide mature maps.
    pub fn with_mature(mut self, mature: bool) -> Self {
        self.mature = mature;
        self
    }

    /// Keep only starred maps, or every map.
    pub fn with_favorites_only(mut self, on: bool) -> Self {
        self.favorites_only = on;
        self
    }

    /// Continue after `cursor`, taken from a card of the same query.
    pub fn with_after(mut self, cursor: GbMapCursor) -> Self {
        self.after = Some(cursor);
        self
    }
}

/// What the library holds of a map.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct GbMapLibrary {
    /// Its files are in the game.
    pub installed: bool,
    /// GameBanana has a newer file than the installed one.
    pub has_update: bool,
    /// GameBanana no longer serves it.
    pub gone: bool,
}

/// One grid card: the catalogue's columns plus the library's row, if any.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct GbMapCard {
    /// The map as the add-on card draws it.
    pub card: AddonCard,
    /// The library's row for this map; `None` when it was never downloaded.
    pub library: Option<GbMapLibrary>,
    /// The synced catalogue lists this map.
    pub in_catalogue: bool,
    /// Pass to `GbMapQuery::with_after` to read the page after this card.
    pub cursor: GbMapCursor,
}

impl StoreClient {
    /// One page of the synced maps catalogue or of the library's maps, read through the
    /// reader connection. Blocking.
    pub fn gb_map_cards(&self, q: &GbMapQuery) -> Result<Vec<GbMapCard>, QueryError> {
        // Both queries share one column layout: 11 is the cursor key, 15 its group, 16 the rank.
        let (sql, params) = match q.show {
            GbMapShow::All => catalogue_sql(q),
            GbMapShow::Installed => installed_sql(q),
        };
        self.db
            .read(|conn| {
                let mut stmt = conn.prepare(&sql)?;
                let rows = stmt.query_map(rusqlite::params_from_iter(&params), |r| {
                    let raw_id: i64 = r.get(0)?;
                    let Ok(id) = u64::try_from(raw_id) else {
                        return Ok(None);
                    };
                    let date_added: i64 = r.get(5)?;
                    let profile_url: String = r.get(10)?;
                    let group: i64 = r.get(15)?;
                    let library = match r.get::<_, Option<bool>>(12)? {
                        Some(installed) => Some(GbMapLibrary {
                            installed,
                            has_update: r.get(13)?,
                            gone: r.get(14)?,
                        }),
                        None => None,
                    };
                    Ok(Some(GbMapCard {
                        card: AddonCard {
                            id: GbId::new(id),
                            name: r.get(1)?,
                            author: r.get(2)?,
                            thumbnail_url: r.get(3)?,
                            like_count: r.get(4)?,
                            date_added,
                            category_id: r
                                .get::<_, Option<i64>>(6)?
                                .and_then(|c| u32::try_from(c).ok()),
                            category_name: r.get(7)?,
                            obsolete: r.get(8)?,
                            mature: r.get(9)?,
                            profile_url: if profile_url.is_empty() {
                                format!("https://gamebanana.com/mods/{id}")
                            } else {
                                profile_url
                            },
                            tags: Vec::new(),
                            download_rank: rank_of(r.get(16)?),
                        },
                        library,
                        in_catalogue: group == 0,
                        cursor: GbMapCursor {
                            group,
                            key: r.get(11)?,
                            gb_id: raw_id,
                        },
                    }))
                })?;
                rows.filter_map(Result::transpose).collect()
            })
            .map_err(database)
    }

    /// How many cards `q` lists across all its pages; `after` and `limit` are ignored.
    /// Blocking.
    pub fn gb_map_count(&self, q: &GbMapQuery) -> Result<u64, QueryError> {
        // Count the page query itself, rewound to the first page and unbounded, so the
        // count can never drift from the filters the pages apply.
        let mut whole = q.clone();
        whole.after = None;
        whole.limit = u32::MAX;
        let (sql, params) = match whole.show {
            GbMapShow::All => catalogue_sql(&whole),
            GbMapShow::Installed => installed_sql(&whole),
        };
        let sql = format!("SELECT COUNT(*) FROM ({sql})");
        let n: i64 = self
            .db
            .read(|conn| conn.query_row(&sql, rusqlite::params_from_iter(&params), |r| r.get(0)))
            .map_err(database)?;
        Ok(u64::try_from(n).unwrap_or(0))
    }
}

/// The filter keeping rows whose `column` is a starred map. A map star is an add-on favorite,
/// keyed by its GameBanana id as text, so the list is cast back to compare with the id.
fn starred(column: &str) -> String {
    format!(
        "{column} IN (SELECT CAST(item_key AS INTEGER) FROM store_favorites \
         WHERE kind = 'addons' AND source = 'gb')"
    )
}

/// The catalogue page query and its parameters. Browsing walks one of migration 20's
/// `(gamemode?, key, gb_id DESC)` indexes; a search scans the table once instead, and a
/// favorites filter looks the starred ids up by rowid and sorts them.
fn catalogue_sql(q: &GbMapQuery) -> (String, Vec<Value>) {
    let mut filters = Vec::new();
    let mut params = Vec::new();
    if let Some(gamemode) = q.gamemode {
        filters.push("m.gamemode_id = ?".to_owned());
        params.push(Value::Integer(i64::from(gamemode)));
    }
    if !q.mature {
        filters.push("m.mature = 0".to_owned());
    }
    let search = q.search.as_deref().filter(|t| !t.trim().is_empty());
    if let Some(text) = search {
        let pattern = like_pattern(text);
        filters.push("(m.name LIKE ? ESCAPE '\\' OR m.author LIKE ? ESCAPE '\\')".to_owned());
        params.push(Value::Text(pattern.clone()));
        params.push(Value::Text(pattern));
    }
    if q.favorites_only {
        filters.push(starred("m.gb_id"));
    }
    // Rank ascends while the id tiebreak descends, so its keyset cannot be one row-value
    // comparison; the split form still seeks the rank index.
    let (key, order) = match q.sort {
        GbMapSort::MostDownloaded => {
            if let Some(after) = &q.after {
                filters.push(
                    "m.download_rank >= ? AND (m.download_rank > ? OR m.gb_id < ?)".to_owned(),
                );
                params.push(Value::Integer(after.key));
                params.push(Value::Integer(after.key));
                params.push(Value::Integer(after.gb_id));
            }
            ("m.download_rank", "m.download_rank, m.gb_id DESC")
        }
        GbMapSort::Newest => {
            if let Some(after) = &q.after {
                filters.push("(m.date_added, m.gb_id) < (?, ?)".to_owned());
                params.push(Value::Integer(after.key));
                params.push(Value::Integer(after.gb_id));
            }
            ("m.date_added", "m.date_added DESC, m.gb_id DESC")
        }
    };
    let clause = where_clause(&filters);
    let scan = if search.is_some() || q.favorites_only {
        " NOT INDEXED"
    } else {
        ""
    };
    params.push(Value::Integer(i64::from(q.limit)));
    let sql = format!(
        "SELECT m.gb_id, m.name, m.author, m.thumbnail_url, m.like_count, m.date_added,
                m.category_id, m.category_name, m.obsolete, m.mature, m.profile_url,
                {key}, l.installed, l.latest_file_date > l.file_date, l.gone, 0,
                m.download_rank
         FROM store_gb_maps m{scan}
         LEFT JOIN library_gb_addons l ON l.gb_id = m.gb_id AND l.section = 'maps'{clause}
         ORDER BY {order} LIMIT ?"
    );
    (sql, params)
}

/// The Installed page query: library map rows with their catalogue columns when listed.
/// Listed rows (group 0) come first in the sort; the rest (group 1) follow by id. The
/// library is small, so this sorts rather than walking an index.
fn installed_sql(q: &GbMapQuery) -> (String, Vec<Value>) {
    let key = match q.sort {
        GbMapSort::MostDownloaded => "m.download_rank",
        GbMapSort::Newest => "-m.date_added",
    };
    let mut inner = vec!["l.section = 'maps'".to_owned()];
    let mut params = Vec::new();
    if let Some(gamemode) = q.gamemode {
        inner.push("m.gamemode_id = ?".to_owned());
        params.push(Value::Integer(i64::from(gamemode)));
    }
    if q.favorites_only {
        inner.push(starred("l.gb_id"));
    }
    let mut outer = Vec::new();
    if let Some(text) = q.search.as_deref().filter(|t| !t.trim().is_empty()) {
        let pattern = like_pattern(text);
        outer.push("(name LIKE ? ESCAPE '\\' OR author LIKE ? ESCAPE '\\')".to_owned());
        params.push(Value::Text(pattern.clone()));
        params.push(Value::Text(pattern));
    }
    if let Some(after) = &q.after {
        outer.push("(grp, k, -gb_id) > (?, ?, ?)".to_owned());
        params.push(Value::Integer(after.group));
        params.push(Value::Integer(after.key));
        params.push(Value::Integer(after.gb_id.saturating_neg()));
    }
    let (inner, outer) = (where_clause(&inner), where_clause(&outer));
    params.push(Value::Integer(i64::from(q.limit)));
    let sql = format!(
        "SELECT gb_id, name, author, thumbnail_url, like_count, date_added, category_id,
                category_name, obsolete, mature, profile_url, k, installed, has_update, gone, grp,
                download_rank
         FROM (SELECT l.gb_id, COALESCE(m.name, l.name) AS name,
                      COALESCE(m.author, l.author) AS author, m.thumbnail_url,
                      COALESCE(m.like_count, 0) AS like_count,
                      COALESCE(m.date_added, 0) AS date_added, m.category_id, m.category_name,
                      COALESCE(m.obsolete, 0) AS obsolete, COALESCE(m.mature, 0) AS mature,
                      COALESCE(m.profile_url, '') AS profile_url,
                      COALESCE({key}, 0) AS k, l.installed,
                      l.latest_file_date > l.file_date AS has_update, l.gone,
                      m.gb_id IS NULL AS grp, m.download_rank
               FROM library_gb_addons l LEFT JOIN store_gb_maps m ON m.gb_id = l.gb_id{inner})
         {outer}
         ORDER BY grp, k, gb_id DESC LIMIT ?"
    );
    (sql, params)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Database;
    use crate::paths::DataDir;
    use rusqlite::types::Value;

    fn plan(db: &Database, sql: &str, params: &[Value]) -> String {
        db.read(|c| {
            let mut stmt = c.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?;
            let rows = stmt.query_map(rusqlite::params_from_iter(params), |r| {
                r.get::<_, String>(3)
            })?;
            rows.collect::<rusqlite::Result<Vec<String>>>()
        })
        .unwrap()
        .join(" | ")
    }

    fn seed(db: &Database) {
        db.write(|c| {
            c.execute_batch(
                "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 300)
                 INSERT INTO store_gb_maps (gb_id, name, date_added, gamemode_id, download_rank, mature, fetched_at)
                 SELECT i, 'map ' || i, i * 7, CASE WHEN i % 5 = 0 THEN NULL ELSE 5370 + i % 4 END,
                        (i * 37) % 300 + 1, i % 50 = 0, 'x' FROM n;
                 ANALYZE;",
            )
        })
        .unwrap();
    }

    fn queries(search: Option<&str>) -> Vec<GbMapQuery> {
        let cursor = GbMapCursor {
            group: 0,
            key: 5,
            gb_id: 9,
        };
        let mut out = Vec::new();
        for sort in [GbMapSort::MostDownloaded, GbMapSort::Newest] {
            for gamemode in [None, Some(5373)] {
                for after in [None, Some(cursor.clone())] {
                    let mut q = GbMapQuery::new(sort, 60).with_gamemode(gamemode);
                    q.after = after;
                    q.search = search.map(str::to_owned);
                    out.push(q);
                }
            }
        }
        out
    }

    // Browsing walks an index with no temp sort, empty or synced; a search scans once.
    #[test]
    fn browsing_pages_through_an_index_and_a_search_scans_the_catalogue_once() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Database::open(&DataDir::at(tmp.path().join("data"))).unwrap();
        for state in ["empty", "seeded"] {
            if state == "seeded" {
                seed(&db);
            }
            for q in queries(None) {
                let (sql, params) = catalogue_sql(&q);
                let plan = plan(&db, &sql, &params);
                assert!(
                    plan.contains("USING") && !plan.contains("TEMP B-TREE"),
                    "{state} {q:?}: {plan}"
                );
            }
        }
        for q in queries(Some("zq")) {
            let (sql, params) = catalogue_sql(&q);
            let plan = plan(&db, &sql, &params);
            assert!(
                plan.contains("SCAN m")
                    && !plan.contains("SCAN m USING")
                    && !plan.contains("SEARCH m"),
                "{q:?}: {plan}"
            );
        }
    }
}
